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

    let (_, report) =
        inspect_stream(Cursor::new(&src), "quarterly.docx", &policy).expect("inspect");
    assert!(report.supported);
    assert!(report.translatable_segments >= 6);
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.code == WarningCode::ContentControlLocked)
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.code == WarningCode::FallbackStale)
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.code == WarningCode::ImageTextUnhandled)
    );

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
    let doc_xml = String::from_utf8(read_zip_entry(&out_buf.into_inner(), "word/document.xml"))
        .expect("utf8");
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
            .any(|w| w.code == WarningCode::OverflowRisk
                && w.locator.as_ref().and_then(|l| l.slide_index) == Some(1)),
        "expected Slide 1 OverflowRisk warning: {:?}",
        outcome.warnings
    );

    let out_bytes = out_buf.into_inner();
    let slide1 =
        String::from_utf8(read_zip_entry(&out_bytes, "ppt/slides/slide1.xml")).expect("utf8");
    // Must NEVER silently inject normAutofit or shrink font sz="1800"
    assert!(!slide1.contains("normAutofit"));
    assert!(slide1.contains("<a:noAutofit/>"));
    assert!(slide1.contains("sz=\"1800\""));
    assert!(slide1.contains("lang=\"de-DE\""));
    assert!(slide1.contains("type=\"slidenum\""));

    // Slide layout template placeholder prompt must remain untouched!
    let layout1 = String::from_utf8(read_zip_entry(
        &out_bytes,
        "ppt/slideLayouts/slideLayout1.xml",
    ))
    .expect("utf8");
    assert!(layout1.contains("Click to add title"));

    // Slide 2 table cells & hyperlink relationship preserved and translated
    let slide2 =
        String::from_utf8(read_zip_entry(&out_bytes, "ppt/slides/slide2.xml")).expect("utf8");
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
    assert!(
        !outcome
            .warnings
            .iter()
            .any(|w| w.code == WarningCode::FallbackStale)
    );
    let doc_xml = String::from_utf8(read_zip_entry(&out_buf.into_inner(), "word/document.xml"))
        .expect("utf8");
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
    assert!(
        outcome.unchanged >= 2,
        "segments with dropped tags must keep source intact"
    );
    assert!(
        outcome
            .warnings
            .iter()
            .any(|w| w.code == WarningCode::UnmatchedPlaceholder)
    );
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
    assert_eq!(
        outcome.translated, 4,
        "3 shared-string cells + 1 inlineStr cell"
    );

    let out_bytes = out_buf.into_inner();
    let sheet1 =
        String::from_utf8(read_zip_entry(&out_bytes, "xl/worksheets/sheet1.xml")).expect("utf8");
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

    let enc = inspect_stream(
        Cursor::new(fixtures::adversarial_encrypted_ole2()),
        "secret.docx",
        &policy,
    );
    assert!(
        matches!(enc, Err(UtError::UnsupportedInput { ref code, .. }) if code == "ENCRYPTED_OOXML")
    );

    let leg = inspect_stream(
        Cursor::new(fixtures::adversarial_legacy_ole2_doc()),
        "old.doc",
        &policy,
    );
    assert!(
        matches!(leg, Err(UtError::UnsupportedInput { ref code, .. }) if code == "LEGACY_OLE2_OFFICE")
    );

    let xxe = inspect_stream(
        Cursor::new(fixtures::adversarial_xxe_docx()),
        "xxe.docx",
        &policy,
    );
    assert!(
        matches!(xxe, Err(UtError::SecurityRefusal { ref code, .. }) if code == "XML_DTD_REJECTED")
    );

    let (_, mac_rep) = inspect_stream(
        Cursor::new(fixtures::adversarial_macro_and_signature_docx()),
        "evil.docx",
        &policy,
    )
    .expect("inspect macro/sig");
    assert!(!mac_rep.supported);
    assert!(
        mac_rep
            .blockers
            .iter()
            .any(|b| b.code == WarningCode::MacroDetected)
    );
    assert!(
        mac_rep
            .blockers
            .iter()
            .any(|b| b.code == WarningCode::DigitalSignature)
    );
    assert!(
        mac_rep
            .blockers
            .iter()
            .any(|b| b.code == WarningCode::ExternalRelationship)
    );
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
    assert!(
        outcome_def
            .warnings
            .iter()
            .any(|w| w.code == WarningCode::ChartSkipped)
    );
    assert!(
        outcome_def
            .warnings
            .iter()
            .any(|w| w.code == WarningCode::SmartArtSkipped)
    );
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
    let (_, rep) = inspect_stream(
        Cursor::new(&tracked),
        "tracked.docx",
        &OoxmlPolicy::default(),
    )
    .expect("inspect tracked");
    assert!(!rep.supported);
    assert!(
        rep.blockers
            .iter()
            .any(|b| b.code == WarningCode::TrackedChanges)
    );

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
    let xml =
        String::from_utf8(read_zip_entry(&out.into_inner(), "word/document.xml")).expect("xml");
    assert!(
        xml.contains("w:name=\"SecIntro\""),
        "bookmarkStart dropped: {xml}"
    );
    assert!(
        xml.contains("<w:bookmarkEnd w:id=\"0\"/>"),
        "bookmarkEnd dropped: {xml}"
    );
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
    let ss = String::from_utf8(read_zip_entry(&bytes, "xl/sharedStrings.xml")).expect("ss");
    assert!(
        ss.contains("&apos;=CMD|evil") || ss.contains("'=CMD|evil"),
        "newly introduced formula trigger must be neutralized with leading quote in sharedStrings: {ss}"
    );
    let s2 = String::from_utf8(read_zip_entry(&bytes, "xl/worksheets/sheet2.xml")).expect("s2");
    assert!(
        s2.contains("SUM('Sales Q1'!B2:B2)"),
        "cross-sheet formula must remain untouched"
    );
    let wb = String::from_utf8(read_zip_entry(&bytes, "xl/workbook.xml")).expect("wb");
    assert!(wb.contains("name=\"Sales Q1\"") && wb.contains("name=\"Summary\""));
}

