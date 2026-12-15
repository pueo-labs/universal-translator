use std::io::{Cursor, Read};

use ut_core::{Segment, UtError, UtResult, WarningCode};
use ut_ooxml::{OoxmlPolicy, SegmentTranslator, fixtures, inspect_stream, translate_stream};
use zip::ZipArchive;

/// Deterministic fake translator preserving wire tags and simulating German expansion / XML-injection safety.
struct DeterministicFakeTranslator {
    expand_german: bool,
    inject_markup_test: bool,
    corrupt_tags: bool,
}

impl SegmentTranslator for DeterministicFakeTranslator {
    fn translate_segment(
        &mut self,
        segment: &Segment,
        _source_lang: &str,
        target_lang: &str,
        _retry_feedback: Option<&str>,
    ) -> UtResult<String> {
        let wire = segment.ir.to_wire_string();
        if self.corrupt_tags && !segment.ir.tags.is_empty() {
            // Deliberately drop all tags to test strict fallback preservation
            return Ok(segment.source_plain.clone());
        }
        if self.inject_markup_test {
            return Ok(format!("[{target_lang}] </w:t><w:r><w:t>SAFE &amp; {wire}"));
        }
        if self.expand_german && target_lang == "de" {
            // Realistic ~45% German expansion while keeping every <gN>/<xN/> intact
            return Ok(format!(
                "Ausführliche deutschsprachige Zusammenfassung: {wire} (erweiterte Übersicht)"
            ));
        }
        Ok(format!("[{target_lang}] {wire}"))
    }
}

fn read_zip_entry(bytes: &[u8], name: &str) -> Vec<u8> {
    let mut za = ZipArchive::new(Cursor::new(bytes)).expect("open zip");
    let mut f = za.by_name(name).expect("entry exists");
    let mut out = Vec::new();
    f.read_to_end(&mut out).expect("read entry");
    out
}

#[test]
fn docx_surgical_roundtrip_preserves_parts_tags_equations_and_escapes_markup() {
    let src = fixtures::synthetic_rich_docx();
    let policy = OoxmlPolicy::default();

    let (_, report) = inspect_stream(Cursor::new(&src), "quarterly.docx", &policy).expect("inspect");
    assert!(report.supported);
    assert!(report.translatable_segments >= 6);
    assert!(report.warnings.iter().any(|w| w.code == WarningCode::ContentControlLocked));
    assert!(report.warnings.iter().any(|w| w.code == WarningCode::FallbackStale));
    assert!(report.warnings.iter().any(|w| w.code == WarningCode::ImageTextUnhandled));

    let mut out_buf = Cursor::new(Vec::new());
    let mut fake = DeterministicFakeTranslator {
        expand_german: false,
        inject_markup_test: true,
        corrupt_tags: false,
    };
    let (_, outcome) = translate_stream(
        Cursor::new(&src),
        &mut out_buf,
        "en",
        "de",
        &policy,
        None,
        &mut fake,
    )
    .expect("translate docx");
    assert!(outcome.translated >= 6);
    assert_eq!(outcome.skipped, 1, "data-bound SDT must be skipped");

    let out_bytes = out_buf.into_inner();
    // Untouched parts must match byte-for-byte
    assert_eq!(
        read_zip_entry(&src, "word/styles.xml"),
        read_zip_entry(&out_bytes, "word/styles.xml")
    );
    assert_eq!(
        read_zip_entry(&src, "word/media/image1.png"),
        read_zip_entry(&out_bytes, "word/media/image1.png")
    );

    let doc_xml = String::from_utf8(read_zip_entry(&out_bytes, "word/document.xml")).expect("utf8");
    // Escaped markup injection: literal `</w:t>` inside text must be `&lt;/w:t&gt;`!
    assert!(doc_xml.contains("&lt;/w:t&gt;"));
    // Proofing language updated
    assert!(doc_xml.contains("w:val=\"de-DE\""));
    // Data-bound SDT untouched
    assert!(doc_xml.contains("Bound Title Must Stay Untouched"));
    // Equation and complex PAGE field preserved
    assert!(doc_xml.contains("<m:oMath>"));
    assert!(doc_xml.contains("<w:instrText"));
    // Hyperlink r:id preserved
    assert!(doc_xml.contains("r:id=\"rId2\""));
    // Alt text translated
    assert!(doc_xml.contains("descr=\"[de]"));
    // xml:space="preserve" preserved on spaced runs
    assert!(doc_xml.contains("xml:space=\"preserve\""));
}

