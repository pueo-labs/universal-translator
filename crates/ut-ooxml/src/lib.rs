pub mod docx;
pub mod fixtures;
pub mod patch;
pub mod pptx;
pub mod security;
pub mod xlsx;

use std::io::{Read, Seek, Write};

use ut_core::{
    InspectReport, QaConfig, Segment, SegmentIr, TranslationReceipt, UtError, UtResult, Warning,
    WarningCode,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OoxmlKind {
    Docx,
    Pptx,
    Xlsx,
}

impl OoxmlKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Docx => "docx",
            Self::Pptx => "pptx",
            Self::Xlsx => "xlsx",
        }
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct OoxmlPolicy {
    pub translate_notes: bool,
    pub translate_comments: bool,
    pub translate_alt_text: bool,
    pub translate_master_static: bool,
    pub allow_degraded_tags: bool,
    pub allow_tracked_changes: bool,
    pub allow_macros: bool,
    pub allow_digital_signatures: bool,
    pub auto_rtl_layout: bool,
    /// When true, structurally mirrors translated text into matching `mc:Fallback` VML paragraphs.
    pub mirror_vml_fallback: bool,
    /// When true (used exclusively by human-approved `export_reviewed_document`), skips blocking QA
    /// while still enforcing strict inline tag & XML well-formedness validation.
    pub skip_blocking_qa: bool,
    pub limits: security::OoxmlLimits,
}

impl Default for OoxmlPolicy {
    fn default() -> Self {
        Self {
            translate_notes: true,
            translate_comments: false,
            translate_alt_text: true,
            translate_master_static: false,
            allow_degraded_tags: false,
            allow_tracked_changes: false,
            allow_macros: false,
            allow_digital_signatures: false,
            auto_rtl_layout: true,
            mirror_vml_fallback: false,
            skip_blocking_qa: false,
            limits: security::OoxmlLimits::default(),
        }
    }
}

/// Callback interface translating a single logical segment IR into a target wire string.
pub trait SegmentTranslator {
    fn translate_segment(
        &mut self,
        segment: &Segment,
        source_lang: &str,
        target_lang: &str,
        retry_feedback: Option<&str>,
    ) -> UtResult<String>;

    /// Invoked ONLY after tag validation and blocking QA checks succeed, so checkpointing and
    /// document context windows never persist rejected/unvalidated LLM outputs.
    fn on_segment_accepted(&mut self, _segment: &Segment, _target_ir: &SegmentIr) -> UtResult<()> {
        Ok(())
    }
}

fn read_archive_bounded<R: Read>(mut reader: R, max_bytes: u64) -> UtResult<Vec<u8>> {
    let mut raw = Vec::new();
    let cap = max_bytes.saturating_add(1);
    reader.by_ref().take(cap).read_to_end(&mut raw)?;
    if raw.len() as u64 > max_bytes {
        return Err(UtError::SecurityRefusal {
            code: "ARCHIVE_TOO_LARGE".into(),
            message: format!("Input archive exceeded safety size cap ({max_bytes} bytes)"),
        });
    }
    Ok(raw)
}

#[derive(Debug, Clone)]
pub struct TranslateOutcome {
    pub warnings: Vec<Warning>,
    pub translated: usize,
    pub unchanged: usize,
    pub skipped: usize,
    pub suspicious: usize,
    pub inaccessible: usize,
    pub total_segments: usize,
}

/// Detect exact OOXML format or sniff encrypted/legacy OLE2 before opening as ZIP.
pub fn inspect_stream<R: Read + Seek>(
    reader: R,
    source_path: &str,
    policy: &OoxmlPolicy,
) -> UtResult<(OoxmlKind, InspectReport)> {
    let raw = read_archive_bounded(reader, policy.limits.max_archive_bytes)?;
    let source_sha256 = ut_core::sha256_bytes(&raw);

    security::sniff_container(&raw)?;

    let cursor = std::io::Cursor::new(raw.as_slice());
    let mut archive = security::open_zip_strict(cursor, &policy.limits)?;
    let kind = security::detect_ooxml_kind(&mut archive, &policy.limits)?;

    let mut report = match kind {
        OoxmlKind::Docx => docx::inspect_docx(&mut archive, source_path, source_sha256, policy)?,
        OoxmlKind::Pptx => pptx::inspect_pptx(&mut archive, source_path, source_sha256, policy)?,
        OoxmlKind::Xlsx => xlsx::inspect_xlsx(&mut archive, source_path, source_sha256, policy)?,
    };

    report.supported = report.blockers.is_empty();
    Ok((kind, report))
}