#[test]
fn ooxml_hardening_regression_inline_drawings_mixed_runs_pptx_children_and_xlsx_furigana() {
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut cursor);
            let opts =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            for (name, data) in entries {
                zw.start_file(*name, opts).expect("start");
                zw.write_all(data).expect("write");
            }
            zw.finish().expect("finish");
        }
        cursor.into_inner()
    }

    let mut fake = DeterministicFakeTranslator {
        expand_german: false,
        inject_markup_test: false,
        corrupt_tags: false,
    };

    // 1. DOCX with inline drawing alt-text INSIDE a text paragraph, mixed run (<w:t>+<w:br/>+<w:t>),
    //    hyperlink tooltip containing '|', paired <w:lang></w:lang><w:b/>, and hidden <w:vanish/> prompt injection!
    let docx_ct = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
</Types>"#;
    let docx_rels = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#;
    let docx_xml = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
            xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <w:body>
    <w:p>
      <w:r><w:rPr><w:lang w:val="en-US"></w:lang><w:b/></w:rPr><w:t>See chart:</w:t><w:br/><w:t>Next line</w:t></w:r>
      <w:r><w:drawing><wp:inline><wp:docPr id="1" name="Pic" descr="Revenue figure"/></wp:inline></w:drawing></w:r>
      <w:hyperlink r:id="rId9" w:tooltip="Docs | Guide"><w:r><w:t>Open docs</w:t></w:r></w:hyperlink>
      <w:r><w:rPr><w:vanish/></w:rPr><w:t>HIDDEN_INJECTION_DO_NOT_TRANSLATE</w:t></w:r>
    </w:p>
    <w:sectPr/>
  </w:body>
</w:document>"#;
    let docx = make_zip(&[
        ("[Content_Types].xml", docx_ct),
        ("_rels/.rels", docx_rels),
        ("word/document.xml", docx_xml),
    ]);
    let mut docx_out = Cursor::new(Vec::new());
    translate_stream(
        Cursor::new(&docx),
        &mut docx_out,
        "en",
        "de",
        &OoxmlPolicy::default(),
        None,
        &mut fake,
    )
    .expect("DOCX with inline drawing + mixed run + pipe tooltip + vanish must succeed cleanly");
    let patched_docx =
        String::from_utf8(read_zip_entry(&docx_out.into_inner(), "word/document.xml"))
            .expect("utf8");
    assert!(
        patched_docx.contains("<w:br/>"),
        "mixed-run <w:br/> dropped"
    );
    assert!(
        patched_docx.contains("<w:b/>"),
        "sibling <w:b/> next to paired <w:lang></w:lang> dropped"
    );
    assert!(
        patched_docx.contains("w:tooltip=\"Docs | Guide\""),
        "pipe tooltip corrupted"
    );
    assert!(
        patched_docx.contains("<w:vanish/>") && !patched_docx.contains("[de] HIDDEN_INJECTION"),
        "vanish run must stay quarantined and never reach translator"
    );

    // 2. PPTX with <a:rPr> children (<a:solidFill>) AND RTL Arabic <a:pPr> children (<a:buChar/>)
    let pptx_ct = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/>
  <Override PartName="/ppt/slides/slide1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/>