#[test]
fn docx_rtl_arabic_injects_bidi_and_rtl_without_breaking_xml() {
    let src = fixtures::synthetic_rich_docx();
    let policy = OoxmlPolicy::default();
    let mut out_buf = Cursor::new(Vec::new());
    let mut fake = DeterministicFakeTranslator {
        expand_german: false,
        inject_markup_test: false,
        corrupt_tags: false,
    };
    translate_stream(
        Cursor::new(&src),
        &mut out_buf,
        "en",
        "ar",
        &policy,
        None,
        &mut fake,
    )
    .expect("translate rtl");
    let doc_xml =
        String::from_utf8(read_zip_entry(&out_buf.into_inner(), "word/document.xml")).expect("utf8");
    assert!(doc_xml.contains("<w:bidi/>"));
    assert!(doc_xml.contains("<w:rtl/>"));
    assert!(doc_xml.contains("w:bidi=\"ar-SA\""));
}

#[test]
fn pptx_detects_german_box_overflow_without_shrinking_text() {
    let src = fixtures::synthetic_rich_pptx();
    let policy = OoxmlPolicy::default();
    let mut out_buf = Cursor::new(Vec::new());
    let mut fake = DeterministicFakeTranslator {
        expand_german: true,
        inject_markup_test: false,
        corrupt_tags: false,
    };

    let (_, outcome) = translate_stream(
        Cursor::new(&src),
        &mut out_buf,
        "en",
        "de",
        &policy,
        None,
        &mut fake,
    )
    .expect("translate pptx");

    assert!(
        outcome
            .warnings
            .iter()
            .any(|w| w.code == WarningCode::OverflowRisk && w.locator.as_ref().and_then(|l| l.slide_index) == Some(1)),
        "expected Slide 1 OverflowRisk warning: {:?}",
        outcome.warnings
    );

    let out_bytes = out_buf.into_inner();
    let slide1 = String::from_utf8(read_zip_entry(&out_bytes, "ppt/slides/slide1.xml")).expect("utf8");
    // Must NEVER silently inject normAutofit or shrink font sz="1800"
    assert!(!slide1.contains("normAutofit"));
    assert!(slide1.contains("<a:noAutofit/>"));
    assert!(slide1.contains("sz=\"1800\""));
    assert!(slide1.contains("lang=\"de-DE\""));
    assert!(slide1.contains("type=\"slidenum\""));

    // Slide layout template placeholder prompt must remain untouched!
    let layout1 =
        String::from_utf8(read_zip_entry(&out_bytes, "ppt/slideLayouts/slideLayout1.xml")).expect("utf8");
    assert!(layout1.contains("Click to add title"));

    // Slide 2 table cells & hyperlink relationship preserved and translated
    let slide2 = String::from_utf8(read_zip_entry(&out_bytes, "ppt/slides/slide2.xml")).expect("utf8");
    assert!(slide2.contains("hlinkClick"));
    assert!(slide2.contains("r:id=\"rId2\""));
    assert!(slide2.contains("Zero network egress"));
}

#[test]
fn docx_optional_vml_fallback_mirroring_updates_choice_and_fallback_consistently() {
    let src = fixtures::synthetic_rich_docx();
    let policy = OoxmlPolicy {
        mirror_vml_fallback: true,
        ..OoxmlPolicy::default()
    };
    let mut out_buf = Cursor::new(Vec::new());
    let mut fake = DeterministicFakeTranslator {
        expand_german: false,
        inject_markup_test: false,
        corrupt_tags: false,
    };
    let (_, outcome) = translate_stream(
        Cursor::new(&src),
        &mut out_buf,
        "en",
        "de",
        &policy,
        None,
        &mut fake,
    )
    .expect("mirror translate");
    assert!(!outcome
        .warnings
        .iter()
        .any(|w| w.code == WarningCode::FallbackStale));
    let doc_xml =
        String::from_utf8(read_zip_entry(&out_buf.into_inner(), "word/document.xml")).expect("utf8");
    // Both mc:Choice and mc:Fallback now contain the translated callout text
    assert!(doc_xml.matches("[de] DrawingML callout text").count() >= 2);
}

#[test]
fn strict_tag_validation_keeps_original_segment_on_corrupted_tags() {
    let src = fixtures::synthetic_rich_docx();
    let policy = OoxmlPolicy::default();
    let mut out_buf = Cursor::new(Vec::new());
    let mut fake = DeterministicFakeTranslator {
        expand_german: false,
        inject_markup_test: false,
        corrupt_tags: true,
    };
    let (_, outcome) = translate_stream(
        Cursor::new(&src),
        &mut out_buf,
        "en",
        "de",
        &policy,
        None,
        &mut fake,
    )
    .expect("translate with tag failures");
    assert!(outcome.unchanged >= 2, "segments with dropped tags must keep source intact");
    assert!(outcome
        .warnings
        .iter()
        .any(|w| w.code == WarningCode::UnmatchedPlaceholder));
}