/// Extract canonical segments (with context hashes and advisory anchors) from a DOCX/PPTX/XLSX stream.
pub fn extract_segments_stream<R: Read + Seek>(
    reader: R,
    policy: &OoxmlPolicy,
) -> UtResult<(OoxmlKind, Vec<Segment>, Vec<Warning>)> {
    let raw = read_archive_bounded(reader, policy.limits.max_archive_bytes)?;
    security::sniff_container(&raw)?;
    let cursor = std::io::Cursor::new(raw.as_slice());
    let mut archive = security::open_zip_strict(cursor, &policy.limits)?;
    let kind = security::detect_ooxml_kind(&mut archive, &policy.limits)?;

    let (mut segments, warnings) = match kind {
        OoxmlKind::Docx => docx::extract_docx_segments(&mut archive, policy)?,
        OoxmlKind::Pptx => pptx::extract_pptx_segments(&mut archive, policy)?,
        OoxmlKind::Xlsx => xlsx::extract_xlsx_segments(&mut archive, policy)?,
    };
    Segment::compute_context_hashes(&mut segments);
    Ok((kind, segments, warnings))
}

/// Surgically translate an OOXML stream into `writer`, copying untouched ZIP parts raw and patching only mutated XML.
#[allow(clippy::too_many_arguments)]
pub fn translate_stream<R: Read + Seek, W: Write + Seek, T: SegmentTranslator>(
    reader: R,
    writer: W,
    source_lang: &str,
    target_lang: &str,
    policy: &OoxmlPolicy,
    glossary: Option<&ut_core::Glossary>,
    translator: &mut T,
) -> UtResult<(OoxmlKind, TranslateOutcome)> {
    let raw = read_archive_bounded(reader, policy.limits.max_archive_bytes)?;
    security::sniff_container(&raw)?;

    let cursor = std::io::Cursor::new(raw.as_slice());
    let mut archive = security::open_zip_strict(cursor, &policy.limits)?;
    let kind = security::detect_ooxml_kind(&mut archive, &policy.limits)?;

    let qa_cfg = QaConfig::new(source_lang, target_lang);
    let outcome = match kind {
        OoxmlKind::Docx => docx::translate_docx(
            &mut archive,
            writer,
            source_lang,
            target_lang,
            policy,
            glossary,
            &qa_cfg,
            translator,
        )?,
        OoxmlKind::Pptx => pptx::translate_pptx(
            &mut archive,
            writer,
            source_lang,
            target_lang,
            policy,
            glossary,
            &qa_cfg,
            translator,
        )?,
        OoxmlKind::Xlsx => xlsx::translate_xlsx(
            &mut archive,
            writer,
            source_lang,
            target_lang,
            policy,
            glossary,
            &qa_cfg,
            translator,
        )?,
    };

    Ok((kind, outcome))
}

fn is_actionable_qa_warning(code: WarningCode) -> bool {
    matches!(
        code,
        WarningCode::BindingMismatch
            | WarningCode::PolarityShift
            | WarningCode::NumberMismatch
            | WarningCode::CurrencyMutation
            | WarningCode::UnitMutation
            | WarningCode::DateMismatch
            | WarningCode::GlossaryForbidden
            | WarningCode::GlossaryMissing
            | WarningCode::UnmatchedPlaceholder
            | WarningCode::UrlOrCodeMismatch
    )
}

fn score_ooxml_warnings(warnings: &[Warning]) -> (usize, usize) {
    let blocking = warnings
        .iter()
        .filter(|w| w.severity == ut_core::Severity::Blocking)
        .count();
    (blocking, warnings.len())
}