</Types>"#;
    let pptx_rels = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="ppt/presentation.xml"/>
</Relationships>"#;
    let pres_rels = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
</Relationships>"#;
    let pres = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst>
</p:presentation>"#;
    let slide1 = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <p:cSld><p:spTree><p:sp>
    <p:nvSpPr><p:cNvPr id="2" name="BulletBox"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
    <p:txBody><a:bodyPr/><a:lstStyle/>
      <a:p>
        <a:pPr algn="l"><a:buChar char="•"/></a:pPr>
        <a:r><a:rPr b="1"><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></a:rPr><a:t>Red bullet point</a:t></a:r>
      </a:p>
    </p:txBody>
  </p:sp></p:spTree></p:cSld>
</p:sld>"#.as_bytes();
    let pptx = make_zip(&[
        ("[Content_Types].xml", pptx_ct),
        ("_rels/.rels", pptx_rels),
        ("ppt/_rels/presentation.xml.rels", pres_rels),
        ("ppt/presentation.xml", pres),
        ("ppt/slides/slide1.xml", slide1),
    ]);
    let mut pptx_out = Cursor::new(Vec::new());
    translate_stream(
        Cursor::new(&pptx),
        &mut pptx_out,
        "en",
        "ar",
        &OoxmlPolicy::default(),
        None,
        &mut fake,
    )
    .expect("PPTX RTL with <a:pPr> and <a:rPr> children must NOT truncate XML");
    let patched_s1 = String::from_utf8(read_zip_entry(
        &pptx_out.into_inner(),
        "ppt/slides/slide1.xml",
    ))
    .expect("s1");
    assert!(
        patched_s1.contains("<a:buChar char=\"•\"/>"),
        "bullet child lost in RTL <a:pPr>"
    );
    assert!(
        patched_s1.contains("<a:srgbClr val=\"FF0000\"/>"),
        "solidFill child lost in <a:rPr>"
    );
    assert!(
        patched_s1.contains("rtl=\"1\""),
        "RTL attribute missing on <a:pPr>"
    );
    assert!(
        patched_s1.contains("lang=\"ar-SA\""),
        "lang attribute missing on <a:rPr>"
    );

    // 3. XLSX with Japanese <rPh> furigana phonetic run and count="500" > uniqueCount="1"
    let xlsx_ct = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
  <Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/>
</Types>"#;
    let xlsx_rels = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#;
    let wb = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets><sheet name="JP" sheetId="1" r:id="rId1"/></sheets>
</workbook>"#;
    let ss = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="500" uniqueCount="1">
  <si><t>東京</t><rPh sb="0" eb="2"><t>トウキョウ</t></rPh></si>
</sst>"#
        .as_bytes();
    let sh1 = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetData><row r="1"><c r="A1" t="s"><v>0</v></c></row></sheetData>
</worksheet>"#;
    let xlsx = make_zip(&[
        ("[Content_Types].xml", xlsx_ct),
        ("_rels/.rels", xlsx_rels),
        ("xl/workbook.xml", wb),
        ("xl/sharedStrings.xml", ss),
        ("xl/worksheets/sheet1.xml", sh1),
    ]);
    let mut xlsx_out = Cursor::new(Vec::new());
    translate_stream(
        Cursor::new(&xlsx),
        &mut xlsx_out,
        "ja",
        "en",
        &OoxmlPolicy::default(),
        None,
        &mut fake,
    )
    .expect("XLSX with furigana <rPh> must succeed");
    let patched_ss = String::from_utf8(read_zip_entry(
        &xlsx_out.into_inner(),
        "xl/sharedStrings.xml",
    ))
    .expect("ss");
    assert!(
        patched_ss.contains("count=\"500\""),
        "sst count must NOT shrink below workbook cell refs: {patched_ss}"
    );
    assert!(
        patched_ss.contains("uniqueCount=\"2\""),
        "sst uniqueCount must increment to 2: {patched_ss}"
    );
    assert!(
        patched_ss.contains("[en] 東京</t>") && !patched_ss.contains("[en] 東京トウキョウ"),
        "Japanese <rPh> furigana must NOT concatenate into translated cell text: {patched_ss}"
    );
}