#[test]
fn xlsx_preserves_formulas_sheet_tabs_and_isolates_shared_strings() {
    let src = fixtures::synthetic_formula_xlsx();
    let policy = OoxmlPolicy::default();
    let mut out_buf = Cursor::new(Vec::new());
    let mut fake = DeterministicFakeTranslator {
        expand_german: false,
        inject_markup_test: false,
        corrupt_tags: false,
    };
    let (_, outcome) = translate_stream(
        Cursor::new(&src),
        &mut out_buf,
        "en",
        "de",
        &policy,
        None,
        &mut fake,
    )
    .expect("translate xlsx");
    assert_eq!(outcome.skipped, 2, "both formula cells must be untouched");
    assert_eq!(outcome.translated, 4, "3 shared-string cells + 1 inlineStr cell");

    let out_bytes = out_buf.into_inner();
    let sheet1 = String::from_utf8(read_zip_entry(&out_bytes, "xl/worksheets/sheet1.xml")).expect("utf8");
    assert!(sheet1.contains("<f>SUM(B2:B2)</f>"));
    assert!(sheet1.contains("<f>IF(B3&gt;50,\"OK\",\"LOW\")</f>"));
    // A1 and A2 used to share index 0; now they have distinct cell-scoped indices 2 and 3!
    assert!(sheet1.contains("r=\"A1\" t=\"s\"><v>2</v>"));
    assert!(sheet1.contains("r=\"A2\" t=\"s\"><v>3</v>"));

    let ss = String::from_utf8(read_zip_entry(&out_bytes, "xl/sharedStrings.xml")).expect("utf8");
    assert!(ss.contains("uniqueCount=\"5\""));

    let wb = String::from_utf8(read_zip_entry(&out_bytes, "xl/workbook.xml")).expect("utf8");
    assert!(wb.contains("name=\"Sales Q1\""));
}

#[test]
fn adversarial_security_fixtures_refuse_honestly() {
    let policy = OoxmlPolicy::default();

    let enc = inspect_stream(Cursor::new(fixtures::adversarial_encrypted_ole2()), "secret.docx", &policy);
    assert!(matches!(enc, Err(UtError::UnsupportedInput { ref code, .. }) if code == "ENCRYPTED_OOXML"));

    let leg = inspect_stream(Cursor::new(fixtures::adversarial_legacy_ole2_doc()), "old.doc", &policy);
    assert!(matches!(leg, Err(UtError::UnsupportedInput { ref code, .. }) if code == "LEGACY_OLE2_OFFICE"));

    let xxe = inspect_stream(Cursor::new(fixtures::adversarial_xxe_docx()), "xxe.docx", &policy);
    assert!(matches!(xxe, Err(UtError::SecurityRefusal { ref code, .. }) if code == "XML_DTD_REJECTED"));

    let (_, mac_rep) = inspect_stream(
        Cursor::new(fixtures::adversarial_macro_and_signature_docx()),
        "evil.docx",
        &policy,
    )
    .expect("inspect macro/sig");
    assert!(!mac_rep.supported);
    assert!(mac_rep.blockers.iter().any(|b| b.code == WarningCode::MacroDetected));
    assert!(mac_rep.blockers.iter().any(|b| b.code == WarningCode::DigitalSignature));
    assert!(mac_rep.blockers.iter().any(|b| b.code == WarningCode::ExternalRelationship));
}

#[test]
fn docx_multipart_translates_headers_footers_footnotes_and_flags_charts_smartart() {
    let src = fixtures::synthetic_multipart_docx();
    let mut fake = DeterministicFakeTranslator {
        expand_german: false,
        inject_markup_test: false,
        corrupt_tags: false,
    };

    // Default policy: headers/footers/footnotes translated; comments untouched; chart & SmartArt flagged and preserved byte-for-byte!
    let default_policy = OoxmlPolicy::default();
    let mut out_default = Cursor::new(Vec::new());
    let (_, outcome_def) = translate_stream(
        Cursor::new(&src),
        &mut out_default,
        "en",
        "de",
        &default_policy,
        None,
        &mut fake,
    )
    .expect("translate multipart default");
    let bytes_def = out_default.into_inner();
    assert!(outcome_def.warnings.iter().any(|w| w.code == WarningCode::ChartSkipped));
    assert!(outcome_def.warnings.iter().any(|w| w.code == WarningCode::SmartArtSkipped));
    assert_eq!(
        read_zip_entry(&src, "word/charts/chart1.xml"),
        read_zip_entry(&bytes_def, "word/charts/chart1.xml")
    );
    assert_eq!(
        read_zip_entry(&src, "word/diagrams/data1.xml"),
        read_zip_entry(&bytes_def, "word/diagrams/data1.xml")
    );
    assert!(
        String::from_utf8(read_zip_entry(&bytes_def, "word/header1.xml"))
            .expect("hdr")
            .contains("[de] Confidential Header 2026")
    );
    assert!(
        String::from_utf8(read_zip_entry(&bytes_def, "word/footer1.xml"))
            .expect("ftr")
            .contains("[de] Internal Footer Notice")
    );
    assert!(
        String::from_utf8(read_zip_entry(&bytes_def, "word/footnotes.xml"))
            .expect("fn")
            .contains("[de] Audited offline footnote text.")
    );
    assert!(
        !String::from_utf8(read_zip_entry(&bytes_def, "word/comments.xml"))
            .expect("cm")
            .contains("[de] Reviewer margin comment.")
    );

    // Explicit opt-in policy: translate_comments = true translates comments.xml cleanly!
    let opt_in = OoxmlPolicy {
        translate_comments: true,
        ..Default::default()
    };
    let mut out_opt = Cursor::new(Vec::new());
    translate_stream(
        Cursor::new(&src),
        &mut out_opt,
        "en",
        "de",
        &opt_in,
        None,
        &mut fake,
    )
    .expect("translate multipart opt-in comments");
    let bytes_opt = out_opt.into_inner();
    assert!(
        String::from_utf8(read_zip_entry(&bytes_opt, "word/comments.xml"))
            .expect("cm2")
            .contains("[de] Reviewer margin comment.")
    );
}