/// Helper invoking the translator with bounded monotonic repair (at most 1 retry on tag or actionable QA violations).
pub(crate) fn translate_with_validation<T: SegmentTranslator>(
    seg: &Segment,
    source_lang: &str,
    target_lang: &str,
    policy: &OoxmlPolicy,
    glossary: Option<&ut_core::Glossary>,
    qa_cfg: &QaConfig,
    translator: &mut T,
) -> UtResult<(Option<SegmentIr>, Vec<Warning>, bool)> {
    let mut warnings = Vec::new();
    let mut retry_feedback: Option<String> = None;
    let mut best_valid: Option<(SegmentIr, Vec<Warning>, (usize, usize))> = None;
    let mut best_blocking: Option<(Vec<Warning>, (usize, usize))> = None;

    for attempt in 0..2 {
        let raw_out = translator.translate_segment(
            seg,
            source_lang,
            target_lang,
            retry_feedback.as_deref(),
        )?;
        let (clean_out, stripped) = ut_core::ir::strip_illegal_xml10_chars(&raw_out);
        if stripped > 0 {
            warnings.push(Warning {
                code: WarningCode::IllegalXmlCharsStripped,
                severity: ut_core::Severity::Warning,
                locator: Some(seg.locator.clone()),
                message: format!(
                    "Stripped {stripped} illegal XML 1.0 control character(s) from model output"
                ),
                detail: None,
            });
        }

        match seg.ir.parse_wire_output(&clean_out) {
            Ok(target_ir) => {
                let qa = ut_core::check_segment_qa(
                    &seg.ir,
                    &target_ir,
                    glossary,
                    Some(&seg.locator),
                    qa_cfg,
                );
                let blocking = !policy.skip_blocking_qa && qa.has_blocking();
                let score = (
                    usize::from(blocking)
                        .saturating_mul(score_ooxml_warnings(&qa.warnings).0.max(1)),
                    qa.warnings.len(),
                );
                let directives: Vec<String> = qa
                    .warnings
                    .iter()
                    .filter(|w| {
                        w.severity == ut_core::Severity::Blocking
                            || is_actionable_qa_warning(w.code)
                    })
                    .map(|w| format!("[{:?}] {}", w.code, w.message))
                    .collect();

                if !policy.skip_blocking_qa && attempt == 0 && !directives.is_empty() {
                    if blocking {
                        best_blocking = Some((qa.warnings, score));
                    } else {
                        best_valid = Some((target_ir, qa.warnings, score));
                    }
                    retry_feedback = Some(directives.join("; "));
                    continue;
                }

                if attempt == 1 {
                    if let Some((prev_ir, prev_warns, prev_score)) = best_valid.take() {
                        if blocking || !(score < prev_score && score.0 <= prev_score.0) {
                            let suspicious = !prev_warns.is_empty();
                            warnings.extend(prev_warns);
                            translator.on_segment_accepted(seg, &prev_ir)?;
                            return Ok((Some(prev_ir), warnings, suspicious));
                        }
                    } else if let Some((prev_warns, prev_score)) = best_blocking.take()
                        && blocking
                        && !(score < prev_score && score.0 <= prev_score.0)
                    {
                        warnings.extend(prev_warns);
                        return Ok((None, warnings, true));
                    }
                }

                if blocking {
                    // Fail closed on persistent blocking QA / prompt-injection violations: preserve original source!
                    warnings.extend(qa.warnings);
                    return Ok((None, warnings, true));
                }
                let suspicious = !qa.warnings.is_empty();
                warnings.extend(qa.warnings);
                translator.on_segment_accepted(seg, &target_ir)?;
                return Ok((Some(target_ir), warnings, suspicious));
            }
            Err(tag_errs) => {
                let summary = tag_errs
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("; ");
                if attempt == 0 {
                    retry_feedback = Some(summary);
                    continue;
                }
                if let Some((prev_ir, prev_warns, _)) = best_valid.take() {
                    let suspicious = !prev_warns.is_empty();
                    warnings.extend(prev_warns);
                    translator.on_segment_accepted(seg, &prev_ir)?;
                    return Ok((Some(prev_ir), warnings, suspicious));
                }
                warnings.push(Warning {
                    code: WarningCode::UnmatchedPlaceholder,
                    severity: ut_core::Severity::Blocking,
                    locator: Some(seg.locator.clone()),
                    message: format!("Tag validation failed after retry: {summary}"),
                    detail: Some(clean_out.clone()),
                });
                let has_non_degradable = seg
                    .ir
                    .tags
                    .values()
                    .any(|t| t.kind == ut_core::InlineTagKind::Placeholder || !t.can_copy);
                if policy.allow_degraded_tags && !has_non_degradable {
                    let plain = strip_wire_tags_best_effort(&clean_out);
                    let degraded = SegmentIr::plain(plain);
                    let degraded_qa = ut_core::check_segment_qa(
                        &SegmentIr::plain(seg.ir.plain_text()),
                        &degraded,
                        glossary,
                        Some(&seg.locator),
                        qa_cfg,
                    );
                    if !policy.skip_blocking_qa && degraded_qa.has_blocking() {
                        warnings.extend(degraded_qa.warnings);
                        return Ok((None, warnings, true));
                    }
                    warnings.extend(degraded_qa.warnings);
                    warnings.push(Warning {
                        code: WarningCode::DegradedFormatting,
                        severity: ut_core::Severity::Warning,
                        locator: Some(seg.locator.clone()),
                        message:
                            "Degraded formatting fallback applied (plain text in base run style)"
                                .into(),
                        detail: None,
                    });
                    translator.on_segment_accepted(seg, &degraded)?;
                    return Ok((Some(degraded), warnings, true));
                }
                // Strict default: keep original source segment intact!
                return Ok((None, warnings, true));
            }
        }
    }

    Err(UtError::Internal("unreachable retry exit".into()))
}

fn strip_wire_tags_best_effort(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            let rest = &s[i..];
            if let Some(end) = rest.find('>') {
                let tag = &rest[1..end];
                let is_wire = (tag.starts_with('g')
                    || tag.starts_with("/g")
                    || (tag.starts_with('x') && tag.ends_with('/')))
                    && tag
                        .trim_start_matches('/')
                        .trim_start_matches(['g', 'x'])
                        .trim_end_matches('/')
                        .bytes()
                        .all(|b| b.is_ascii_digit());
                if is_wire {
                    i += end + 1;
                    continue;
                }
            }
        }
        let ch = s[i..].chars().next().unwrap_or('\0');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

pub fn is_rtl_language(lang: &str) -> bool {
    matches!(
        ut_core::glossary::primary_lang(lang)
            .to_ascii_lowercase()
            .as_str(),
        "ar" | "he" | "fa" | "ur" | "ps" | "yi"
    )
}

pub fn build_receipt_placeholder(_r: &TranslationReceipt) {}