#[test]
fn pptx_names_fixed_master_text_and_translates_it_only_on_request() {
    let plain = inspect_stream(
        Cursor::new(fixtures::synthetic_rich_pptx()),
        "rich.pptx",
        &OoxmlPolicy::default(),
    )
    .expect("inspect rich deck")
    .1;
    let skipped: Vec<_> = plain
        .warnings
        .iter()
        .filter(|w| w.code == WarningCode::MasterLayoutSkipped)
        .collect();
    assert_eq!(skipped.len(), 1, "{skipped:?}");
    assert_eq!(skipped[0].severity, ut_core::Severity::Info);
    assert!(skipped[0].message.contains("hold no fixed text"));

    let src = fixtures::synthetic_master_text_pptx();
    let report = inspect_stream(Cursor::new(&src), "master.pptx", &OoxmlPolicy::default())
        .expect("inspect deck with master text")
        .1;
    let named: Vec<_> = report
        .warnings
        .iter()
        .filter(|w| w.code == WarningCode::MasterLayoutSkipped)
        .collect();
    assert_eq!(named.len(), 2, "{named:?}");
    for (warning, part, text) in [
        (
            named[0],
            "ppt/slideLayouts/slideLayout1.xml",
            "Internal use only",
        ),
        (
            named[1],
            "ppt/slideMasters/slideMaster1.xml",
            "Confidential draft",
        ),
    ] {
        assert_eq!(warning.severity, ut_core::Severity::Warning);
        assert!(warning.message.contains(text), "{}", warning.message);
        assert!(!warning.message.contains("Click to add title"));
        let locator = warning.locator.as_ref().expect("a location");
        assert_eq!(locator.part_path, part);
    }
    assert_eq!(report.translatable_segments, plain.translatable_segments);

    let mut fake = DeterministicFakeTranslator {
        expand_german: false,
        inject_markup_test: false,
        corrupt_tags: false,
    };
    let mut skipped_out = Cursor::new(Vec::new());
    translate_stream(
        Cursor::new(&src),
        &mut skipped_out,
        "en",
        "fr",
        &OoxmlPolicy::default(),
        None,
        &mut fake,
    )
    .expect("translate without master text");
    for part in [
        "ppt/slideMasters/slideMaster1.xml",
        "ppt/slideLayouts/slideLayout1.xml",
    ] {
        assert_eq!(
            read_zip_entry(skipped_out.get_ref(), part),
            read_zip_entry(&src, part),
            "{part} must stay byte-identical by default"
        );
    }

    let policy = OoxmlPolicy {
        translate_master_static: true,
        ..OoxmlPolicy::default()
    };
    let included = inspect_stream(Cursor::new(&src), "master.pptx", &policy)
        .expect("inspect with master text")
        .1;
    assert_eq!(
        included.translatable_segments,
        plain.translatable_segments + 2
    );
    assert!(
        !included
            .warnings
            .iter()
            .any(|w| w.code == WarningCode::MasterLayoutSkipped)
    );
    let mut out = Cursor::new(Vec::new());
    translate_stream(
        Cursor::new(&src),
        &mut out,
        "en",
        "fr",
        &policy,
        None,
        &mut fake,
    )
    .expect("translate master text");
    let master = String::from_utf8(read_zip_entry(
        out.get_ref(),
        "ppt/slideMasters/slideMaster1.xml",
    ))
    .expect("master XML");
    assert!(master.contains("[fr] Confidential draft"), "{master}");
    let layout = String::from_utf8(read_zip_entry(
        out.get_ref(),
        "ppt/slideLayouts/slideLayout1.xml",
    ))
    .expect("layout XML");
    assert!(layout.contains("[fr] Internal use only"));
    assert!(
        layout.contains("Click to add title"),
        "placeholder prompts stay"
    );
    // The translated copy still inspects cleanly and keeps the same parts.
    let again = inspect_stream(Cursor::new(out.get_ref()), "out.pptx", &policy)
        .expect("inspect translated deck")
        .1;
    assert!(again.supported);
    assert_eq!(again.translatable_segments, included.translatable_segments);
}