#[test]
fn docx_torture_preserves_bookmarks_linebreaks_tabs_nested_tables_and_tracked_changes_policy() {
    let mut fake = DeterministicFakeTranslator {
        expand_german: false,
        inject_markup_test: false,
        corrupt_tags: false,
    };

    // 1. Tracked changes MUST block by default
    let tracked = fixtures::synthetic_torture_docx(true);
    let (_, rep) = inspect_stream(Cursor::new(&tracked), "tracked.docx", &OoxmlPolicy::default())
        .expect("inspect tracked");
    assert!(!rep.supported);
    assert!(rep.blockers.iter().any(|b| b.code == WarningCode::TrackedChanges));

    // 2. Clean torture DOCX: bookmarks, <w:br/>, <w:tab/>, and nested table inside table cell MUST all survive!
    let clean = fixtures::synthetic_torture_docx(false);
    let mut out = Cursor::new(Vec::new());
    let (_, outcome) = translate_stream(
        Cursor::new(&clean),
        &mut out,
        "en",
        "de",
        &OoxmlPolicy::default(),
        None,
        &mut fake,
    )
    .expect("translate torture docx");
    assert_eq!(outcome.translated, 3);
    let xml = String::from_utf8(read_zip_entry(&out.into_inner(), "word/document.xml")).expect("xml");
    assert!(xml.contains("w:name=\"SecIntro\""), "bookmarkStart dropped: {xml}");
    assert!(xml.contains("<w:bookmarkEnd w:id=\"0\"/>"), "bookmarkEnd dropped: {xml}");
    assert!(xml.contains("<w:br/>"), "line break dropped");
    assert!(xml.contains("<w:tab/>"), "tab dropped");
    assert!(xml.contains("[de] Outer table cell"));
    assert!(xml.contains("[de] Nested inner table cell"));
}

#[test]
fn xlsx_multisheet_preserves_cross_sheet_formula_and_flags_formula_injection() {
    struct FormulaInjectTranslator;
    impl SegmentTranslator for FormulaInjectTranslator {
        fn translate_segment(
            &mut self,
            segment: &Segment,
            _src: &str,
            _tgt: &str,
            _fb: Option<&str>,
        ) -> UtResult<String> {
            if segment.source_plain == "Product" {
                Ok("=CMD|evil".into())
            } else {
                Ok(format!("[de] {}", segment.source_plain))
            }
        }
    }

    let src = fixtures::synthetic_multisheet_xlsx();
    let mut out = Cursor::new(Vec::new());
    let (_, outcome) = translate_stream(
        Cursor::new(&src),
        &mut out,
        "en",
        "de",
        &OoxmlPolicy::default(),
        None,
        &mut FormulaInjectTranslator,
    )
    .expect("translate multisheet xlsx");
    assert!(
        outcome
            .warnings
            .iter()
            .any(|w| w.code == WarningCode::FormulaInjectionRisk),
        "must flag translated cell starting with '='"
    );
    let bytes = out.into_inner();
    let s2 = String::from_utf8(read_zip_entry(&bytes, "xl/worksheets/sheet2.xml")).expect("s2");
    assert!(s2.contains("SUM('Sales Q1'!B2:B2)"), "cross-sheet formula must remain untouched");
    let wb = String::from_utf8(read_zip_entry(&bytes, "xl/workbook.xml")).expect("wb");
    assert!(wb.contains("name=\"Sales Q1\"") && wb.contains("name=\"Summary\""));
}
