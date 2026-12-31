pub mod assistant;
pub mod captions;
pub mod comedy;
pub mod discovery;
pub mod doctor;
mod hardware;
pub mod harness;
pub mod langpack;
pub mod language_lab;
pub mod live_captions;
pub mod morphology_fst;
pub mod multimodal_discover;
pub mod patterns;
mod quick;
pub mod repair;
pub mod short_film;
pub mod speech;
pub mod track;
pub mod track_link;
pub mod vision;
pub use langpack::{
    CompositionalScaffold, ScaffoldToken, build_compositional_scaffold,
    build_langpack_repair_directives,
};
pub use multimodal_discover::{
    AudioDiscoveryReport, AudioUnitSpan, NegativeControlsReport, SolariBenchReport,
    SolariSeedMetrics, TextDiscoveryReport, TextTypologicalSketch, VisualDiscoveryReport,
    decode_png_to_gray, discover_audio_wav, discover_text, discover_text_file,
    discover_visual_image, encode_gray_png, run_solari_multimodal_bench,
};
pub use quick::{QuickResult, QuickSession, QuickSpanInput, QuickTiming};
mod batch;
mod json_catalog_job;
mod recovery;
use recovery::*;

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::time::Instant;

pub use doctor::{DeviceDoctorReport, InstalledPackStatus, RuntimeProbe, run_doctor};
use serde::{Deserialize, Serialize};
pub use ut_audio::SubtitleMode;
use ut_audio::{
    AsrBackend, EnergySpectralVad, FakeAsrBackend, SubtitleFormat, WhisperCppCliBackend,
    decode_audio_file, emit_bilingual_subtitles, emit_srt, emit_webvtt, merge_cues_to_turns,
    parse_srt, parse_webvtt, resegment_utterances_to_cues, transcribe_pcm_with_guardrails,
};
use ut_core::prompt::ContextPair;
use ut_core::{
    CancelToken, CollisionPolicy, Coverage, DetectedLanguage, Glossary, InspectReport, JobId,
    ModelExecutionInfo, PromptConfig, PromptMode, QaConfig, SCHEMA_VERSION, Segment, SegmentIr,
    Severity, StyleProfile, TermMatchOutcome, TranslationReceipt, TranslationRequest, UtError,
    UtResult, Warning, WarningCode, detect_language, sha256_bytes, sha256_file,
};
pub use ut_formats::{CatalogContextMap, CatalogKeyContext, normalize_file_format_mode};
use ut_formats::{
    CheckedTranslation, JSON_CATALOG_FORMAT_LABEL, JSON_CATALOG_PART_PATH, SegmentContext,
    encode_catalog_review_edit, export_xliff_22, extract_json_catalog_segments,
    format_catalog_translator_note, import_xliff_22, inspect_pdf_bytes, is_json_catalog_mode,
    parse_json_catalog_strict, render_catalog_ir, segment_sentences_srx,
    translate_android_strings_xml_checked, translate_arb_json_checked,
    translate_fluent_ftl_checked, translate_html_surgical_checked, translate_icu_message_checked,
    translate_markdown_surgical_checked, translate_po_checked, translate_xcstrings_checked,
    verify_placeholder_parity,
};
use ut_model_ipc::{WorkerConfig, WorkerSupervisor};
use ut_ooxml::{
    OoxmlPolicy, SegmentTranslator, extract_segments_stream, inspect_stream, translate_stream,
};
use ut_registry::ModelRegistry;
use ut_store::{
    SegmentProvenance, StagedOutput, StoredSegment, StoredSegmentRevision, TmEntry, UtStore,
    commit_staged_file, derive_output_path,
};

#[derive(Debug, Clone)]
pub struct TranslateJobOptions {
    pub input_path: PathBuf,
    pub output_path: Option<PathBuf>,
    pub source_lang: String,
    pub target_lang: String,
    pub backend_spec: String,
    pub asr_spec: String,
    pub worker_exe: PathBuf,
    pub project_id: String,
    pub db_path: Option<PathBuf>,
    pub glossary: Option<Glossary>,
    pub style: StyleProfile,
    pub collision: CollisionPolicy,
    pub allow_ffmpeg: bool,
    pub bilingual_subtitles: bool,
    pub subtitle_mode: SubtitleMode,
    pub write_receipt_file: bool,
    pub ooxml_policy: OoxmlPolicy,
    /// Optional prior SQLite `doc_rev_id` to run live 4-tier incremental alignment against (`--revise-from`).
    pub revise_from_doc_rev_id: Option<String>,
    pub concurrency: usize,
    /// Explicit opt-in format mode (e.g. `"json-catalog"`). Arbitrary JSON remains refused without opt-in.
    pub format_mode: Option<String>,
    /// Optional per-key context map for keyed JSON localization catalogs.
    pub catalog_context: Option<CatalogContextMap>,
}

#[derive(Debug, Clone)]
pub struct BatchJobOptions {
    pub input_dir: PathBuf,
    pub output_dir: PathBuf,
    pub recursive: bool,
    pub extensions: Vec<String>,
    pub source_lang: String,
    pub target_lang: String,
    pub backend_spec: String,
    pub asr_spec: String,
    pub worker_exe: PathBuf,
    pub project_id: String,
    pub db_path: Option<PathBuf>,
    pub glossary: Option<Glossary>,
    pub style: StyleProfile,
    pub collision: CollisionPolicy,
    pub allow_ffmpeg: bool,
    pub write_receipt_files: bool,
    pub concurrency: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchFileOutcome {
    pub source_path: String,
    pub status: String,
    pub output_path: Option<String>,
    pub job_id: Option<String>,
    pub warnings_count: usize,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchReport {
    pub schema_version: u32,
    pub input_dir: String,
    pub output_dir: String,
    pub total_files: usize,
    #[serde(default)]
    pub reused: usize,
    #[serde(default)]
    pub pending: usize,
    #[serde(default)]
    pub worker_spawns: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub elapsed_ms: u64,
    pub files: Vec<BatchFileOutcome>,
}

impl TranslateJobOptions {
    pub fn default_worker_exe() -> PathBuf {
        std::env::current_exe().unwrap_or_else(|_| PathBuf::from("translator"))
    }
}

/// Review row shared by CLI (`translator review list`) and native Desktop Review tab.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewRow {
    pub db_seg_id: String,
    pub seg_id: String,
    pub seq_index: i64,
    pub locator_display: String,
    pub source_plain: String,
    pub source_wire: String,
    pub target_plain: String,
    pub target_wire: String,
    pub provenance: SegmentProvenance,
    pub active_rev_id: Option<String>,
    pub base_rev_id: Option<String>,
    pub base_target_wire: Option<String>,
    pub stale_reasons: Vec<String>,
}

/// Detect dominant source language of a file locally with zero network or model calls.
pub fn detect_file_language(path: &Path) -> UtResult<DetectedLanguage> {
    Ok(identify_file(path)?.detection)
}

pub fn is_recording(path: &Path) -> bool {
    matches!(
        ext_lower(path).as_str(),
        "wav" | "flac" | "mp3" | "ogg" | "m4a" | "mp4" | "mkv" | "webm" | "opus" | "aac"
    )
}

pub fn identify_file(path: &Path) -> UtResult<ut_core::Identification> {
    if !path.exists() {
        return Err(UtError::UnsupportedInput {
            code: "FILE_NOT_FOUND".into(),
            message: format!("Input file does not exist: {}", path.display()),
        });
    }
    let ext = ext_lower(path);
    let mut truncated = false;
    let inspect_only = |format: &str, evidence: &str, action: &str| {
        let mut r = ut_core::identify_text("");
        r.status = ut_core::IdentificationStatus::Unknown;
        r.format = format.to_string();
        r.operation = "inspect_only";
        r.evidence = evidence.to_string();
        r.action = action.to_string();
        r
    };
    if is_recording(path) {
        return Ok(inspect_only(
            &ext,
            "Audio needs a transcript for identification.",
            "Transcribe the recording or choose a source language.",
        ));
    }
    let sample = match ext.as_str() {
        "pdf" => {
            let mut data = Vec::new();
            File::open(path)?
                .take(16 * 1024 * 1024 + 1)
                .read_to_end(&mut data)?;
            let details = inspect_pdf_bytes(&data)?;
            let mut r = inspect_only(
                "pdf",
                "PDF structure only. No text was extracted.",
                "Inspect the original or supply a transcription.",
            );
            r.truncated = data.len() > 16 * 1024 * 1024;
            if details.encrypted {
                r.container_evidence.push("encryption_marker");
            }
            if details.has_signatures {
                r.container_evidence.push("signature_marker");
            }
            return Ok(r);
        }
        "docx" | "pptx" | "xlsx" => {
            let (_, segs, _) =
                match extract_segments_stream(File::open(path)?, &OoxmlPolicy::default()) {
                    Err(UtError::UnsupportedInput { code, .. }) if code == "ENCRYPTED_OOXML" => {
                        let mut r = inspect_only(
                            "ole2",
                            "The Office container has encrypted package markers.",
                            "Select a readable copy to inspect its text.",
                        );
                        r.container_evidence.push("encrypted_package_marker");
                        return Ok(r);
                    }
                    result => result?,
                };
            let mut s = String::new();
            let length = segs.len();
            for (index, seg) in segs.into_iter().enumerate() {
                s.push_str(&seg.source_plain);
                s.push('\n');
                if s.len() >= 4096 {
                    truncated = index + 1 < length;
                    break;
                }
            }
            s
        }
        "json" if path.to_string_lossy().ends_with(".ut-transcript.json") => {
            let (tr, _) = captions::load(path)?;
            tr.units
                .into_iter()
                .map(|u| u.text)
                .collect::<Vec<_>>()
                .join("\n")
        }
        _ => {
            let mut bytes = Vec::new();
            File::open(path)?.take(65537).read_to_end(&mut bytes)?;
            truncated = bytes.len() > 65536;
            bytes.truncate(65536);
            let text = match std::str::from_utf8(&bytes) {
                Ok(text) if !text.contains('\0') => text,
                Err(err) if truncated && err.error_len().is_none() && !bytes.contains(&0) => {
                    std::str::from_utf8(&bytes[..err.valid_up_to()]).unwrap_or_default()
                }
                _ => {
                    let mut report = inspect_only(
                        "opaque_bytes",
                        "No readable UTF-8 sample.",
                        "Inspect the file format before choosing a local reader.",
                    );
                    report.truncated = truncated;
                    return Ok(report);
                }
            };
            if matches!(ext.as_str(), "html" | "htm" | "xml" | "srt" | "vtt") {
                strip_markup_for_lang_detect(text, 4096)
            } else {
                text.to_owned()
            }
        }
    };
    let mut report = ut_core::identify_text(&sample);
    if !ext.is_empty() {
        report.format = ext;
    }
    report.truncated |= truncated;
    Ok(report)
}

/// Report only support declared in a selected pack. Other backends have no local pair inventory.
pub fn identify_route(
    mut report: ut_core::Identification,
    source: &str,
    target: Option<&str>,
    backend: &str,
) -> UtResult<ut_core::Identification> {
    if report.operation == "inspect_only" {
        ut_core::validate_lang_code(source, true)?;
        if let Some(tag) = target {
            ut_core::validate_lang_code(tag, false)?;
        }
        report.target = target.map(String::from);
        report.pair_support = "not_applicable";
        return Ok(report);
    }
    report = report.with_source(source)?;
    if let Some(target) = target {
        ut_core::validate_lang_code(target, false)?;
        report.target = Some(target.into());
        if let Some(pack) = backend.strip_prefix("pack:")
            && let Ok(from) = report.source()
        {
            let manifest = match ModelRegistry::open(ModelRegistry::default_root())?.manifest(pack)
            {
                Err(UtError::ModelNotInstalled(_)) => {
                    report.action = format!(
                        "Pack {pack} is not installed. Import it in Models or choose an installed pack for {from} to {target}."
                    );
                    report.pair_support = "missing_pack";
                    return Ok(report);
                }
                other => other?,
            };
            if manifest.supports_translation(from, target) {
                report.pair_support = "declared";
            } else {
                report.action = format!(
                    "Pack {pack} does not declare text translation for {from} to {target}. Select another installed pack."
                );
                report.pair_support = "unsupported";
            }
        } else if backend == "hy-mt3:7b" && report.source().is_ok() {
            if ut_core::languages::hy_target(target).is_ok() {
                report.pair_support = "prompt_configured";
            } else {
                report.action =
                    format!("Hy-MT3 has no prompt for {target}. Choose another model or language.");
                report.pair_support = "unsupported";
            }
        } else if matches!(backend, "index:q4" | "index:q6")
            && let Ok(from) = report.source()
        {
            if ut_core::index::validate_pair(from, target).is_ok() {
                report.pair_support = "prompt_configured";
            } else {
                report.action = format!(
                    "Index has no prompt for {from} to {target}. Choose another model or language."
                );
                report.pair_support = "unsupported";
            }
        } else if backend == "fake" || backend.starts_with("fake:") {
            report.pair_support = "demo_only";
        }
    }
    Ok(report)
}

fn strip_markup_for_lang_detect(raw: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => {
                in_tag = true;
                out.push(' ');
            }
            '>' => in_tag = false,
            _ if !in_tag => {
                out.push(ch);
                if out.len() >= max_chars {
                    break;
                }
            }
            _ => {}
        }
    }
    out
}

pub fn default_db_path() -> PathBuf {
    if let Ok(p) = std::env::var("UT_DB_PATH") {
        return PathBuf::from(p);
    }
    if let Some(base) = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("XDG_DATA_HOME"))
        .map(PathBuf::from)
    {
        return base.join("UniversalTranslator").join("jobs.utdb");
    }
    PathBuf::from(".ut-jobs.utdb")
}

/// Maximum bounded read size for text, localization, and subtitle files (64 MiB).
const MAX_TEXT_INPUT_BYTES: u64 = 64 * 1024 * 1024;

fn read_bounded_file(path: &Path, max_bytes: u64, label: &str) -> UtResult<Vec<u8>> {
    let f = File::open(path)?;
    if !f.metadata()?.is_file() {
        return Err(UtError::UnsupportedInput {
            code: "FILE_NOT_REGULAR".into(),
            message: format!("{label} must be a regular file: {}", path.display()),
        });
    }
    let mut bytes = Vec::new();
    f.take(max_bytes + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max_bytes {
        return Err(UtError::SecurityRefusal {
            code: "INPUT_FILE_TOO_LARGE".into(),
            message: format!("{label} exceeded {max_bytes}-byte safety cap"),
        });
    }
    Ok(bytes)
}

fn read_bounded_utf8(path: &Path, max_bytes: u64, label: &str) -> UtResult<String> {
    let bytes = read_bounded_file(path, max_bytes, label)?;
    String::from_utf8(bytes).map_err(|_| UtError::UnsupportedInput {
        code: "INVALID_UTF8".into(),
        message: format!("{label} must be valid UTF-8: {}", path.display()),
    })
}

/// Inspect any supported file without starting a model worker or touching the network.
pub fn inspect_file(path: &Path, policy: &OoxmlPolicy) -> UtResult<InspectReport> {
    inspect_file_with_options(path, policy, None, None)
}

/// Inspect a file with an optional explicit format mode (e.g. `json-catalog`) and per-key context.
/// Arbitrary `.json` files remain refused with `UNSUPPORTED_FORMAT` unless explicitly opted in.
pub fn inspect_file_with_options(
    path: &Path,
    policy: &OoxmlPolicy,
    format_mode: Option<&str>,
    catalog_context: Option<&CatalogContextMap>,
) -> UtResult<InspectReport> {
    let normalized_mode = normalize_file_format_mode(format_mode)?;
    if catalog_context.is_some() && !is_json_catalog_mode(normalized_mode.as_deref()) {
        return Err(UtError::Usage(
            "--context is only supported with --format json-catalog.".into(),
        ));
    }
    if !path.exists() {
        return Err(UtError::UnsupportedInput {
            code: "FILE_NOT_FOUND".into(),
            message: format!("Input file does not exist: {}", path.display()),
        });
    }
    if !path.is_file() {
        return Err(UtError::UnsupportedInput {
            code: "FILE_NOT_REGULAR".into(),
            message: format!("Input path must be a regular file: {}", path.display()),
        });
    }
    if is_json_catalog_mode(normalized_mode.as_deref()) {
        let src = read_bounded_utf8(path, MAX_TEXT_INPUT_BYTES, "Input file")?;
        let sha = sha256_bytes(src.as_bytes());
        let doc = parse_json_catalog_strict(&src)?;
        let translatable = doc.translatable_count(catalog_context);
        return Ok(InspectReport {
            schema_version: SCHEMA_VERSION,
            source_path: path.display().to_string(),
            source_sha256: sha,
            format: JSON_CATALOG_FORMAT_LABEL.to_string(),
            supported: true,
            translatable_segments: translatable,
            parts_inspected: 1,
            skipped_parts: vec![],
            blockers: vec![],
            warnings: vec![],
        });
    }
    let ext = ext_lower(path);
    match ext.as_str() {
        "docx" | "pptx" | "xlsx" | "doc" | "ppt" | "xls" => {
            let f = File::open(path)?;
            let (_, rep) = inspect_stream(f, &path.display().to_string(), policy)?;
            Ok(rep)
        }
        "md" | "markdown" | "html" | "htm" | "txt" | "srt" | "vtt" | "po" | "xcstrings" | "xml"
        | "ftl" | "mf2" | "arb" => {
            let bytes = read_bounded_file(path, MAX_TEXT_INPUT_BYTES, "Input file")?;
            let sha = sha256_bytes(&bytes);
            let text = String::from_utf8_lossy(&bytes);
            let segments = if ext == "txt" {
                let det = detect_language(&text);
                text.lines()
                    .filter(|l| !l.trim().is_empty())
                    .map(|l| segment_sentences_srx(l, &det.lang).len().max(1))
                    .sum()
            } else {
                text.lines().filter(|l| !l.trim().is_empty()).count()
            };
            Ok(InspectReport {
                schema_version: SCHEMA_VERSION,
                source_path: path.display().to_string(),
                source_sha256: sha,
                format: ext,
                supported: true,
                translatable_segments: segments,
                parts_inspected: 1,
                skipped_parts: vec![],
                blockers: vec![],
                warnings: vec![],
            })
        }
        "json" if path.to_string_lossy().ends_with(".ut-transcript.json") => {
            let (tr, sha) = captions::load(path)?;
            let speech = tr
                .units
                .iter()
                .filter(|u| u.kind == ut_audio::asr::TranscriptUnitKind::Speech)
                .count();
            Ok(InspectReport {
                schema_version: SCHEMA_VERSION,
                source_path: path.display().to_string(),
                source_sha256: sha,
                format: "ut-transcript".into(),
                supported: true,
                translatable_segments: speech,
                parts_inspected: 1,
                skipped_parts: vec![],
                blockers: vec![],
                warnings: tr.warnings,
            })
        }
        "wav" | "flac" | "mp3" | "ogg" | "m4a" | "mp4" | "mkv" | "webm" | "opus" | "aac" => {
            let sha = sha256_file(path)?;
            Ok(InspectReport {
                schema_version: SCHEMA_VERSION,
                source_path: path.display().to_string(),
                source_sha256: sha,
                format: ext,
                supported: true,
                translatable_segments: 0,
                parts_inspected: 1,
                skipped_parts: vec![],
                blockers: vec![],
                warnings: vec![],
            })
        }
        "pdf" => {
            let mut f = File::open(path)?;
            let mut buf = Vec::new();
            const MAX_PDF_INSPECT: u64 = 100 * 1024 * 1024;
            f.by_ref().take(MAX_PDF_INSPECT + 1).read_to_end(&mut buf)?;
            if buf.len() as u64 > MAX_PDF_INSPECT {
                return Err(UtError::SecurityRefusal {
                    code: "PDF_TOO_LARGE".into(),
                    message: "PDF exceeded 100 MiB inspection cap".into(),
                });
            }
            let sha = sha256_bytes(&buf);
            let pdf = inspect_pdf_bytes(&buf)?;
            let mut blockers = vec![Warning {
                code: WarningCode::PdfFidelityTier,
                severity: Severity::Blocking,
                locator: None,
                message: format!(
                    "PDF {} ({} page(s)) is a separate reading/OCR fidelity tier (not an editable OOXML round-trip format)",
                    pdf.pdf_version, pdf.page_count
                ),
                detail: None,
            }];
            let mut warnings = Vec::new();
            if pdf.encrypted {
                blockers.push(Warning {
                    code: WarningCode::WriteProtected,
                    severity: Severity::Blocking,
                    locator: None,
                    message:
                        "PDF contains an /Encrypt dictionary (password-protected/encrypted PDF)"
                            .into(),
                    detail: None,
                });
            }
            if !pdf.has_text_layer && pdf.has_images {
                warnings.push(Warning {
                    code: WarningCode::ImageTextUnhandled,
                    severity: Severity::Warning,
                    locator: None,
                    message: "PDF appears to be scanned/image-only (no embedded text layer detected; requires local OCR tier)".into(),
                    detail: None,
                });
            }
            if pdf.has_signatures {
                warnings.push(Warning {
                    code: WarningCode::DigitalSignature,
                    severity: Severity::Warning,
                    locator: None,
                    message: "PDF contains digital signature fields (/Sig / /ByteRange)".into(),
                    detail: None,
                });
            }
            Ok(InspectReport {
                schema_version: SCHEMA_VERSION,
                source_path: path.display().to_string(),
                source_sha256: sha,
                format: "pdf".into(),
                supported: false,
                translatable_segments: 0,
                parts_inspected: pdf.page_count,
                skipped_parts: vec![path.display().to_string()],
                blockers,
                warnings,
            })
        }
        "json" => Err(UtError::UnsupportedInput {
            code: "UNSUPPORTED_FORMAT".into(),
            message: "Unsupported file extension '.json'. Arbitrary JSON is not translated automatically; pass --format json-catalog for keyed JSON localization catalogs.".into(),
        }),
        other => Err(UtError::UnsupportedInput {
            code: "UNSUPPORTED_FORMAT".into(),
            message: format!("Unsupported file extension '.{other}'"),
        }),
    }
}

/// Bridge from `WorkerSupervisor` (isolated out-of-process worker) + SQLite checkpointing
/// + live project TM / ICE auto-reuse & Fuzzy Match Repair to `ut_ooxml::SegmentTranslator`.
struct WorkerSegmentBridge<'a> {
    supervisor: &'a mut WorkerSupervisor,
    store: Option<&'a mut UtStore>,
    doc_rev_id: Option<String>,
    canonical_segments: HashMap<String, Segment>,
    revision_plans: HashMap<String, (ut_review::AlignedSegmentPlan, Option<String>)>,
    project_tm: Vec<TmEntry>,
    style_hash: String,
    job_id: JobId,
    glossary: Option<&'a Glossary>,
    langpack: Option<&'a langpack::LanguagePack>,
    style: StyleProfile,
    prompt_cfg: PromptConfig,
    cancel: CancelToken,
    past_context: Vec<ContextPair>,
    prefetched_segments: HashMap<String, String>,
    pending_checkpoints: HashMap<String, (SegmentProvenance, Vec<(String, String)>)>,
    pending_langpack_feedback: HashMap<String, String>,
    last_langpack_valid: HashMap<String, String>,
    reused_ice: usize,
    reused_tm: usize,
    reused_checkpoint: usize,
    worker_calls: usize,
}

fn filter_langpack_polarity_warnings(
    pack: &langpack::LanguagePack,
    src_plain: &str,
    src_lang: &str,
    audit: &langpack::LangPackAudit,
    warns: &mut Vec<Warning>,
) {
    if !audit.paradigm_consistent || !langpack::source_has_neg_gloss(pack, src_plain) {
        return;
    }
    let src_neg =
        ut_core::qa::extract_invariants(&SegmentIr::plain(src_plain), src_lang).negation_events;
    if src_neg == 0 {
        warns.retain(|w| w.code != WarningCode::PolarityShift);
    }
}

fn build_combined_repair_feedback(
    pack_opt: Option<&langpack::LanguagePack>,
    target_lang: &str,
    warns: &[Warning],
    acc: bool,
    audit_opt: Option<&langpack::LangPackAudit>,
) -> Option<String> {
    let mut directives = crate::repair::build_repair_counter_evidence(warns);
    if !acc && directives.is_empty() {
        directives.push(
            "[DegradedFormatting] Keep segment non-empty and preserve inline structure without extra line breaks."
                .into(),
        );
    }
    if let (Some(pack), Some(audit)) = (pack_opt, audit_opt)
        && (!audit.passed || (audit.abstention_recommended && !audit.model_abstained))
    {
        directives.extend(langpack::build_langpack_repair_counter_evidence(
            pack,
            audit,
            target_lang,
        ));
    }
    if directives.is_empty() {
        None
    } else {
        Some(directives.join("; "))
    }
}

fn is_better_repair_candidate(
    acc0: bool,
    warns0: &[Warning],
    audit0_opt: Option<&langpack::LangPackAudit>,
    acc1: bool,
    warns1: &[Warning],
    audit1_opt: Option<&langpack::LangPackAudit>,
) -> bool {
    let qa_score0 = (usize::from(!acc0), warns0.len());
    let qa_score1 = (usize::from(!acc1), warns1.len());
    let qa_no_worse = acc1 >= acc0 && warns1.len() <= warns0.len();
    let qa_strictly_better = qa_score1 < qa_score0 && qa_score1.0 <= qa_score0.0;
    if let (Some(a0), Some(a1)) = (audit0_opt, audit1_opt) {
        let false_abstain = !a1.abstention_recommended && a1.model_abstained;
        let cov_no_worse = a1.model_abstained
            || a0.model_abstained
            || a1.glossed_lexicon_coverage + 1e-9 >= a0.glossed_lexicon_coverage;
        let lp_no_worse = !false_abstain
            && (!a0.passed || a1.passed)
            && cov_no_worse
            && langpack::langpack_audit_score(a1) + 1e-9 >= langpack::langpack_audit_score(a0);
        let lp_strictly_better = langpack::langpack_audit_improved(a0, a1);
        (qa_strictly_better && lp_no_worse) || (qa_no_worse && lp_strictly_better)
    } else {
        qa_strictly_better
    }
}

fn format_scaffold_sentence(draft: &str, source_plain: &str) -> String {
    let trimmed = draft.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let src_trim = source_plain.trim();
    let should_cap = src_trim.chars().next().is_some_and(char::is_uppercase)
        || src_trim.ends_with(['.', '?', '!']);
    let mut out = String::with_capacity(trimmed.len() + 2);
    let mut chars = trimmed.chars();
    if let Some(first) = chars.next() {
        if should_cap && first.is_alphabetic() {
            for c in first.to_uppercase() {
                out.push(c);
            }
        } else {
            out.push(first);
        }
    }
    out.extend(chars);
    if let Some(end_punc) = src_trim
        .chars()
        .last()
        .filter(|c| matches!(c, '.' | '?' | '!'))
        && !out.ends_with(['.', '?', '!'])
    {
        out.push(end_punc);
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn try_verified_scaffold_fallback(
    pack: &langpack::LanguagePack,
    source_wire: &str,
    src_plain: &str,
    locator: &ut_core::Locator,
    qa_cfg: &QaConfig,
    glossary: Option<&ut_core::Glossary>,
    allow_multiline: bool,
    best_acc: bool,
    best_warns: &[Warning],
    best_audit: &langpack::LangPackAudit,
) -> Option<(String, bool, Vec<Warning>, langpack::LangPackAudit)> {
    if best_audit.passed || best_audit.abstention_recommended {
        return None;
    }
    if source_wire.contains('<') || source_wire.contains('{') {
        return None;
    }
    let pkt = langpack::retrieve_mtob_context(pack, src_plain, 2048).ok()?;
    if !pkt.unknown_tokens.is_empty() {
        return None;
    }
    let scaffold =
        langpack::build_compositional_scaffold(pack, &pkt.token_analyses, &qa_cfg.target_locale);
    if !scaffold.tokens.iter().any(|t| t.role == "VERB") {
        return None;
    }
    let raw_draft = scaffold.structural_draft.trim();
    if raw_draft.is_empty() || raw_draft.contains("[UNKNOWN:") {
        return None;
    }
    let formatted = format_scaffold_sentence(raw_draft, src_plain);
    if formatted.is_empty() {
        return None;
    }
    let (sc_acc, mut sc_warns) = evaluate_wire_segment(
        source_wire,
        &formatted,
        locator.clone(),
        qa_cfg,
        glossary,
        allow_multiline,
    );
    let sc_audit = langpack::verify_against_langpack(pack, src_plain, &formatted).ok()?;
    filter_langpack_polarity_warnings(
        pack,
        src_plain,
        &qa_cfg.source_locale,
        &sc_audit,
        &mut sc_warns,
    );
    if sc_audit.passed
        && is_better_repair_candidate(
            best_acc,
            best_warns,
            Some(best_audit),
            sc_acc,
            &sc_warns,
            Some(&sc_audit),
        )
    {
        Some((formatted, sc_acc, sc_warns, sc_audit))
    } else {
        None
    }
}

fn is_ooxml_retry_warning_code(code: WarningCode) -> bool {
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

fn strip_polarity_shift_directives(feedback: &str) -> String {
    feedback
        .split("; ")
        .map(str::trim)
        .filter(|part| !part.is_empty() && !part.starts_with("[PolarityShift]"))
        .collect::<Vec<_>>()
        .join("; ")
}

fn plain_for_mtob(text: &str) -> String {
    if text.contains("<g") || text.contains("<x") {
        SegmentIr::from_wire_input(text)
            .map(|ir| ir.plain_text())
            .unwrap_or_else(|_| text.to_owned())
    } else {
        text.to_owned()
    }
}

impl<'a> WorkerSegmentBridge<'a> {
    fn with_langpack(mut self, langpack: Option<&'a langpack::LanguagePack>) -> Self {
        self.langpack = langpack;
        self
    }

    fn build_translator_notes(&self, seg_plain: &str, existing_note: Option<&str>) -> Vec<String> {
        let mut notes = Vec::new();
        if let Some(n) = existing_note.filter(|s| !s.trim().is_empty()) {
            notes.push(n.to_owned());
        }
        if let Some(pack) = self.langpack {
            let used: usize = notes.iter().map(|n| n.chars().count()).sum();
            let budget = 1050usize.saturating_sub(used);
            if budget > 0
                && let Ok(pkt) = langpack::retrieve_mtob_context(pack, seg_plain, budget)
            {
                notes.extend(pkt.translator_notes);
            }
        }
        notes
    }

    fn push_past_context(&mut self, source: String, target: String) {
        // Keep Past-K (K=3) sliding document context window (Hu et al., EMNLP 2025)
        self.past_context.push(ContextPair { source, target });
        if self.past_context.len() > 3 {
            self.past_context.remove(0);
        }
    }

    fn glossary_forbids_target(
        &self,
        source_plain: &str,
        target_plain: &str,
        source_lang: &str,
        target_lang: &str,
    ) -> bool {
        let Some(gloss) = self.glossary else {
            return false;
        };
        let hits = gloss.match_source(source_plain, source_lang, target_lang);
        for h in hits {
            if matches!(
                gloss.verify_target_concept(&h.concept_id, target_plain, target_lang),
                TermMatchOutcome::ForbiddenTermHit(_)
            ) {
                return true;
            }
        }
        false
    }

    fn lookup_tm_auto_reuse(
        &self,
        canon: &Segment,
        source_lang: &str,
        target_lang: &str,
    ) -> Option<(String, bool)> {
        let role_str = format!("{:?}", canon.container_role);
        let word_count = canon.source_plain.split_whitespace().count();
        let cjk_or_thai_chars = canon
            .source_plain
            .chars()
            .filter(|&c| {
                matches!(
                    c as u32,
                    0x3040..=0x30FF | 0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0xAC00..=0xD7AF | 0x0E00..=0x0E7F
                )
            })
            .count();

        // Pass 1: Strict Double-Context ICE from HumanApproved project TM only (role + style + neighbors match!)
        for entry in &self.project_tm {
            if entry.approval_provenance != "HumanApproved"
                || entry.style_profile_hash != self.style_hash
                || entry.source_norm_hash != canon.source_norm_hash.0
                || entry.container_role != role_str
            {
                continue;
            }
            let prev_match =
                entry.prev_seg_hash.as_deref() == canon.prev_seg_hash.as_ref().map(|h| h.as_str());
            let next_match =
                entry.next_seg_hash.as_deref() == canon.next_seg_hash.as_ref().map(|h| h.as_str());
            if prev_match && next_match {
                let wire = entry.target_ir.to_wire_string();
                if canon.ir.parse_wire_output(&wire).is_ok()
                    && !self.glossary_forbids_target(
                        &canon.source_plain,
                        &entry.target_plain,
                        source_lang,
                        target_lang,
                    )
                {
                    return Some((wire, true));
                }
            }
        }

        // Pass 2: 100% Exact TM match (HumanApproved + same container role + >= 3 words OR >= 6 CJK/Thai chars)
        if word_count >= 3 || cjk_or_thai_chars >= 6 {
            for entry in &self.project_tm {
                if entry.approval_provenance != "HumanApproved"
                    || entry.style_profile_hash != self.style_hash
                    || entry.source_norm_hash != canon.source_norm_hash.0
                    || entry.container_role != role_str
                {
                    continue;
                }
                let wire = entry.target_ir.to_wire_string();
                if canon.ir.parse_wire_output(&wire).is_ok()
                    && !self.glossary_forbids_target(
                        &canon.source_plain,
                        &entry.target_plain,
                        source_lang,
                        target_lang,
                    )
                {
                    return Some((wire, false));
                }
            }
        }
        None
    }

    fn lookup_tm_fuzzy_examples(&self, source_plain: &str) -> (Vec<ContextPair>, bool) {
        if self.project_tm.is_empty() {
            return (Vec::new(), false);
        }
        let mut scored: Vec<(u16, &TmEntry)> = self
            .project_tm
            .iter()
            .filter(|e| e.style_profile_hash == self.style_hash)
            .filter_map(|e| {
                let s = ut_review::fuzzy_score_with_penalties(&e.source_plain, source_plain);
                if s >= 4500 { Some((s, e)) } else { None }
            })
            .collect();
        scored.sort_by_key(|a| std::cmp::Reverse(a.0));
        let top_is_repair = scored.first().is_some_and(|(s, _)| *s >= 7000);
        let examples = scored
            .into_iter()
            .take(2)
            .map(|(_, e)| ContextPair {
                source: e.source_plain.clone(),
                target: e.target_ir.to_wire_string(),
            })
            .collect();
        (examples, top_is_repair)
    }

    fn checkpoint_segment(
        &mut self,
        segment: &Segment,
        target_ir: &SegmentIr,
        provenance: SegmentProvenance,
        glossary_deps: &[(String, String)],
    ) -> UtResult<()> {
        let (Some(store), Some(rev_id)) = (self.store.as_deref_mut(), self.doc_rev_id.as_deref())
        else {
            return Ok(());
        };
        let db_seg_id = format!("{rev_id}::{}", segment.id);
        let seg_rev_id = format!("sr:{}", JobId::new());
        store.save_segment_revision(
            &seg_rev_id,
            &db_seg_id,
            target_ir,
            provenance,
            None,
            &self.style_hash,
            &[],
            glossary_deps,
        )
    }

    fn prewarm_ooxml_segments(
        &mut self,
        ordered: &[Segment],
        source_lang: &str,
        target_lang: &str,
        concurrency: usize,
    ) -> UtResult<()> {
        let width = concurrency.clamp(1, 8);
        if width <= 1 {
            return Ok(());
        }
        let mut pending: Vec<(String, TranslationRequest, PromptConfig)> = Vec::new();
        for segment in ordered {
            if let (Some(store), Some(rev_id)) = (self.store.as_deref(), self.doc_rev_id.as_deref())
            {
                let db_seg_id = format!("{rev_id}::{}", segment.id);
                if store
                    .load_active_revision(&db_seg_id)
                    .is_ok_and(|o| o.is_some())
                {
                    continue;
                }
            }
            if self.revision_plans.contains_key(&segment.id) {
                continue;
            }
            let canon = self
                .canonical_segments
                .get(&segment.id)
                .cloned()
                .unwrap_or_else(|| segment.clone());
            if self
                .lookup_tm_auto_reuse(&canon, source_lang, target_lang)
                .is_some()
            {
                continue;
            }
            let matched = self
                .glossary
                .map(|g| g.match_source(&segment.source_plain, source_lang, target_lang))
                .unwrap_or_default();
            let (fuzzy_examples, is_repair) = self.lookup_tm_fuzzy_examples(&segment.source_plain);
            let mut effective_cfg = self.prompt_cfg.clone();
            if is_repair {
                effective_cfg.mode = PromptMode::FuzzyMatchRepair;
            }
            pending.push((
                segment.id.clone(),
                TranslationRequest {
                    job_id: self.job_id.clone(),
                    segment_id: segment.id.clone(),
                    source_lang: source_lang.to_string(),
                    target_lang: target_lang.to_string(),
                    source_wire: segment.ir.to_wire_string(),
                    matched_terms: matched,
                    style: self.style.clone(),
                    past_context: Vec::new(),
                    fuzzy_examples,
                    retry_feedback: None,
                    section_heading: None,
                    next_source: None,
                    translator_notes: self.build_translator_notes(&segment.source_plain, None),
                },
                effective_cfg,
            ));
        }
        for chunk in pending.chunks(width) {
            let reqs: Vec<(TranslationRequest, PromptConfig)> = chunk
                .iter()
                .map(|(_, req, cfg)| {
                    let mut r = req.clone();
                    r.past_context = self.past_context.clone();
                    (r, cfg.clone())
                })
                .collect();
            let outputs = self.supervisor.translate_many(reqs, width, &self.cancel)?;
            self.worker_calls += outputs.len();
            for ((seg_id, req, _), (wire, _, _)) in chunk.iter().zip(outputs) {
                self.push_past_context(req.source_wire.clone(), wire.clone());
                self.prefetched_segments.insert(seg_id.clone(), wire);
            }
        }
        // Reset Past-K before `translate_stream` validates and checkpoints in strict XML order.
        self.past_context.clear();
        Ok(())
    }

    fn prewarm_wire_items(
        &mut self,
        items: &[(String, String, SegmentContext)],
        source_lang: &str,
        target_lang: &str,
        concurrency: usize,
    ) -> UtResult<()> {
        let width = concurrency.clamp(1, 8);
        if width <= 1 || items.len() <= 1 {
            return Ok(());
        }
        for chunk in items.chunks(width) {
            let reqs: Vec<(TranslationRequest, PromptConfig)> = chunk
                .iter()
                .map(|(seg_id, text, ctx)| {
                    let matched = self
                        .glossary
                        .map(|g| g.match_source(text, source_lang, target_lang))
                        .unwrap_or_default();
                    let (fuzzy_examples, is_repair) = self.lookup_tm_fuzzy_examples(text);
                    let mut cfg = self.prompt_cfg.clone();
                    if is_repair {
                        cfg.mode = PromptMode::FuzzyMatchRepair;
                    }
                    let translator_notes = self.build_translator_notes(
                        &plain_for_mtob(text),
                        ctx.translator_note.as_deref(),
                    );
                    (
                        TranslationRequest {
                            job_id: self.job_id.clone(),
                            segment_id: seg_id.clone(),
                            source_lang: source_lang.to_string(),
                            target_lang: target_lang.to_string(),
                            source_wire: text.clone(),
                            matched_terms: matched,
                            style: self.style.clone(),
                            past_context: self.past_context.clone(),
                            fuzzy_examples,
                            retry_feedback: None,
                            section_heading: ctx.section_heading.clone(),
                            next_source: ctx.next_source.clone(),
                            translator_notes,
                        },
                        cfg,
                    )
                })
                .collect();
            let outputs = self.supervisor.translate_many(reqs, width, &self.cancel)?;
            self.worker_calls += outputs.len();
            for ((seg_id, text, _), (wire, _, _)) in chunk.iter().zip(outputs) {
                self.push_past_context(text.clone(), wire.clone());
                self.prefetched_segments.insert(seg_id.clone(), wire);
            }
        }
        self.past_context.clear();
        Ok(())
    }

    fn generate_wire_str(
        &mut self,
        seg_id: &str,
        text: &str,
        source_lang: &str,
        target_lang: &str,
        ctx: Option<&SegmentContext>,
        retry_feedback: Option<&str>,
    ) -> UtResult<String> {
        if retry_feedback.is_none()
            && let Some(prefetched) = self.prefetched_segments.remove(seg_id)
        {
            return Ok(prefetched);
        }
        let matched = self
            .glossary
            .map(|g| g.match_source(text, source_lang, target_lang))
            .unwrap_or_default();
        let (fuzzy_examples, is_repair) = self.lookup_tm_fuzzy_examples(text);
        let mut cfg = self.prompt_cfg.clone();
        if is_repair {
            cfg.mode = PromptMode::FuzzyMatchRepair;
        }
        let translator_notes = self.build_translator_notes(
            &plain_for_mtob(text),
            ctx.and_then(|c| c.translator_note.as_deref()),
        );
        let req = TranslationRequest {
            job_id: self.job_id.clone(),
            segment_id: seg_id.to_string(),
            source_lang: source_lang.to_string(),
            target_lang: target_lang.to_string(),
            source_wire: text.to_string(),
            matched_terms: matched,
            style: self.style.clone(),
            past_context: self.past_context.clone(),
            fuzzy_examples,
            retry_feedback: retry_feedback.map(ToString::to_string),
            section_heading: ctx.and_then(|c| c.section_heading.clone()),
            next_source: ctx.and_then(|c| c.next_source.clone()),
            translator_notes,
        };
        self.worker_calls += 1;
        let (out, _, _) = self.supervisor.translate(req, cfg, &self.cancel)?;
        Ok(out)
    }

    fn translate_wire_with_repair(
        &mut self,
        ctx: &SegmentContext,
        source_wire: &str,
        locator: &ut_core::Locator,
        cfg: &QaConfig,
        allow_multiline: bool,
    ) -> UtResult<(String, bool, Vec<Warning>)> {
        let mut draft0 = self.generate_wire_str(
            &ctx.locator_hint,
            source_wire,
            &cfg.source_locale,
            &cfg.target_locale,
            Some(ctx),
            None,
        )?;
        let src_plain = plain_for_mtob(source_wire);
        langpack::normalize_abstention(self.langpack, &src_plain, &mut draft0);
        let (acc0, mut warns0) = evaluate_wire_segment(
            source_wire,
            &draft0,
            locator.clone(),
            cfg,
            self.glossary,
            allow_multiline,
        );
        let audit0 = if let Some(pack) = self.langpack {
            let audit =
                langpack::verify_against_langpack(pack, &src_plain, &plain_for_mtob(&draft0))?;
            filter_langpack_polarity_warnings(
                pack,
                &src_plain,
                &cfg.source_locale,
                &audit,
                &mut warns0,
            );
            Some(audit)
        } else {
            None
        };

        let (mut best_draft, mut best_acc, mut best_warns, mut best_audit) =
            (draft0, acc0, warns0, audit0);

        if let Some(fb) = build_combined_repair_feedback(
            self.langpack,
            &cfg.target_locale,
            &best_warns,
            best_acc,
            best_audit.as_ref(),
        ) {
            let mut draft1 = self.generate_wire_str(
                &ctx.locator_hint,
                source_wire,
                &cfg.source_locale,
                &cfg.target_locale,
                Some(ctx),
                Some(&fb),
            )?;
            langpack::normalize_abstention(self.langpack, &src_plain, &mut draft1);
            let (acc1, mut warns1) = evaluate_wire_segment(
                source_wire,
                &draft1,
                locator.clone(),
                cfg,
                self.glossary,
                allow_multiline,
            );
            let audit1 = if let Some(pack) = self.langpack {
                let audit =
                    langpack::verify_against_langpack(pack, &src_plain, &plain_for_mtob(&draft1))?;
                filter_langpack_polarity_warnings(
                    pack,
                    &src_plain,
                    &cfg.source_locale,
                    &audit,
                    &mut warns1,
                );
                Some(audit)
            } else {
                None
            };
            if is_better_repair_candidate(
                best_acc,
                &best_warns,
                best_audit.as_ref(),
                acc1,
                &warns1,
                audit1.as_ref(),
            ) {
                best_draft = draft1;
                best_acc = acc1;
                best_warns = warns1;
                best_audit = audit1;
            }
        }

        if let (Some(pack), Some(audit)) = (self.langpack, best_audit.as_ref())
            && let Some((sc_draft, sc_acc, sc_warns, _)) = try_verified_scaffold_fallback(
                pack,
                source_wire,
                &src_plain,
                locator,
                cfg,
                self.glossary,
                allow_multiline,
                best_acc,
                &best_warns,
                audit,
            )
        {
            return Ok((sc_draft, sc_acc, sc_warns));
        }

        Ok((best_draft, best_acc, best_warns))
    }

    #[allow(clippy::too_many_arguments)]
    fn translate_checked_wire(
        &mut self,
        ctx: &SegmentContext,
        source_wire: &str,
        locator: ut_core::Locator,
        cfg: &QaConfig,
        allow_multiline: bool,
        coverage: &mut Coverage,
        warnings: &mut Vec<Warning>,
    ) -> UtResult<CheckedTranslation> {
        let (draft, accepted, redacted) =
            self.translate_wire_with_repair(ctx, source_wire, &locator, cfg, allow_multiline)?;
        let has_warnings = !redacted.is_empty();
        coverage.total_segments += 1;
        if accepted {
            coverage.translated += 1;
            // Only push accepted outputs to Past-K so rejected drafts never poison later segments!
            self.push_past_context(source_wire.to_string(), draft.clone());
        } else {
            coverage.unchanged += 1;
        }
        if has_warnings {
            coverage.suspicious += 1;
        }
        warnings.extend(redacted);
        Ok(CheckedTranslation {
            wire: if accepted {
                draft
            } else {
                source_wire.to_string()
            },
            accepted,
            has_warnings,
        })
    }
}

impl SegmentTranslator for WorkerSegmentBridge<'_> {
    fn translate_segment(
        &mut self,
        segment: &Segment,
        source_lang: &str,
        target_lang: &str,
        retry_feedback: Option<&str>,
    ) -> UtResult<String> {
        let canon = self
            .canonical_segments
            .get(&segment.id)
            .cloned()
            .unwrap_or_else(|| segment.clone());

        // 1. SQLite segment-level checkpoint recovery (on resumed jobs)
        if retry_feedback.is_none() {
            if let (Some(store), Some(rev_id)) = (self.store.as_deref(), self.doc_rev_id.as_deref())
            {
                let db_seg_id = format!("{rev_id}::{}", segment.id);
                if let Ok(Some(existing)) = store.load_active_revision(&db_seg_id) {
                    let wire = existing.target_ir.to_wire_string();
                    self.reused_checkpoint += 1;
                    self.pending_checkpoints.remove(&segment.id);
                    return Ok(wire);
                }
            }
        }

        let matched = self
            .glossary
            .map(|g| g.match_source(&segment.source_plain, source_lang, target_lang))
            .unwrap_or_default();
        let glossary_deps: Vec<(String, String)> = match self.glossary {
            Some(g) => matched
                .iter()
                .filter_map(|m| {
                    g.concepts
                        .iter()
                        .find(|c| c.concept_id == m.concept_id)
                        .map(|c| (c.concept_id.clone(), c.revision_hash().0))
                })
                .collect(),
            None => Vec::new(),
        };

        // 2. Live 4-Tier Revision Alignment (`--revise-from <doc_rev_id>`)
        let mut aligned_fuzzy_override: Option<Vec<ContextPair>> = None;
        if retry_feedback.is_none() {
            if let Some((plan, old_src_opt)) = self.revision_plans.get(&segment.id).cloned() {
                if !plan.reopened {
                    if let Some(carried) = &plan.carried_target {
                        let wire = carried.to_wire_string();
                        if segment.ir.parse_wire_output(&wire).is_ok() {
                            self.reused_ice += 1;
                            self.pending_checkpoints.insert(
                                segment.id.clone(),
                                (SegmentProvenance::LockedIce, glossary_deps),
                            );
                            return Ok(wire);
                        }
                    }
                } else if let (Some(carried), Some(old_src)) = (&plan.carried_target, old_src_opt) {
                    if matches!(
                        plan.tier,
                        ut_review::AlignmentTier::AnchoredEdit
                            | ut_review::AlignmentTier::FuzzyRepairCandidate
                    ) {
                        aligned_fuzzy_override = Some(vec![ContextPair {
                            source: old_src,
                            target: carried.to_wire_string(),
                        }]);
                    }
                }
            }
        }

        // 3. Live Project TM / Double-Context ICE auto-reuse (zero worker cost!)
        if retry_feedback.is_none() && aligned_fuzzy_override.is_none() {
            if let Some((reused_wire, is_ice)) =
                self.lookup_tm_auto_reuse(&canon, source_lang, target_lang)
            {
                if is_ice {
                    self.reused_ice += 1;
                } else {
                    self.reused_tm += 1;
                }
                self.pending_checkpoints.insert(
                    segment.id.clone(),
                    (SegmentProvenance::LockedIce, glossary_deps),
                );
                return Ok(reused_wire);
            }
        }

        // 4. Fuzzy Match Repair (70-99%) or Few-Shot RAT (45-69%) from revision alignment or Project TM
        let (fuzzy_examples, is_repair) = match aligned_fuzzy_override {
            Some(ex) => (ex, true),
            None => self.lookup_tm_fuzzy_examples(&segment.source_plain),
        };
        let mut effective_cfg = self.prompt_cfg.clone();
        let provenance = if is_repair {
            effective_cfg.mode = PromptMode::FuzzyMatchRepair;
            SegmentProvenance::FuzzyRepaired
        } else {
            SegmentProvenance::FreshMt
        };

        let mut effective_retry = retry_feedback.map(ToString::to_string);
        if let Some(fb) = effective_retry.as_deref()
            && let Some(pack) = self.langpack
            && langpack::source_has_neg_gloss(pack, &segment.source_plain)
        {
            let non_polarity = strip_polarity_shift_directives(fb);
            if non_polarity.is_empty()
                && let Some(valid_prev) = self.last_langpack_valid.remove(&segment.id)
            {
                return Ok(valid_prev);
            }
            if non_polarity != fb.trim() {
                effective_retry = if non_polarity.is_empty() {
                    None
                } else {
                    Some(non_polarity)
                };
            }
        }
        if retry_feedback.is_some()
            && let Some(lp_fb) = self.pending_langpack_feedback.remove(&segment.id)
        {
            effective_retry = Some(match effective_retry {
                Some(base) if !base.is_empty() => format!("{base}; {lp_fb}"),
                _ => lp_fb,
            });
        }

        let source_wire = segment.ir.to_wire_string();
        let req = TranslationRequest {
            job_id: self.job_id.clone(),
            segment_id: segment.id.clone(),
            source_lang: source_lang.to_string(),
            target_lang: target_lang.to_string(),
            source_wire: source_wire.clone(),
            matched_terms: matched,
            style: self.style.clone(),
            past_context: self.past_context.clone(),
            fuzzy_examples,
            retry_feedback: effective_retry,
            section_heading: None,
            next_source: None,
            translator_notes: self.build_translator_notes(&segment.source_plain, None),
        };
        let repair_template =
            (retry_feedback.is_none() && self.langpack.is_some()).then(|| req.clone());
        let (mut out, _, _) = if retry_feedback.is_none()
            && let Some(prefetched) = self.prefetched_segments.remove(&segment.id)
        {
            (prefetched, String::new(), 0)
        } else {
            self.worker_calls += 1;
            self.supervisor
                .translate(req, effective_cfg.clone(), &self.cancel)?
        };

        langpack::normalize_abstention(self.langpack, &segment.source_plain, &mut out);
        if let (Some(pack), Some(mut repair_req)) = (self.langpack, repair_template) {
            let qa_cfg = QaConfig::new(source_lang, target_lang);
            let (acc0, mut warns0) = evaluate_wire_segment(
                &source_wire,
                &out,
                segment.locator.clone(),
                &qa_cfg,
                self.glossary,
                false,
            );
            let audit0 = langpack::verify_against_langpack(
                pack,
                &segment.source_plain,
                &plain_for_mtob(&out),
            )?;
            filter_langpack_polarity_warnings(
                pack,
                &segment.source_plain,
                source_lang,
                &audit0,
                &mut warns0,
            );
            let ooxml_will_retry = !acc0
                || warns0.iter().any(|w| {
                    w.severity == Severity::Blocking || is_ooxml_retry_warning_code(w.code)
                });
            let needs_lp_repair =
                !audit0.passed || (audit0.abstention_recommended && !audit0.model_abstained);

            if ooxml_will_retry {
                if needs_lp_repair {
                    let lp_dirs = langpack::build_langpack_repair_counter_evidence(
                        pack,
                        &audit0,
                        target_lang,
                    );
                    if !lp_dirs.is_empty() {
                        self.pending_langpack_feedback
                            .insert(segment.id.clone(), lp_dirs.join("; "));
                    }
                }
            } else if needs_lp_repair {
                let (mut best_acc, mut best_warns, mut best_audit) = (acc0, warns0, audit0);
                let lp_dirs = langpack::build_langpack_repair_counter_evidence(
                    pack,
                    &best_audit,
                    target_lang,
                );
                if !lp_dirs.is_empty() {
                    repair_req.retry_feedback = Some(lp_dirs.join("; "));
                    self.worker_calls += 1;
                    let (mut out1, _, _) =
                        self.supervisor
                            .translate(repair_req, effective_cfg, &self.cancel)?;
                    langpack::normalize_abstention(self.langpack, &segment.source_plain, &mut out1);
                    let (acc1, mut warns1) = evaluate_wire_segment(
                        &source_wire,
                        &out1,
                        segment.locator.clone(),
                        &qa_cfg,
                        self.glossary,
                        false,
                    );
                    let audit1 = langpack::verify_against_langpack(
                        pack,
                        &segment.source_plain,
                        &plain_for_mtob(&out1),
                    )?;
                    filter_langpack_polarity_warnings(
                        pack,
                        &segment.source_plain,
                        source_lang,
                        &audit1,
                        &mut warns1,
                    );
                    if is_better_repair_candidate(
                        best_acc,
                        &best_warns,
                        Some(&best_audit),
                        acc1,
                        &warns1,
                        Some(&audit1),
                    ) {
                        out = out1;
                        best_acc = acc1;
                        best_warns = warns1;
                        best_audit = audit1;
                    }
                }
                if let Some((sc_out, _, _, sc_audit)) = try_verified_scaffold_fallback(
                    pack,
                    &source_wire,
                    &segment.source_plain,
                    &segment.locator,
                    &qa_cfg,
                    self.glossary,
                    false,
                    best_acc,
                    &best_warns,
                    &best_audit,
                ) {
                    out = sc_out;
                    best_audit = sc_audit;
                }
                if best_audit.passed
                    && best_audit.paradigm_consistent
                    && langpack::source_has_neg_gloss(pack, &segment.source_plain)
                {
                    self.last_langpack_valid
                        .insert(segment.id.clone(), out.clone());
                }
            } else if audit0.paradigm_consistent
                && langpack::source_has_neg_gloss(pack, &segment.source_plain)
            {
                self.last_langpack_valid
                    .insert(segment.id.clone(), out.clone());
            }
        }

        // Defer checkpoint + context window push until `on_segment_accepted` confirms tag + QA checks pass!
        self.pending_checkpoints
            .insert(segment.id.clone(), (provenance, glossary_deps));
        Ok(out)
    }

    fn on_segment_accepted(&mut self, segment: &Segment, target_ir: &SegmentIr) -> UtResult<()> {
        if let Some((provenance, glossary_deps)) = self.pending_checkpoints.remove(&segment.id) {
            self.checkpoint_segment(segment, target_ir, provenance, &glossary_deps)?;
        }
        self.push_past_context(segment.source_plain.clone(), target_ir.plain_text());
        Ok(())
    }
}

/// Zero-LLM segment translator backed strictly by stored SQLite revisions (for clean reviewed re-export).
struct StoredRevisionTranslator {
    targets: HashMap<String, String>,
}

impl SegmentTranslator for StoredRevisionTranslator {
    fn translate_segment(
        &mut self,
        segment: &Segment,
        _source_lang: &str,
        _target_lang: &str,
        _retry_feedback: Option<&str>,
    ) -> UtResult<String> {
        Ok(self
            .targets
            .get(&segment.id)
            .cloned()
            .unwrap_or_else(|| segment.ir.to_wire_string()))
    }
}

fn find_executable_in_path(name: &str, path_env: Option<&std::ffi::OsStr>) -> bool {
    let Some(paths) = path_env else {
        return false;
    };
    for dir in std::env::split_paths(paths) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return true;
        }
        #[cfg(windows)]
        if !name.to_ascii_lowercase().ends_with(".exe") {
            let exe = dir.join(format!("{name}.exe"));
            if exe.is_file() {
                return true;
            }
        }
    }
    false
}

fn llama_server_available_from(
    force_cli: Option<&str>,
    server_env: Option<&str>,
    path_env: Option<&std::ffi::OsStr>,
) -> bool {
    if let Some(flag) = force_cli {
        let norm = flag.trim().to_ascii_lowercase();
        if matches!(norm.as_str(), "1" | "true" | "yes") {
            return false;
        }
    }
    if let Some(server) = server_env.map(str::trim).filter(|s| !s.is_empty()) {
        if server.contains('/') || server.contains('\\') {
            return Path::new(server).is_file();
        }
        return find_executable_in_path(server, path_env);
    }
    find_executable_in_path("llama-server", path_env)
}

/// Detect whether `llama-server` is configured or on `PATH` for warm pack execution.
pub fn llama_server_available() -> bool {
    llama_server_available_from(
        std::env::var("UT_PACK_FORCE_CLI").ok().as_deref(),
        std::env::var("UT_LLAMA_SERVER").ok().as_deref(),
        std::env::var_os("PATH").as_deref(),
    )
}

fn verify_expected_model_digest(expected_sha: Option<&str>, backend_spec: &str) -> UtResult<()> {
    let (Some(expected), Some(raw_weights)) = (
        expected_sha,
        backend_spec.strip_prefix("llama-server-gguf:"),
    ) else {
        return Ok(());
    };
    let actual = sha256_file(Path::new(raw_weights))?;
    if !actual.as_str().eq_ignore_ascii_case(expected) {
        return Err(UtError::SecurityRefusal {
            code: "MODEL_DIGEST_MISMATCH".into(),
            message: format!(
                "GGUF weights SHA-256 changed during job for '{}': expected {expected}, got {}",
                raw_weights,
                actual.as_str()
            ),
        });
    }
    Ok(())
}

/// Resolve pack:<id> via SHA-256 verified CAS registry or pass explicit backend spec directly.
/// Uses managed `llama-server-gguf:` when `llama-server` is installed so GGUF packs avoid per-segment loads.
fn resolve_worker_config(
    worker_exe: &Path,
    backend_spec: &str,
    from: &str,
    to: &str,
) -> UtResult<WorkerConfig> {
    resolve_worker_config_with_parallel(worker_exe, backend_spec, from, to, 1)
}

fn resolve_worker_config_with_parallel(
    worker_exe: &Path,
    backend_spec: &str,
    from: &str,
    to: &str,
    concurrency: usize,
) -> UtResult<WorkerConfig> {
    let extra_args = if concurrency > 1 {
        vec!["--parallel".into(), concurrency.clamp(1, 8).to_string()]
    } else {
        vec![]
    };
    if backend_spec == "hy-mt3:7b" {
        ut_core::languages::hy_target(to).map_err(|_| UtError::UnsupportedInput {
            code: "UNSUPPORTED_MODEL_PAIR".into(),
            message: format!("Hy-MT3 has no prompt for {to}. Choose another model or language."),
        })?;
    }
    if matches!(backend_spec, "index:q4" | "index:q6") {
        ut_core::index::validate_pair(from, to).map_err(|_| UtError::UnsupportedInput {
            code: "UNSUPPORTED_MODEL_PAIR".into(),
            message: format!(
                "Index has no prompt for {from} to {to}. Choose another model or language."
            ),
        })?;
    }
    if let Some(pack_id) = backend_spec.strip_prefix("pack:") {
        let reg = ModelRegistry::open(ModelRegistry::default_root())?;
        let manifest = reg.manifest(pack_id)?;
        if !manifest.supports_translation(from, to) {
            return Err(UtError::UnsupportedInput {
                code: "UNSUPPORTED_MODEL_PAIR".into(),
                message: format!(
                    "Pack {pack_id} does not declare text translation for {from} to {to}. Select another installed pack."
                ),
            });
        }
        let (weights_path, sha) = reg.verified_weights(&manifest)?;
        let scheme = if llama_server_available() {
            "llama-server-gguf"
        } else {
            "llama-cli"
        };
        return Ok(WorkerConfig {
            worker_exe: worker_exe.to_path_buf(),
            backend_spec: format!("{scheme}:{}", weights_path.display()),
            extra_args,
            expected_model_sha256: Some(sha.0),
        });
    }
    Ok(WorkerConfig {
        worker_exe: worker_exe.to_path_buf(),
        backend_spec: backend_spec.to_string(),
        extra_args,
        expected_model_sha256: None,
    })
}

/// Quick text translation through the exact same isolated worker + deterministic QA pipeline.
#[allow(clippy::too_many_arguments)]
pub fn translate_text(
    text: &str,
    source_lang: &str,
    target_lang: &str,
    backend_spec: &str,
    worker_exe: &Path,
    glossary: Option<&Glossary>,
    style: &StyleProfile,
    cancel: &CancelToken,
) -> UtResult<(String, Vec<Warning>, ModelExecutionInfo)> {
    let result = QuickSession::default().translate(
        "",
        text,
        source_lang,
        target_lang,
        backend_spec,
        worker_exe,
        glossary,
        style,
        cancel,
    )?;
    Ok((result.translation, result.warnings, result.model))
}

/// Unified end-to-end file translation engine shared by CLI, Desktop, and FFI.
pub fn translate_file(
    opts: &TranslateJobOptions,
    cancel: &CancelToken,
) -> UtResult<TranslationReceipt> {
    translate_file_internal(opts, None, None, None, cancel)
}

/// Unified end-to-end file translation engine with an optional portable MTOB `LanguagePack`.
pub fn translate_file_with_langpack(
    opts: &TranslateJobOptions,
    langpack_path: Option<&Path>,
    cancel: &CancelToken,
) -> UtResult<TranslationReceipt> {
    let loaded = langpack_path
        .map(langpack::load_language_pack_file)
        .transpose()?;
    translate_file_internal(opts, None, loaded, None, cancel)
}

/// Resume an interrupted/failed job from its SQLite segment checkpoints without re-translating finished segments!
pub fn resume_job(
    job_id_str: &str,
    db_path: &Path,
    worker_exe: &Path,
    backend_override: Option<&str>,
    glossary: Option<Glossary>,
    collision: CollisionPolicy,
    cancel: &CancelToken,
) -> UtResult<TranslationReceipt> {
    let store = UtStore::open(db_path)?;
    let job = store
        .get_job(job_id_str)?
        .ok_or_else(|| UtError::Usage(format!("Job '{job_id_str}' not found")))?;
    if job.staged_path.is_some() {
        return Err(UtError::Usage(
            "Validated output is ready. Use jobs retry-save instead.".into(),
        ));
    }
    if matches!(
        job.state.as_str(),
        "completed" | "completed_with_warnings" | "partial"
    ) {
        return Err(UtError::Usage(
            "This job already produced an output. Open review or start a new job.".into(),
        ));
    }
    check_source(Path::new(&job.source_path), &job.source_sha256)?;
    let settings = saved_settings(&store, &job)?;
    let saved_langpack = store
        .latest_job_event(job.job_id.as_str(), "langpack_v1")?
        .map(|raw| langpack::LanguagePack::from_json_str(&raw))
        .transpose()?;
    let opts = TranslateJobOptions {
        input_path: PathBuf::from(&job.source_path),
        output_path: job.output_path.map(PathBuf::from),
        source_lang: job.source_lang,
        target_lang: job.target_lang,
        backend_spec: backend_override
            .map(ToString::to_string)
            .unwrap_or(job.model_id),
        asr_spec: settings.asr_spec,
        worker_exe: worker_exe.to_path_buf(),
        project_id: job.project_id,
        db_path: Some(db_path.to_path_buf()),
        glossary: glossary.or(settings.glossary),
        style: settings.style,
        collision,
        allow_ffmpeg: settings.allow_ffmpeg,
        bilingual_subtitles: settings.bilingual_subtitles,
        subtitle_mode: settings.subtitle_mode,
        write_receipt_file: settings.write_receipt_file,
        ooxml_policy: settings.ooxml_policy,
        revise_from_doc_rev_id: settings.revise_from_doc_rev_id,
        concurrency: settings.concurrency.clamp(1, 8),
        format_mode: settings.format_mode,
        catalog_context: settings.catalog_context,
    };
    drop(store);
    translate_file_internal(&opts, Some(job.job_id), saved_langpack, None, cancel)
}

#[derive(Default)]
struct SharedBatchWorker {
    slot: Option<(WorkerConfig, WorkerSupervisor)>,
    spawns: usize,
}

impl SharedBatchWorker {
    fn shutdown(&mut self) {
        if let Some((_, sup)) = self.slot.take() {
            sup.shutdown();
        }
    }
}

impl Drop for SharedBatchWorker {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Batch-translate a directory of supported files locally, isolating worker state per file
/// and writing a deterministic `batch-summary.json` manifest without aborting on one unsupported file.
pub fn translate_batch_directory(
    opts: &BatchJobOptions,
    cancel: &CancelToken,
) -> UtResult<BatchReport> {
    run_batch(opts, cancel, false, usize::MAX)
}

/// Resume validates completed work independently of the final manifest.
pub fn run_batch(
    opts: &BatchJobOptions,
    cancel: &CancelToken,
    resume: bool,
    limit: usize,
) -> UtResult<BatchReport> {
    if limit == 0 {
        return Err(UtError::Usage("Use a positive file limit.".into()));
    }
    ut_core::validate_lang_code(&opts.source_lang, true)?;
    ut_core::validate_lang_code(&opts.target_lang, false)?;
    let started = Instant::now();
    if !opts.input_dir.is_dir() {
        return Err(UtError::UnsupportedInput {
            code: "NOT_A_DIRECTORY".into(),
            message: format!(
                "Batch input is not a directory: {}",
                opts.input_dir.display()
            ),
        });
    }
    fs::create_dir_all(&opts.output_dir)?;
    discovery::study::plain(&opts.input_dir)?;
    discovery::study::plain(&opts.output_dir)?;
    let root = fs::canonicalize(&opts.output_dir)?;
    if root == fs::canonicalize(&opts.input_dir)? {
        return Err(UtError::Usage("Use a separate output directory.".into()));
    }
    let state = if resume {
        Some(batch::Run::open(&opts.output_dir)?)
    } else {
        None
    };
    let out_dir_canon = Some(root.clone());
    let (mut reused, mut pending, mut published) = (0, 0, 0);

    let allowed_exts: HashSet<String> = if opts.extensions.is_empty() {
        [
            "docx",
            "pptx",
            "xlsx",
            "md",
            "markdown",
            "html",
            "htm",
            "txt",
            "ftl",
            "mf2",
            "arb",
            "srt",
            "vtt",
            "po",
            "xcstrings",
            "xml",
            "wav",
            "flac",
            "mp3",
            "m4a",
        ]
        .into_iter()
        .map(ToString::to_string)
        .collect()
    } else {
        opts.extensions
            .iter()
            .map(|e| e.trim_start_matches('.').to_ascii_lowercase())
            .collect()
    };

    let mut discovered = Vec::new();
    collect_batch_files(
        &opts.input_dir,
        opts.recursive,
        &allowed_exts,
        out_dir_canon.as_deref(),
        &mut discovered,
    )?;
    discovered.sort();

    let mut files = Vec::with_capacity(discovered.len());
    let mut succeeded = 0usize;
    let mut failed = 0usize;
    let mut shared_worker = SharedBatchWorker::default();

    for src in discovered {
        if cancel.is_cancelled() {
            shared_worker.shutdown();
            return Err(UtError::Cancelled);
        }
        let rel = src.strip_prefix(&opts.input_dir).unwrap_or(&src);
        let rel_out = derive_output_path(rel, &opts.target_lang);
        let dest = opts.output_dir.join(rel_out);
        let job_opts = TranslateJobOptions {
            input_path: src.clone(),
            output_path: Some(dest),
            source_lang: opts.source_lang.clone(),
            target_lang: opts.target_lang.clone(),
            backend_spec: opts.backend_spec.clone(),
            asr_spec: opts.asr_spec.clone(),
            worker_exe: opts.worker_exe.clone(),
            project_id: opts.project_id.clone(),
            db_path: opts.db_path.clone(),
            glossary: opts.glossary.clone(),
            style: opts.style.clone(),
            collision: opts.collision,
            allow_ffmpeg: opts.allow_ffmpeg,
            bilingual_subtitles: false,
            subtitle_mode: SubtitleMode::PreserveCues,
            write_receipt_file: opts.write_receipt_files,
            ooxml_policy: OoxmlPolicy::default(),
            revise_from_doc_rev_id: None,
            concurrency: opts.concurrency.clamp(1, 8),
            format_mode: None,
            catalog_context: None,
        };
        let mut process = || -> UtResult<Option<TranslationReceipt>> {
            let dest = job_opts
                .output_path
                .as_ref()
                .ok_or_else(|| UtError::Internal("Missing destination".into()))?;
            if let Some(parent) = dest.parent() {
                let mut current = opts.output_dir.clone();
                for part in parent
                    .strip_prefix(&opts.output_dir)
                    .map_err(|_| UtError::Usage("Invalid output path.".into()))?
                    .components()
                {
                    current.push(part);
                    if !current.try_exists()? {
                        fs::create_dir(&current)?;
                    }
                    if !discovery::study::plain(&current)?.is_dir()
                        || !fs::canonicalize(&current)?.starts_with(&root)
                    {
                        return Err(UtError::Usage(
                            "Expected an output folder without links.".into(),
                        ));
                    }
                }
            }
            if let Some(rec) = state.as_ref().and_then(|run| run.cached(&job_opts)) {
                reused += 1;
                return Ok(Some(rec));
            }
            if published >= limit {
                return Ok(None);
            }
            let rec =
                translate_file_internal(&job_opts, None, None, Some(&mut shared_worker), cancel)?;
            if let Some(run) = &state {
                run.record(&job_opts, &rec)?;
            }
            published += 1;
            Ok(Some(rec))
        };
        match process() {
            Ok(None) => {
                pending += 1;
                files.push(BatchFileOutcome {
                    source_path: src.display().to_string(),
                    status: "pending".into(),
                    output_path: None,
                    job_id: None,
                    warnings_count: 0,
                    error: None,
                });
            }
            Ok(Some(rec)) => {
                succeeded += 1;
                files.push(BatchFileOutcome {
                    source_path: src.display().to_string(),
                    status: rec.status,
                    output_path: rec.output_path,
                    job_id: Some(rec.job_id.0),
                    warnings_count: rec.warnings.len(),
                    error: None,
                });
            }
            Err(UtError::Cancelled) => {
                shared_worker.shutdown();
                return Err(UtError::Cancelled);
            }
            Err(e) => {
                failed += 1;
                files.push(BatchFileOutcome {
                    source_path: src.display().to_string(),
                    status: "failed".into(),
                    output_path: None,
                    job_id: None,
                    warnings_count: 0,
                    error: Some(e.to_string()),
                });
            }
        }
    }

    let worker_spawns = shared_worker.spawns;
    shared_worker.shutdown();

    let report = BatchReport {
        schema_version: SCHEMA_VERSION,
        input_dir: opts.input_dir.display().to_string(),
        output_dir: opts.output_dir.display().to_string(),
        total_files: files.len(),
        reused,
        pending,
        worker_spawns,
        succeeded,
        failed,
        elapsed_ms: started.elapsed().as_millis() as u64,
        files,
    };
    if let Some(run) = &state {
        run.finish(&report)?;
        return Ok(report);
    }
    let manifest_path = opts.output_dir.join("batch-summary.json");
    let summary = StagedOutput::write_bytes(
        &manifest_path,
        &JobId::new(),
        &serde_json::to_vec_pretty(&report)?,
    )?;
    commit_staged_file(
        &summary.staged_path,
        &manifest_path,
        CollisionPolicy::NextAvailable,
    )?;
    Ok(report)
}

fn collect_batch_files(
    dir: &Path,
    recursive: bool,
    allowed_exts: &HashSet<String>,
    skip_output_dir: Option<&Path>,
    out: &mut Vec<PathBuf>,
) -> UtResult<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let meta = match discovery::study::plain(&path) {
            Ok(m) => m,
            Err(UtError::Usage(_)) => continue,
            Err(e) => return Err(e),
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            if let Some(skip) = skip_output_dir {
                if fs::canonicalize(&path).ok().as_deref() == Some(skip) {
                    continue;
                }
            }
            if recursive {
                collect_batch_files(&path, true, allowed_exts, skip_output_dir, out)?;
            }
        } else if meta.is_file() {
            let ext = ext_lower(&path);
            if allowed_exts.contains(&ext) {
                out.push(path);
            }
        }
    }
    Ok(())
}

fn translate_file_internal(
    opts: &TranslateJobOptions,
    resume_job_id: Option<JobId>,
    langpack: Option<langpack::LanguagePack>,
    mut shared_worker: Option<&mut SharedBatchWorker>,
    cancel: &CancelToken,
) -> UtResult<TranslationReceipt> {
    ut_core::validate_lang_code(&opts.source_lang, true)?;
    ut_core::validate_lang_code(&opts.target_lang, false)?;
    let normalized_mode = normalize_file_format_mode(opts.format_mode.as_deref())?;
    let json_catalog_mode = is_json_catalog_mode(normalized_mode.as_deref());
    if opts.catalog_context.is_some() && !json_catalog_mode {
        return Err(UtError::Usage(
            "--context is only supported with --format json-catalog.".into(),
        ));
    }
    if let Some(ref pack) = langpack {
        pack.validate()?;
        let _ = pack.compile_fst()?;
    }
    let started = Instant::now();
    if !opts.input_path.exists() {
        return Err(UtError::UnsupportedInput {
            code: "FILE_NOT_FOUND".into(),
            message: format!("Input file does not exist: {}", opts.input_path.display()),
        });
    }

    // Resolve `--from auto` locally via Unicode script + Latin trigram detection before starting worker
    let mut effective_opts = opts.clone();
    effective_opts.format_mode = normalized_mode;
    effective_opts.input_path = std::path::absolute(&opts.input_path)?;
    effective_opts.output_path = opts
        .output_path
        .as_ref()
        .map(std::path::absolute)
        .transpose()?;
    // Pre-parse strict keyed JSON catalog before spawning any worker so duplicate keys or invalid
    // JSON fail immediately without writing output or starting a model process.
    let json_catalog_input = if json_catalog_mode {
        let src = read_bounded_utf8(
            &effective_opts.input_path,
            MAX_TEXT_INPUT_BYTES,
            "Input file",
        )?;
        let doc = parse_json_catalog_strict(&src)?;
        Some((src, doc))
    } else {
        None
    };
    let imported = if !json_catalog_mode
        && opts
            .input_path
            .to_string_lossy()
            .ends_with(".ut-transcript.json")
    {
        let (tr, digest) = captions::load(&effective_opts.input_path)?;
        captions::check_demo(&tr, &opts.backend_spec)?;
        Some((tr, digest))
    } else {
        None
    };
    let recording = if !json_catalog_mode && is_recording(&opts.input_path) {
        if opts.asr_spec == "fake"
            && opts.backend_spec != "fake"
            && !opts.backend_spec.starts_with("fake:")
        {
            return Err(UtError::Usage("Choose Parakeet or Whisper for this recording. Demo captions require a demo translator.".into()));
        }
        Some(speech::recognize(
            &effective_opts.input_path,
            &opts.source_lang,
            &opts.asr_spec,
            opts.allow_ffmpeg,
            cancel,
        )?)
    } else {
        None
    };
    if effective_opts.source_lang.eq_ignore_ascii_case("auto") {
        let report = if let Some((_, ref doc)) = json_catalog_input {
            ut_core::identify_text(
                &doc.translatable_sample_text(effective_opts.catalog_context.as_ref(), 4096),
            )
        } else if let Some(tr) = recording
            .as_ref()
            .or_else(|| imported.as_ref().map(|(t, _)| t))
        {
            ut_core::identify_text(
                &tr.units
                    .iter()
                    .filter(|u| u.kind == ut_audio::asr::TranscriptUnitKind::Speech)
                    .map(|u| u.text.as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
        } else {
            identify_file(&effective_opts.input_path)?
        };
        effective_opts.source_lang = match report.source() {
            Ok(lang) => lang.to_owned(),
            Err(err) => {
                if let Some(ref pack) = langpack {
                    pack.iso_tag.clone()
                } else {
                    return Err(err);
                }
            }
        };
        if let Some(g) = effective_opts.glossary.as_mut() {
            g.bind_auto_source_locale(&effective_opts.source_lang);
        }
    }
    let opts = &effective_opts;

    let is_resume = resume_job_id.is_some();
    let job_id = resume_job_id.unwrap_or_default();
    let doc_rev_id = format!("rev:{}", job_id.as_str());
    let source_sha256 = match &imported {
        Some((_, digest)) => digest.clone(),
        None => sha256_file(&opts.input_path)?,
    };
    let ext = ext_lower(&opts.input_path);
    let is_caption = recording.is_some() || imported.is_some();
    let target_output = opts.output_path.clone().unwrap_or_else(|| {
        let output = derive_output_path(&opts.input_path, &opts.target_lang);
        if is_caption {
            output.with_extension("vtt")
        } else {
            output
        }
    });
    if is_caption && !matches!(ext_lower(&target_output).as_str(), "vtt" | "srt") {
        return Err(UtError::Usage("Choose .vtt or .srt for subtitles.".into()));
    }
    protect_original(&opts.input_path, &target_output)?;
    let db_path = opts.db_path.clone().unwrap_or_else(default_db_path);
    let mut store = UtStore::open(&db_path)?;
    // Capture prior glossary BEFORE saving new glossary so `--revise-from` can diff glossary deltas!
    let previous_project_glossary = if let Some(id) = &opts.revise_from_doc_rev_id {
        let rev = store
            .get_doc_revision(id)?
            .ok_or_else(|| UtError::Usage(format!("Revision '{id}' not found")))?;
        let context = revision_project(&store, &rev)?;
        if rev.project_id != opts.project_id
            || context.source_locale != opts.source_lang
            || context.target_locale != opts.target_lang
        {
            return Err(UtError::Usage(
                "Choose a previous revision in the same project and language pair.".into(),
            ));
        }
        revision_glossary(&store, &rev)?
    } else {
        None
    };
    if is_resume {
        store.mark_resumed(&job_id, &opts.backend_spec)?;
    } else {
        store.ensure_project(
            &opts.project_id,
            &opts.project_id,
            &opts.source_lang,
            &opts.target_lang,
            &opts.style,
        )?;
        if let Some(g) = &opts.glossary {
            store.save_glossary(&opts.project_id, g)?;
        }

        store.create_job(
            &job_id,
            &opts.project_id,
            "file_translate",
            &opts.input_path.display().to_string(),
            &source_sha256,
            Some(&target_output.display().to_string()),
            &opts.source_lang,
            &opts.target_lang,
            &opts.backend_spec,
        )?;
    }

    store.append_job_event(
        &job_id,
        "settings_v1",
        &serde_json::to_value(SavedSettings::from(opts))?,
    )?;
    if let Some(ref pack) = langpack {
        store.append_job_event(&job_id, "langpack_v1", &serde_json::to_value(pack)?)?;
    }
    let project_tm = store.list_project_tm(&opts.project_id)?;
    let style_hash = opts.style.hash().0;

    let worker_cfg = match resolve_worker_config_with_parallel(
        &opts.worker_exe,
        &opts.backend_spec,
        &opts.source_lang,
        &opts.target_lang,
        opts.concurrency.clamp(1, 8),
    ) {
        Ok(c) => c,
        Err(e) => {
            let _ = store.update_job_state(&job_id, "failed", None, None, None);
            return Err(e);
        }
    };
    let spawn_worker = |store: &mut UtStore| -> UtResult<WorkerSupervisor> {
        WorkerSupervisor::spawn_cancellable(&worker_cfg, cancel).inspect_err(|e| {
            let state = if matches!(e, UtError::Cancelled) {
                "cancelled"
            } else {
                "failed"
            };
            let _ = store.update_job_state(&job_id, state, None, None, None);
        })
    };
    let mut supervisor = match shared_worker.as_deref_mut() {
        Some(shared) => match shared.slot.take() {
            Some((existing_cfg, existing_sup)) if existing_cfg == worker_cfg => existing_sup,
            Some((_, existing_sup)) => {
                existing_sup.shutdown();
                let sup = spawn_worker(&mut store)?;
                shared.spawns += 1;
                sup
            }
            None => {
                let sup = spawn_worker(&mut store)?;
                shared.spawns += 1;
                sup
            }
        },
        None => spawn_worker(&mut store)?,
    };
    let model_info = supervisor.model_info.clone();

    let prompt_cfg = PromptConfig {
        template_version: "ut-prompt-v1".into(),
        mode: PromptMode::IndexTranslateInst,
        disable_thinking: true,
    };

    let format_res: UtResult<(Vec<u8>, Coverage, Vec<Warning>, String)> = (|| {
        if let Some((ref src, ref doc)) = json_catalog_input {
            return json_catalog_job::translate_json_catalog_job(
                &mut store,
                &doc_rev_id,
                &source_sha256,
                src,
                doc,
                previous_project_glossary.as_ref(),
                &mut supervisor,
                project_tm,
                style_hash,
                &job_id,
                opts,
                prompt_cfg,
                langpack.as_ref(),
                cancel,
            );
        }
        match ext.as_str() {
            "docx" | "pptx" | "xlsx" => {
                // Persist or reload canonical document revision in SQLite for crash-resume & review
                let canonical_list = if store.doc_rev_exists(&doc_rev_id)? {
                    store
                        .load_doc_segments(&doc_rev_id)?
                        .into_iter()
                        .map(|s| s.segment)
                        .collect::<Vec<_>>()
                } else {
                    let (_, extracted, _) =
                        extract_segments_stream(File::open(&opts.input_path)?, &opts.ooxml_policy)?;
                    let parent = opts.revise_from_doc_rev_id.clone().or_else(|| {
                        store
                            .latest_doc_revision_for_source(
                                &opts.project_id,
                                &opts.input_path.display().to_string(),
                            )
                            .ok()
                            .flatten()
                    });
                    store.save_doc_revision(
                        &doc_rev_id,
                        &opts.project_id,
                        &opts.input_path.display().to_string(),
                        &source_sha256,
                        parent.as_deref(),
                        &extracted,
                    )?;
                    extracted
                };

                // Compute live 4-tier incremental revision alignment if `--revise-from <doc_rev_id>` was requested!
                let mut revision_plans = HashMap::new();
                if let Some(prev_rev_id) = &opts.revise_from_doc_rev_id {
                    let old_segs = store.load_doc_segments(prev_rev_id)?;
                    let mut old_pairs = Vec::with_capacity(old_segs.len());
                    let mut old_src_by_db_id = HashMap::with_capacity(old_segs.len());
                    for s in old_segs {
                        let rev = store.load_active_revision(&s.seg_id)?;
                        old_src_by_db_id.insert(s.seg_id.clone(), s.segment.source_plain.clone());
                        old_pairs.push((s, rev));
                    }
                    let summary = ut_review::align_document_revision(
                        &old_pairs,
                        &canonical_list,
                        previous_project_glossary.as_ref(),
                        opts.glossary.as_ref(),
                        &opts.source_lang,
                        &opts.target_lang,
                        &opts.style,
                        &HashSet::new(),
                    );
                    for plan in summary.plans {
                        let old_src = plan
                            .matched_old_seg_id
                            .as_ref()
                            .and_then(|id| old_src_by_db_id.get(id).cloned());
                        revision_plans.insert(plan.new_seg_id.clone(), (plan, old_src));
                    }
                }

                let ordered_for_prewarm = canonical_list.clone();
                let canonical_segments: HashMap<String, Segment> = canonical_list
                    .into_iter()
                    .map(|s| (s.id.clone(), s))
                    .collect();

                let mut bridge = WorkerSegmentBridge {
                    supervisor: &mut supervisor,
                    store: Some(&mut store),
                    doc_rev_id: Some(doc_rev_id.clone()),
                    canonical_segments,
                    revision_plans,
                    project_tm,
                    style_hash,
                    job_id: job_id.clone(),
                    glossary: opts.glossary.as_ref(),
                    langpack: langpack.as_ref(),
                    style: opts.style.clone(),
                    prompt_cfg,
                    cancel: cancel.clone(),
                    past_context: Vec::new(),
                    prefetched_segments: HashMap::new(),
                    pending_checkpoints: HashMap::new(),
                    pending_langpack_feedback: HashMap::new(),
                    last_langpack_valid: HashMap::new(),
                    reused_ice: 0,
                    reused_tm: 0,
                    reused_checkpoint: 0,
                    worker_calls: 0,
                };
                bridge.prewarm_ooxml_segments(
                    &ordered_for_prewarm,
                    &opts.source_lang,
                    &opts.target_lang,
                    opts.concurrency.clamp(1, 8),
                )?;
                let src_file = File::open(&opts.input_path)?;
                let mut out_cursor = Cursor::new(Vec::new());
                let (kind, outcome) = translate_stream(
                    src_file,
                    &mut out_cursor,
                    &opts.source_lang,
                    &opts.target_lang,
                    &opts.ooxml_policy,
                    opts.glossary.as_ref(),
                    &mut bridge,
                )?;
                let (reused_ice, reused_tm) = (bridge.reused_ice, bridge.reused_tm);
                let cov = Coverage {
                    total_segments: outcome.total_segments,
                    translated: outcome.translated,
                    reused_ice,
                    reused_tm,
                    unchanged: outcome.unchanged,
                    skipped: outcome.skipped,
                    suspicious: outcome.suspicious,
                    inaccessible: outcome.inaccessible,
                };
                Ok((
                    out_cursor.into_inner(),
                    cov,
                    outcome.warnings,
                    kind.as_str().to_string(),
                ))
            }
            "md" | "markdown" => {
                let src = read_bounded_utf8(&opts.input_path, MAX_TEXT_INPUT_BYTES, "Input file")?;
                let mut bridge = make_plain_bridge(
                    &mut supervisor,
                    project_tm,
                    style_hash,
                    &job_id,
                    opts,
                    prompt_cfg,
                    cancel,
                )
                .with_langpack(langpack.as_ref());
                let qa_cfg = QaConfig::new(&opts.source_lang, &opts.target_lang);
                let mut coverage = Coverage::default();
                let mut warnings = Vec::new();
                let (out, _count, whole_doc_rejected) = translate_markdown_surgical_checked(
                    &src,
                    |s, ctx| {
                        let loc = ut_core::Locator {
                            part_path: "markdown".into(),
                            native_anchor: Some(ctx.locator_hint.clone()),
                            display: format!(
                                "{}{}",
                                ctx.section_heading
                                    .as_deref()
                                    .map(|h| format!("{h} · "))
                                    .unwrap_or_default(),
                                ctx.locator_hint
                            ),
                            ..Default::default()
                        };
                        let (draft, mut accepted, redacted) =
                            bridge.translate_wire_with_repair(ctx, s, &loc, &qa_cfg, false)?;
                        let mut has_warnings = !redacted.is_empty();
                        coverage.total_segments += 1;
                        warnings.extend(redacted);
                        if accepted
                            && !ut_formats::markdown::span_preserves_markdown_inline(s, &draft)
                        {
                            accepted = false;
                            has_warnings = true;
                            warnings.push(Warning {
                                code: WarningCode::DegradedFormatting,
                                severity: Severity::Blocking,
                                locator: Some(loc),
                                message: "Markdown syntax changed in translated span. The original span was kept.".into(),
                                detail: None,
                            });
                        }
                        if accepted {
                            coverage.translated += 1;
                            bridge.push_past_context(s.to_string(), draft.clone());
                        } else {
                            coverage.unchanged += 1;
                        }
                        if has_warnings {
                            coverage.suspicious += 1;
                        }
                        Ok(CheckedTranslation {
                            wire: if accepted { draft } else { s.to_string() },
                            accepted,
                            has_warnings,
                        })
                    },
                )?;
                if whole_doc_rejected > 0 {
                    coverage.translated = coverage.translated.saturating_sub(whole_doc_rejected);
                    coverage.unchanged += whole_doc_rejected;
                    coverage.suspicious += whole_doc_rejected;
                    warnings.push(Warning {
                        code: WarningCode::DegradedFormatting,
                        severity: Severity::Blocking,
                        locator: Some(ut_core::Locator {
                            part_path: "markdown".into(),
                            display: "Markdown structure".into(),
                            ..Default::default()
                        }),
                        message: format!(
                            "{whole_doc_rejected} span(s) altered document Markdown structure. The original span was kept."
                        ),
                        detail: None,
                    });
                }
                Ok((out.into_bytes(), coverage, warnings, "markdown".into()))
            }
            "html" | "htm" => {
                let src = read_bounded_utf8(&opts.input_path, MAX_TEXT_INPUT_BYTES, "Input file")?;
                let mut bridge = make_plain_bridge(
                    &mut supervisor,
                    project_tm,
                    style_hash,
                    &job_id,
                    opts,
                    prompt_cfg,
                    cancel,
                )
                .with_langpack(langpack.as_ref());
                let qa_cfg = QaConfig::new(&opts.source_lang, &opts.target_lang);
                let mut coverage = Coverage::default();
                let mut warnings = Vec::new();
                let (out, _count) =
                    translate_html_surgical_checked(&src, &opts.target_lang, |s, ctx| {
                        let loc = make_format_locator("html", ctx);
                        bridge.translate_checked_wire(
                            ctx,
                            s,
                            loc,
                            &qa_cfg,
                            s.contains('\n'),
                            &mut coverage,
                            &mut warnings,
                        )
                    })?;
                Ok((out.into_bytes(), coverage, warnings, "html".into()))
            }
            "po" => {
                let src = read_bounded_utf8(&opts.input_path, MAX_TEXT_INPUT_BYTES, "Input file")?;
                let mut bridge = make_plain_bridge(
                    &mut supervisor,
                    project_tm,
                    style_hash,
                    &job_id,
                    opts,
                    prompt_cfg,
                    cancel,
                )
                .with_langpack(langpack.as_ref());
                let qa_cfg = QaConfig::new(&opts.source_lang, &opts.target_lang);
                let mut coverage = Coverage::default();
                let mut warnings = Vec::new();
                let (out, _count) = translate_po_checked(&src, &opts.target_lang, |s, ctx| {
                    let loc = make_format_locator("po", ctx);
                    bridge.translate_checked_wire(
                        ctx,
                        s,
                        loc,
                        &qa_cfg,
                        s.contains('\n'),
                        &mut coverage,
                        &mut warnings,
                    )
                })?;
                Ok((out.into_bytes(), coverage, warnings, "po".into()))
            }
            "xcstrings" => {
                let src = read_bounded_utf8(&opts.input_path, MAX_TEXT_INPUT_BYTES, "Input file")?;
                let mut bridge = make_plain_bridge(
                    &mut supervisor,
                    project_tm,
                    style_hash,
                    &job_id,
                    opts,
                    prompt_cfg,
                    cancel,
                )
                .with_langpack(langpack.as_ref());
                let qa_cfg = QaConfig::new(&opts.source_lang, &opts.target_lang);
                let mut coverage = Coverage::default();
                let mut warnings = Vec::new();
                let (out, _count) =
                    translate_xcstrings_checked(&src, &opts.target_lang, |s, ctx| {
                        let loc = make_format_locator("xcstrings", ctx);
                        bridge.translate_checked_wire(
                            ctx,
                            s,
                            loc,
                            &qa_cfg,
                            s.contains('\n'),
                            &mut coverage,
                            &mut warnings,
                        )
                    })?;
                Ok((out.into_bytes(), coverage, warnings, "xcstrings".into()))
            }
            "xml" => {
                let src = read_bounded_utf8(&opts.input_path, MAX_TEXT_INPUT_BYTES, "Input file")?;
                let mut bridge = make_plain_bridge(
                    &mut supervisor,
                    project_tm,
                    style_hash,
                    &job_id,
                    opts,
                    prompt_cfg,
                    cancel,
                )
                .with_langpack(langpack.as_ref());
                let qa_cfg = QaConfig::new(&opts.source_lang, &opts.target_lang);
                let mut coverage = Coverage::default();
                let mut warnings = Vec::new();
                let (out, _count) = translate_android_strings_xml_checked(&src, |s, ctx| {
                    let loc = make_format_locator("android_xml", ctx);
                    bridge.translate_checked_wire(
                        ctx,
                        s,
                        loc,
                        &qa_cfg,
                        s.contains('\n'),
                        &mut coverage,
                        &mut warnings,
                    )
                })?;
                Ok((out.into_bytes(), coverage, warnings, "android_xml".into()))
            }
            "ftl" => {
                let src = read_bounded_utf8(&opts.input_path, MAX_TEXT_INPUT_BYTES, "Input file")?;
                let mut bridge = make_plain_bridge(
                    &mut supervisor,
                    project_tm,
                    style_hash,
                    &job_id,
                    opts,
                    prompt_cfg,
                    cancel,
                )
                .with_langpack(langpack.as_ref());
                let qa_cfg = QaConfig::new(&opts.source_lang, &opts.target_lang);
                let mut coverage = Coverage::default();
                let mut warnings = Vec::new();
                let (out, _count) = translate_fluent_ftl_checked(&src, |s, ctx| {
                    let loc = make_format_locator("fluent_ftl", ctx);
                    bridge.translate_checked_wire(
                        ctx,
                        s,
                        loc,
                        &qa_cfg,
                        s.contains('\n'),
                        &mut coverage,
                        &mut warnings,
                    )
                })?;
                Ok((out.into_bytes(), coverage, warnings, "fluent_ftl".into()))
            }
            "mf2" => {
                let src = read_bounded_utf8(&opts.input_path, MAX_TEXT_INPUT_BYTES, "Input file")?;
                let mut bridge = make_plain_bridge(
                    &mut supervisor,
                    project_tm,
                    style_hash,
                    &job_id,
                    opts,
                    prompt_cfg,
                    cancel,
                )
                .with_langpack(langpack.as_ref());
                let qa_cfg = QaConfig::new(&opts.source_lang, &opts.target_lang);
                let mut coverage = Coverage::default();
                let mut warnings = Vec::new();
                let (out, _count) =
                    translate_icu_message_checked(&src, &opts.target_lang, |s, ctx| {
                        let loc = make_format_locator("icu_mf2", ctx);
                        bridge.translate_checked_wire(
                            ctx,
                            s,
                            loc,
                            &qa_cfg,
                            s.contains('\n'),
                            &mut coverage,
                            &mut warnings,
                        )
                    })?;
                Ok((out.into_bytes(), coverage, warnings, "icu_mf2".into()))
            }
            "arb" => {
                let src = read_bounded_utf8(&opts.input_path, MAX_TEXT_INPUT_BYTES, "Input file")?;
                let mut bridge = make_plain_bridge(
                    &mut supervisor,
                    project_tm,
                    style_hash,
                    &job_id,
                    opts,
                    prompt_cfg,
                    cancel,
                )
                .with_langpack(langpack.as_ref());
                let qa_cfg = QaConfig::new(&opts.source_lang, &opts.target_lang);
                let mut coverage = Coverage::default();
                let mut warnings = Vec::new();
                let (out, _count) =
                    translate_arb_json_checked(&src, &opts.target_lang, |s, ctx| {
                        let loc = make_format_locator("flutter_arb", ctx);
                        bridge.translate_checked_wire(
                            ctx,
                            s,
                            loc,
                            &qa_cfg,
                            s.contains('\n'),
                            &mut coverage,
                            &mut warnings,
                        )
                    })?;
                Ok((out.into_bytes(), coverage, warnings, "flutter_arb".into()))
            }
            "srt" | "vtt" => {
                let src = read_bounded_utf8(&opts.input_path, MAX_TEXT_INPUT_BYTES, "Input file")?;
                let is_vtt = ext == "vtt";
                let cues = if is_vtt {
                    parse_webvtt(&src)
                } else {
                    parse_srt(&src)
                };
                let mut bridge = make_plain_bridge(
                    &mut supervisor,
                    project_tm,
                    style_hash,
                    &job_id,
                    opts,
                    prompt_cfg,
                    cancel,
                )
                .with_langpack(langpack.as_ref());
                let qa_cfg = QaConfig::new(&opts.source_lang, &opts.target_lang);
                let mut coverage = Coverage::default();
                let mut warnings = Vec::new();
                let (src_for_bilingual, tgt_cues, sub_warns) = match opts.subtitle_mode {
                    SubtitleMode::PreserveCues => {
                        if opts.concurrency > 1 {
                            let prewarm: Vec<(String, String, SegmentContext)> = cues
                                .iter()
                                .enumerate()
                                .filter_map(|(i, c)| {
                                    let joined = c.lines.join(" ");
                                    if joined.trim() == "[inaudible]" {
                                        return None;
                                    }
                                    let next_source =
                                        cues[i + 1..].iter().map(|n| n.lines.join(" ")).find(|t| {
                                            !t.trim().is_empty() && t.trim() != "[inaudible]"
                                        });
                                    let id = format!("cue:{i}");
                                    Some((
                                        id.clone(),
                                        joined,
                                        SegmentContext {
                                            locator_hint: id,
                                            translator_note: c.speaker.clone(),
                                            section_heading: None,
                                            next_source,
                                        },
                                    ))
                                })
                                .collect();
                            bridge.prewarm_wire_items(
                                &prewarm,
                                &opts.source_lang,
                                &opts.target_lang,
                                opts.concurrency,
                            )?;
                        }
                        let mut tgt_cues = Vec::with_capacity(cues.len());
                        for (i, c) in cues.iter().enumerate() {
                            let joined = c.lines.join(" ");
                            if joined.trim() == "[inaudible]" {
                                tgt_cues.push(c.clone());
                                continue;
                            }
                            let next_source = cues[i + 1..]
                                .iter()
                                .map(|n| n.lines.join(" "))
                                .find(|t| !t.trim().is_empty() && t.trim() != "[inaudible]");
                            let ctx = SegmentContext {
                                locator_hint: format!("cue:{i}"),
                                translator_note: c.speaker.clone(),
                                section_heading: None,
                                next_source,
                            };
                            let loc = ut_core::Locator {
                                part_path: ext.clone(),
                                line_number: Some((i + 1) as u32),
                                native_anchor: Some(format!("cue:{i}")),
                                display: format!("Cue {}", i + 1),
                                ..Default::default()
                            };
                            let res = bridge.translate_checked_wire(
                                &ctx,
                                &joined,
                                loc,
                                &qa_cfg,
                                false,
                                &mut coverage,
                                &mut warnings,
                            )?;
                            tgt_cues.push(ut_audio::SubtitleCue {
                                index: i + 1,
                                start_ms: c.start_ms,
                                end_ms: c.end_ms,
                                speaker: c.speaker.clone(),
                                lines: vec![res.wire],
                            });
                        }
                        let warns = ut_audio::validate_subtitle_cues(&tgt_cues, &opts.target_lang);
                        (cues, tgt_cues, warns)
                    }
                    SubtitleMode::ResegmentTurns => {
                        let turns = merge_cues_to_turns(&cues);
                        let mut translated_turns = Vec::with_capacity(turns.len());
                        for (i, turn) in turns.iter().enumerate() {
                            if turn.kind == ut_audio::asr::TranscriptUnitKind::Inaudible {
                                translated_turns.push("[inaudible]".into());
                                continue;
                            }
                            let next_source = turns[i + 1..]
                                .iter()
                                .find(|n| {
                                    n.kind == ut_audio::asr::TranscriptUnitKind::Speech
                                        && !n.text.trim().is_empty()
                                })
                                .map(|n| n.text.clone());
                            let ctx = SegmentContext {
                                locator_hint: turn.id.clone(),
                                translator_note: turn.speaker.clone(),
                                section_heading: None,
                                next_source,
                            };
                            let loc = ut_core::Locator {
                                part_path: ext.clone(),
                                native_anchor: Some(turn.id.clone()),
                                display: format!("Turn {}", i + 1),
                                ..Default::default()
                            };
                            let res = bridge.translate_checked_wire(
                                &ctx,
                                &turn.text,
                                loc,
                                &qa_cfg,
                                false,
                                &mut coverage,
                                &mut warnings,
                            )?;
                            translated_turns.push(res.wire);
                        }
                        caption_turns(
                            &turns,
                            &translated_turns,
                            &opts.source_lang,
                            &opts.target_lang,
                            opts.bilingual_subtitles,
                            opts.subtitle_mode,
                        )
                    }
                };
                warnings.extend(sub_warns);
                let rendered = if opts.bilingual_subtitles {
                    let fmt = if is_vtt {
                        SubtitleFormat::WebVtt
                    } else {
                        SubtitleFormat::Srt
                    };
                    emit_bilingual_subtitles(&src_for_bilingual, &tgt_cues, fmt).0
                } else if is_vtt {
                    emit_webvtt(&tgt_cues, true)
                } else {
                    emit_srt(&tgt_cues, false)
                };
                Ok((rendered.into_bytes(), coverage, warnings, ext.clone()))
            }
            "txt" => {
                let src = read_bounded_utf8(&opts.input_path, MAX_TEXT_INPUT_BYTES, "Input file")?;
                let mut bridge = make_plain_bridge(
                    &mut supervisor,
                    project_tm,
                    style_hash,
                    &job_id,
                    opts,
                    prompt_cfg,
                    cancel,
                )
                .with_langpack(langpack.as_ref());
                let mut rendered = String::with_capacity(src.len());
                let mut coverage = Coverage::default();
                let mut warnings = Vec::new();
                let cfg = QaConfig::new(&opts.source_lang, &opts.target_lang);
                let sep = if matches!(
                    ut_core::glossary::primary_lang(&opts.target_lang),
                    "ja" | "zh" | "th"
                ) {
                    ""
                } else {
                    " "
                };
                let input = if let Some(without) = src.strip_prefix('\u{feff}') {
                    rendered.push('\u{feff}');
                    without
                } else {
                    &src
                };
                let chunks: Vec<&str> = input.split_inclusive('\n').collect();
                if opts.concurrency > 1 {
                    let mut prewarm = Vec::new();
                    for (i, &chunk) in chunks.iter().enumerate() {
                        let line = chunk
                            .strip_suffix("\r\n")
                            .or_else(|| chunk.strip_suffix('\n'))
                            .unwrap_or(chunk);
                        let content = line.trim();
                        if content.is_empty() {
                            continue;
                        }
                        let sentences = segment_sentences_srx(content, &opts.source_lang);
                        let next_line = chunks[i + 1..]
                            .iter()
                            .map(|c| c.trim())
                            .find(|c| !c.is_empty())
                            .map(ToString::to_string);
                        if sentences.len() <= 1 {
                            let id = format!("txt:{i}");
                            prewarm.push((
                                id.clone(),
                                content.to_string(),
                                SegmentContext {
                                    locator_hint: id,
                                    translator_note: None,
                                    section_heading: None,
                                    next_source: next_line,
                                },
                            ));
                        } else {
                            for (j, sent) in sentences.iter().enumerate() {
                                let next_sent = sentences
                                    .get(j + 1)
                                    .map(|s| (*s).to_string())
                                    .or_else(|| next_line.clone());
                                let id = format!("txt:{i}:{j}");
                                prewarm.push((
                                    id.clone(),
                                    (*sent).to_string(),
                                    SegmentContext {
                                        locator_hint: id,
                                        translator_note: None,
                                        section_heading: None,
                                        next_source: next_sent,
                                    },
                                ));
                            }
                        }
                    }
                    bridge.prewarm_wire_items(
                        &prewarm,
                        &opts.source_lang,
                        &opts.target_lang,
                        opts.concurrency,
                    )?;
                }
                for (i, &chunk) in chunks.iter().enumerate() {
                    let line = chunk
                        .strip_suffix("\r\n")
                        .or_else(|| chunk.strip_suffix('\n'))
                        .unwrap_or(chunk);
                    let content = line.trim();
                    if content.is_empty() {
                        rendered.push_str(chunk);
                        continue;
                    }
                    rendered.push_str(&line[..line.len() - line.trim_start().len()]);
                    let sentences = segment_sentences_srx(content, &opts.source_lang);
                    let next_line = chunks[i + 1..]
                        .iter()
                        .map(|c| c.trim())
                        .find(|c| !c.is_empty())
                        .map(ToString::to_string);
                    let mut emit = |id: &str,
                                    text: &str,
                                    next_src: Option<String>,
                                    join: bool|
                     -> UtResult<()> {
                        if join {
                            rendered.push_str(sep);
                        }
                        let ctx = SegmentContext {
                            locator_hint: id.to_string(),
                            translator_note: None,
                            section_heading: None,
                            next_source: next_src,
                        };
                        let locator = ut_core::Locator {
                            part_path: "text".into(),
                            line_number: Some((i + 1) as u32),
                            native_anchor: Some(id.to_string()),
                            display: format!("Line {}", i + 1),
                            ..Default::default()
                        };
                        let res = bridge.translate_checked_wire(
                            &ctx,
                            text,
                            locator,
                            &cfg,
                            false,
                            &mut coverage,
                            &mut warnings,
                        )?;
                        rendered.push_str(&res.wire);
                        Ok(())
                    };
                    if sentences.len() <= 1 {
                        emit(&format!("txt:{i}"), content, next_line, false)?;
                    } else {
                        for (j, sent) in sentences.iter().enumerate() {
                            let next_sent = sentences
                                .get(j + 1)
                                .map(|s| (*s).to_string())
                                .or_else(|| next_line.clone());
                            emit(&format!("txt:{i}:{j}"), sent, next_sent, j != 0)?;
                        }
                    }
                    rendered.push_str(&chunk[line.trim_end().len()..]);
                }
                Ok((rendered.into_bytes(), coverage, warnings, "txt".into()))
            }
            "json"
                if opts
                    .input_path
                    .to_string_lossy()
                    .ends_with(".ut-transcript.json") =>
            {
                let (transcript, _) = imported
                    .as_ref()
                    .ok_or_else(|| UtError::Internal("Missing transcript".into()))?;
                let mut bridge = make_plain_bridge(
                    &mut supervisor,
                    project_tm,
                    style_hash,
                    &job_id,
                    opts,
                    prompt_cfg,
                    cancel,
                )
                .with_langpack(langpack.as_ref());
                let (rendered, cov, warns, out_ext) = translate_transcript_to_subtitles(
                    transcript,
                    &target_output,
                    opts,
                    &mut bridge,
                )?;
                Ok((
                    rendered.into_bytes(),
                    cov,
                    warns,
                    format!("ut-transcript->{out_ext}"),
                ))
            }
            _ if recording.is_some() => {
                let transcript = recording
                    .as_ref()
                    .ok_or_else(|| UtError::Internal("Missing recording".into()))?;
                let mut bridge = make_plain_bridge(
                    &mut supervisor,
                    project_tm,
                    style_hash,
                    &job_id,
                    opts,
                    prompt_cfg,
                    cancel,
                )
                .with_langpack(langpack.as_ref());
                let (rendered, cov, warns, out_ext) = translate_transcript_to_subtitles(
                    transcript,
                    &target_output,
                    opts,
                    &mut bridge,
                )?;
                Ok((
                    rendered.into_bytes(),
                    cov,
                    warns,
                    format!("audio->{out_ext}"),
                ))
            }
            "json" => Err(UtError::UnsupportedInput {
                code: "UNSUPPORTED_FORMAT".into(),
                message: "Unsupported file extension '.json'. Arbitrary JSON is not translated automatically; pass --format json-catalog for keyed JSON localization catalogs.".into(),
            }),
            other => Err(UtError::UnsupportedInput {
                code: "UNSUPPORTED_FORMAT".into(),
                message: format!("Unsupported file extension '.{other}'"),
            }),
        }
    })();

    let (staged_bytes, coverage, mut warnings, format_label) = match format_res {
        Ok(v) => v,
        Err(e) => {
            let state = if matches!(e, UtError::Cancelled) {
                "cancelled"
            } else {
                "interrupted"
            };
            let _ = store.update_job_state(&job_id, state, None, None, None);
            supervisor.shutdown();
            return Err(e);
        }
    };

    // Always flush worker recurrent/KV state between documents so zero cross-document leakage occurs!
    let flushed_ok = supervisor.flush_state().is_ok();
    let digest_res = verify_expected_model_digest(
        worker_cfg.expected_model_sha256.as_deref(),
        &worker_cfg.backend_spec,
    );
    if flushed_ok
        && digest_res.is_ok()
        && !cancel.is_cancelled()
        && let Some(shared) = shared_worker
    {
        shared.slot = Some((worker_cfg, supervisor));
    } else {
        supervisor.shutdown();
    }
    if let Err(err) = digest_res {
        let _ = store.update_job_state(&job_id, "failed", None, None, None);
        return Err(err);
    }

    if cancel.is_cancelled() {
        store.update_job_state(&job_id, "cancelled", None, None, None)?;
        return Err(UtError::Cancelled);
    }
    if store.doc_rev_exists(&doc_rev_id)? {
        warnings.extend(collect_redacted_discourse_warnings(
            &store,
            &doc_rev_id,
            opts,
        )?);
    }
    let output_sha256 = sha256_bytes(&staged_bytes);
    let status = output_status(coverage.inaccessible, &warnings);

    let receipt = TranslationReceipt {
        schema_version: SCHEMA_VERSION,
        job_id: job_id.clone(),
        status: status.into(),
        source_path: opts.input_path.display().to_string(),
        source_sha256,
        output_path: Some(target_output.display().to_string()),
        output_sha256: Some(output_sha256),
        source_lang: opts.source_lang.clone(),
        target_lang: opts.target_lang.clone(),
        format: format_label,
        model: model_info,
        coverage,
        warnings,
        elapsed_ms: started.elapsed().as_millis() as u64,
    };

    let staged = match StagedOutput::write_bytes(&target_output, &job_id, &staged_bytes) {
        Ok(staged) => staged,
        Err(err) => {
            store.update_job_state(&job_id, "failed", None, None, None)?;
            return Err(err);
        }
    };
    publish_job(
        &mut store,
        &staged.staged_path,
        &target_output,
        receipt,
        opts.collision,
        opts.write_receipt_file,
    )
}

fn make_format_locator(part_path: &str, ctx: &SegmentContext) -> ut_core::Locator {
    ut_core::Locator {
        part_path: part_path.into(),
        native_anchor: Some(ctx.locator_hint.clone()),
        display: ctx.locator_hint.clone(),
        ..Default::default()
    }
}

/// Evaluate a candidate wire translation against source wire tags, deterministic QA, and line rules,
/// returning `(accepted, redacted_warnings)` without leaking private source/target values.
pub(crate) fn evaluate_wire_segment(
    source_wire: &str,
    draft_wire: &str,
    locator: ut_core::Locator,
    cfg: &QaConfig,
    glossary: Option<&Glossary>,
    allow_multiline: bool,
) -> (bool, Vec<Warning>) {
    let src_ir =
        SegmentIr::from_wire_input(source_wire).unwrap_or_else(|_| SegmentIr::plain(source_wire));
    let mut report = match src_ir.parse_wire_output(draft_wire) {
        Ok(tgt_ir) => ut_core::check_segment_qa(&src_ir, &tgt_ir, glossary, Some(&locator), cfg),
        Err(tag_errs) => {
            let mut r = ut_core::QaReport::default();
            for err in tag_errs {
                r.warnings.push(Warning {
                    code: WarningCode::UnmatchedPlaceholder,
                    severity: Severity::Blocking,
                    locator: Some(locator.clone()),
                    message: err.to_string(),
                    detail: None,
                });
            }
            r
        }
    };
    let bad_lines =
        (!allow_multiline && draft_wire.contains(['\n', '\r'])) || draft_wire.contains('\0');
    if draft_wire.trim().is_empty() || bad_lines {
        report.warnings.push(Warning {
            code: WarningCode::DegradedFormatting,
            severity: Severity::Blocking,
            locator: Some(locator),
            message: "The model returned an empty segment or changed the line structure.".into(),
            detail: None,
        });
    }
    let accepted = !report.has_blocking();
    let mut out_warnings = Vec::with_capacity(report.warnings.len());
    for mut w in report.warnings {
        w.detail = None;
        match w.code {
            WarningCode::GlossaryForbidden => {
                w.message = "The draft contains a forbidden glossary term.".into()
            }
            WarningCode::GlossaryMissing => w.message = "Check the preferred glossary term.".into(),
            WarningCode::AmbiguousSlashDate => w.message = "Check the day and month order.".into(),
            _ => {}
        }
        if w.severity == Severity::Blocking {
            w.message.push_str(" The original segment was kept.");
        }
        out_warnings.push(w);
    }
    (accepted, out_warnings)
}

#[test]
fn text_receipt_reports_rejected_segments_without_their_contents() {
    let mut coverage = Coverage::default();
    let mut warnings = Vec::new();
    for invalid in [
        "",
        " \t",
        "line\nbreak",
        "a\0b",
        "13 euros",
        "13 dollars user@private.invalid",
    ] {
        let (accepted, redacted) = evaluate_wire_segment(
            "13 dollars",
            invalid,
            ut_core::Locator::default(),
            &QaConfig::new("en", "de"),
            None,
            false,
        );
        assert!(!accepted);
        coverage.total_segments += 1;
        coverage.unchanged += 1;
        if !redacted.is_empty() {
            coverage.suspicious += 1;
        }
        warnings.extend(redacted);
    }
    assert_eq!(coverage.unchanged, 6);
    assert_eq!(coverage.translated, 0);
    assert!(
        warnings
            .iter()
            .all(|w| w.detail.is_none() && !w.message.contains("private.invalid"))
    );
    assert_eq!(output_status(0, &warnings), "partial");
}

fn make_plain_bridge<'a>(
    supervisor: &'a mut WorkerSupervisor,
    project_tm: Vec<TmEntry>,
    style_hash: String,
    job_id: &JobId,
    opts: &'a TranslateJobOptions,
    prompt_cfg: PromptConfig,
    cancel: &CancelToken,
) -> WorkerSegmentBridge<'a> {
    WorkerSegmentBridge {
        supervisor,
        store: None,
        doc_rev_id: None,
        canonical_segments: HashMap::new(),
        revision_plans: HashMap::new(),
        project_tm,
        style_hash,
        job_id: job_id.clone(),
        glossary: opts.glossary.as_ref(),
        langpack: None,
        style: opts.style.clone(),
        prompt_cfg,
        cancel: cancel.clone(),
        past_context: Vec::new(),
        prefetched_segments: HashMap::new(),
        pending_checkpoints: HashMap::new(),
        pending_langpack_feedback: HashMap::new(),
        last_langpack_valid: HashMap::new(),
        reused_ice: 0,
        reused_tm: 0,
        reused_checkpoint: 0,
        worker_calls: 0,
    }
}

// A source turn and its translation are the smallest aligned pair available.
// Splitting each language independently could pair a long sentence with the
// next speaker. Keep bilingual turns together and flag lines that run long.
fn caption_turns(
    units: &[ut_audio::TranscriptUnit],
    translations: &[String],
    source_lang: &str,
    target_lang: &str,
    bilingual: bool,
    mode: SubtitleMode,
) -> (
    Vec<ut_audio::SubtitleCue>,
    Vec<ut_audio::SubtitleCue>,
    Vec<Warning>,
) {
    use ut_audio::asr::TranscriptUnitKind as Kind;
    if !bilingual && mode == SubtitleMode::ResegmentTurns {
        let (target, warnings) = resegment_utterances_to_cues(units, translations, target_lang);
        return (Vec::new(), target, warnings);
    }
    let mut source = Vec::new();
    let mut target = Vec::new();
    let src_rtl = ut_audio::SubtitleProfile::for_locale(source_lang).is_rtl;
    let tgt_rtl = ut_audio::SubtitleProfile::for_locale(target_lang).is_rtl;
    for (u, tx) in units.iter().zip(translations) {
        if u.kind == Kind::Silence {
            continue;
        }
        let index = target.len() + 1;
        let cue = |text: &str, rtl: bool| {
            let mut line = if u.kind == Kind::Inaudible {
                "[inaudible]".to_owned()
            } else {
                text.lines().map(str::trim).collect::<Vec<_>>().join(" ")
            };
            if u.has_overlap && !line.contains("[overlap]") {
                line.insert_str(0, "[overlap] ");
            }
            if rtl {
                line = ut_audio::subtitles::apply_rtl_bidi_isolates(&line);
            }
            ut_audio::SubtitleCue {
                index,
                start_ms: u.start_ms,
                end_ms: u.end_ms,
                speaker: u.speaker.clone(),
                lines: vec![line],
            }
        };
        if bilingual {
            source.push(cue(&u.text, src_rtl));
        }
        target.push(cue(tx, tgt_rtl));
    }
    let warnings = ut_audio::validate_subtitle_cues(&target, target_lang);
    (source, target, warnings)
}

fn translate_transcript_to_subtitles(
    transcript: &ut_audio::Transcript,
    target_output: &Path,
    opts: &TranslateJobOptions,
    bridge: &mut WorkerSegmentBridge<'_>,
) -> UtResult<(String, Coverage, Vec<Warning>, String)> {
    let mut translated_texts = Vec::with_capacity(transcript.units.len());
    let qa_cfg = QaConfig::new(&opts.source_lang, &opts.target_lang);
    let mut cov = Coverage::default();
    let mut warnings = Vec::new();
    for (i, u) in transcript.units.iter().enumerate() {
        match u.kind {
            ut_audio::asr::TranscriptUnitKind::Silence => {
                translated_texts.push(String::new());
            }
            ut_audio::asr::TranscriptUnitKind::Inaudible => {
                translated_texts.push("[inaudible]".into());
            }
            ut_audio::asr::TranscriptUnitKind::Speech => {
                let next_source = transcript.units[i + 1..]
                    .iter()
                    .find(|n| {
                        n.kind == ut_audio::asr::TranscriptUnitKind::Speech
                            && !n.text.trim().is_empty()
                    })
                    .map(|n| n.text.clone());
                let ctx = SegmentContext {
                    locator_hint: format!("utt:{i}"),
                    translator_note: u.speaker.clone(),
                    section_heading: None,
                    next_source,
                };
                let loc = ut_core::Locator {
                    part_path: "transcript".into(),
                    native_anchor: Some(format!("utt:{i}")),
                    display: format!("Utterance {}", i + 1),
                    ..Default::default()
                };
                let res = bridge.translate_checked_wire(
                    &ctx,
                    &u.text,
                    loc,
                    &qa_cfg,
                    false,
                    &mut cov,
                    &mut warnings,
                )?;
                translated_texts.push(res.wire);
            }
        }
    }
    let out_ext = ext_lower(target_output);
    let (rendered, sub_warns) = captions::render(
        transcript,
        &translated_texts,
        &opts.source_lang,
        &opts.target_lang,
        opts.bilingual_subtitles,
        opts.subtitle_mode,
        &out_ext,
    )?;
    warnings.extend(sub_warns);
    Ok((rendered, cov, warnings, out_ext))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImpactSegmentItem {
    pub seg_id: String,
    pub locator: String,
    pub source_plain: String,
    pub tier: ut_review::AlignmentTier,
    pub reopened: bool,
    pub reasons: Vec<String>,
}

/// Zero-LLM dry-run impact preview showing exactly which approved segments stay locked
/// and which reopen when a source file, glossary, or style/formality profile changes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RevisionImpactReport {
    pub schema_version: u32,
    pub base_doc_rev_id: String,
    pub project_id: String,
    pub source_path: String,
    pub total_segments: usize,
    pub locked_reused: usize,
    pub reopened_count: usize,
    pub glossary_diff: Option<ut_review::GlossaryDiff>,
    pub marked_stale_in_db: bool,
    pub segments: Vec<ImpactSegmentItem>,
}

/// Preview (and optionally mark stale in SQLite without touching target text) the exact segment-level
/// impact of a new source file, updated glossary, or updated style/formality profile — ZERO LLM calls!
pub fn preview_revision_impact(
    db_path: &Path,
    doc_rev_id: &str,
    new_source_path: Option<&Path>,
    new_glossary: Option<&Glossary>,
    new_style: Option<&StyleProfile>,
    mark_stale: bool,
) -> UtResult<RevisionImpactReport> {
    let mut store = UtStore::open(db_path)?;
    let doc_rev = store
        .get_doc_revision(doc_rev_id)?
        .ok_or_else(|| UtError::Usage(format!("Document revision '{doc_rev_id}' not found")))?;
    let project = revision_project(&store, &doc_rev)?;
    let old_glossary = revision_glossary(&store, &doc_rev)?;
    let old_segs = store.load_doc_segments(doc_rev_id)?;

    let mut old_pairs = Vec::with_capacity(old_segs.len());
    for s in &old_segs {
        let rev = store.load_active_revision(&s.seg_id)?;
        old_pairs.push((s.clone(), rev));
    }

    let is_json_catalog_rev = old_segs
        .first()
        .is_some_and(|s| s.segment.locator.part_path == JSON_CATALOG_PART_PATH);
    let saved_catalog_ctx = doc_rev_id
        .strip_prefix("rev:")
        .and_then(|id| load_settings(&store, id).ok().flatten())
        .and_then(|s| s.catalog_context);

    let (target_source_path, new_segments) = if let Some(p) = new_source_path {
        if is_json_catalog_rev {
            let src = read_bounded_utf8(p, MAX_TEXT_INPUT_BYTES, "Input file")?;
            let doc = parse_json_catalog_strict(&src)?;
            let extracted = extract_json_catalog_segments(&doc, saved_catalog_ctx.as_ref());
            (p.display().to_string(), extracted)
        } else {
            let (_, extracted, _) =
                extract_segments_stream(File::open(p)?, &OoxmlPolicy::default())?;
            (p.display().to_string(), extracted)
        }
    } else {
        (
            doc_rev.source_path.clone(),
            old_segs.iter().map(|s| s.segment.clone()).collect(),
        )
    };

    let effective_style = new_style.unwrap_or(&project.style_profile);
    let effective_glossary = new_glossary.or(old_glossary.as_ref());
    let gloss_diff =
        new_glossary.map(|ng| ut_review::diff_glossaries(old_glossary.as_ref(), Some(ng)));

    let summary = ut_review::align_document_revision(
        &old_pairs,
        &new_segments,
        old_glossary.as_ref(),
        effective_glossary,
        &project.source_locale,
        &project.target_locale,
        effective_style,
        &HashSet::new(),
    );

    let seg_meta: HashMap<&str, (&str, &str)> = new_segments
        .iter()
        .map(|s| {
            (
                s.id.as_str(),
                (s.locator.display.as_str(), s.source_plain.as_str()),
            )
        })
        .collect();

    let mut items = Vec::with_capacity(summary.plans.len());
    for plan in &summary.plans {
        let (loc, src_plain) = seg_meta
            .get(plan.new_seg_id.as_str())
            .copied()
            .unwrap_or(("", ""));
        let reasons: Vec<String> = plan
            .reopen_reasons
            .iter()
            .map(|r| format!("{r:?}"))
            .collect();
        if mark_stale
            && new_source_path.is_none()
            && let Some(old_db_seg_id) = &plan.matched_old_seg_id
        {
            let _ = store.mark_active_revision_stale(old_db_seg_id, &reasons);
        }
        items.push(ImpactSegmentItem {
            seg_id: plan.new_seg_id.clone(),
            locator: loc.to_string(),
            source_plain: src_plain.to_string(),
            tier: plan.tier,
            reopened: plan.reopened,
            reasons,
        });
    }

    Ok(RevisionImpactReport {
        schema_version: SCHEMA_VERSION,
        base_doc_rev_id: doc_rev_id.to_string(),
        project_id: doc_rev.project_id,
        source_path: target_source_path,
        total_segments: summary.total_segments,
        locked_reused: summary.locked_reused,
        reopened_count: summary.reopened_count,
        glossary_diff: gloss_diff,
        marked_stale_in_db: mark_stale && new_source_path.is_none(),
        segments: items,
    })
}

/// Retry committing a preserved `.ut-tmp` staged copy after a Windows Word/PowerPoint lock clears!
pub fn retry_save_job(job_id: &str, db_path: &Path, policy: CollisionPolicy) -> UtResult<PathBuf> {
    let mut store = UtStore::open(db_path)?;
    let job = store
        .get_job(job_id)?
        .ok_or_else(|| UtError::Usage(format!("Job '{job_id}' not found")))?;
    let staged_str = job
        .staged_path
        .ok_or_else(|| UtError::Usage(format!("Job '{job_id}' has no pending staged file")))?;
    let dest_str = job
        .output_path
        .ok_or_else(|| UtError::Usage(format!("Job '{job_id}' has no target output path")))?;

    let staged = Path::new(&staged_str);
    let dest = Path::new(&dest_str);
    protect_original(Path::new(&job.source_path), dest)?;
    let receipt: TranslationReceipt =
        serde_json::from_str(job.receipt_json.as_deref().ok_or_else(|| {
            UtError::Usage(
                "This older staged job has no verification receipt. Start a new job.".into(),
            )
        })?)?;
    if job.state != "awaiting_output_commit"
        || receipt.job_id != job.job_id
        || staged.parent() != dest.parent()
        || !fs::symlink_metadata(staged)?.is_file()
        || receipt.output_sha256.as_ref() != Some(&sha256_file(staged)?)
    {
        return Err(UtError::SecurityRefusal {
            code: "STAGED_OUTPUT_CHANGED".into(),
            message: "The staged copy no longer matches the validated job. Start a new job.".into(),
        });
    }
    let write_receipt = load_settings(&store, job_id)?.is_some_and(|s| s.write_receipt_file);
    let result = publish_job(&mut store, staged, dest, receipt, policy, write_receipt)?;
    Ok(PathBuf::from(result.output_path.ok_or_else(|| {
        UtError::Internal("Missing committed path".into())
    })?))
}

/// Returns true when a review row represents a changed, newly translated, stale, or
/// unapproved entry that still requires human review.
pub fn review_row_is_changed(row: &ReviewRow) -> bool {
    !matches!(
        row.provenance,
        SegmentProvenance::LockedIce | SegmentProvenance::HumanApproved
    ) || !row.stale_reasons.is_empty()
}

/// Load only changed or unapproved review rows for a document revision (`review list --changed-only`).
pub fn load_changed_review_rows(db_path: &Path, doc_rev_id: &str) -> UtResult<Vec<ReviewRow>> {
    Ok(load_review_rows(db_path, doc_rev_id)?
        .into_iter()
        .filter(review_row_is_changed)
        .collect())
}

/// Load all reviewable segments and their active target revisions for a document revision in SQLite.
pub fn load_review_rows(db_path: &Path, doc_rev_id: &str) -> UtResult<Vec<ReviewRow>> {
    let store = UtStore::open(db_path)?;
    let segs = store.load_doc_segments(doc_rev_id)?;
    let mut out = Vec::with_capacity(segs.len());
    for s in segs {
        let is_catalog = s.segment.locator.part_path == JSON_CATALOG_PART_PATH;
        let active = store.load_active_revision(&s.seg_id)?;
        let (
            target_plain,
            target_wire,
            provenance,
            active_rev_id,
            base_rev_id,
            base_target_wire,
            stale_reasons,
        ) = match active {
            Some(r) => {
                let base_wire = r
                    .base_rev_id
                    .as_deref()
                    .and_then(|bid| store.load_revision_by_id(bid).ok().flatten())
                    .map(|br| br.target_ir.to_wire_string());
                let display_plain = if is_catalog {
                    render_catalog_ir(&r.target_ir)
                } else {
                    r.target_plain
                };
                (
                    display_plain,
                    r.target_ir.to_wire_string(),
                    r.provenance,
                    Some(r.seg_rev_id),
                    r.base_rev_id,
                    base_wire,
                    r.stale_reasons,
                )
            }
            None => (
                String::new(),
                String::new(),
                SegmentProvenance::Untranslated,
                None,
                None,
                None,
                Vec::new(),
            ),
        };
        out.push(ReviewRow {
            db_seg_id: s.seg_id,
            seg_id: s.segment.id,
            seq_index: s.seq_index,
            locator_display: s.segment.locator.display,
            source_plain: s.segment.source_plain,
            source_wire: s.segment.ir.to_wire_string(),
            target_plain,
            target_wire,
            provenance,
            active_rev_id,
            base_rev_id,
            base_target_wire,
            stale_reasons,
        });
    }
    Ok(out)
}

fn find_stored_segment(
    store: &UtStore,
    doc_rev_id: &str,
    seg_id_or_db_id: &str,
) -> UtResult<StoredSegment> {
    let segs = store.load_doc_segments(doc_rev_id)?;
    segs.into_iter()
        .find(|s| s.seg_id == seg_id_or_db_id || s.segment.id == seg_id_or_db_id)
        .ok_or_else(|| {
            UtError::Usage(format!(
                "Segment '{seg_id_or_db_id}' not found in revision '{doc_rev_id}'"
            ))
        })
}

/// Approve (and optionally edit) a segment revision; strictly write-gated TM commit happens ONLY here!
pub fn approve_review_segment(
    db_path: &Path,
    doc_rev_id: &str,
    seg_id: &str,
    edited_target_wire: Option<&str>,
    commit_to_tm: bool,
) -> UtResult<(String, Option<String>)> {
    approve_visible_segment(
        db_path,
        doc_rev_id,
        seg_id,
        edited_target_wire,
        commit_to_tm,
        None,
    )
}

/// A UI that has shown a passage passes its active revision, or the empty string
/// for an untranslated row. A caller without a preview can approve the latest.
pub fn approve_visible_segment(
    db_path: &Path,
    doc_rev_id: &str,
    seg_id: &str,
    edited_target_wire: Option<&str>,
    commit_to_tm: bool,
    expected: Option<&str>,
) -> UtResult<(String, Option<String>)> {
    let mut store = UtStore::open(db_path)?;
    let doc_rev = store
        .get_doc_revision(doc_rev_id)?
        .ok_or_else(|| UtError::Usage(format!("Document revision '{doc_rev_id}' not found")))?;
    let project = revision_project(&store, &doc_rev)?;
    let stored = find_stored_segment(&store, doc_rev_id, seg_id)?;
    let active = store.load_active_revision(&stored.seg_id)?;

    let current = active.as_ref().map(|r| r.seg_rev_id.as_str());
    if expected.is_some_and(|id| id != current.unwrap_or_default()) {
        return Err(UtError::Usage("This passage changed elsewhere. Copy your draft, reload the document and compare before approving.".into()));
    }
    if edited_target_wire.is_some_and(|text| text.trim().is_empty()) {
        return Err(UtError::Usage(
            "Enter a translation before approving this passage.".into(),
        ));
    }
    let is_catalog = stored.segment.locator.part_path == JSON_CATALOG_PART_PATH;
    let target_ir = match edited_target_wire {
        Some(wire) if is_catalog => {
            encode_catalog_review_edit(&stored.segment.ir, &stored.segment.source_plain, wire)?
        }
        Some(wire) => stored.segment.ir.parse_wire_output(wire).map_err(|errs| {
            let msg = errs
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ");
            UtError::Usage(format!("Edited segment broke inline tags: {msg}"))
        })?,
        None => active
            .as_ref()
            .map(|r| r.target_ir.clone())
            .ok_or_else(|| UtError::Usage("Segment has no active target to approve".into()))?,
    };

    let new_rev_id = format!("app:{}", JobId::new());
    let tm_id = store.approve_revision(
        &stored,
        &new_rev_id,
        &target_ir,
        current,
        &project.style_profile_hash,
        commit_to_tm.then_some(doc_rev.project_id.as_str()),
    )?;
    Ok((new_rev_id, tm_id))
}

/// Retry translating ONLY ONE selected segment without touching any other segment in the document!
#[allow(clippy::too_many_arguments)]
pub fn retry_review_segment(
    db_path: &Path,
    doc_rev_id: &str,
    seg_id: &str,
    backend_spec: &str,
    worker_exe: &Path,
    glossary: Option<&Glossary>,
    feedback: Option<&str>,
    cancel: &CancelToken,
) -> UtResult<(String, Vec<Warning>)> {
    let mut store = UtStore::open(db_path)?;
    let doc_rev = store
        .get_doc_revision(doc_rev_id)?
        .ok_or_else(|| UtError::Usage(format!("Document revision '{doc_rev_id}' not found")))?;
    let project = revision_project(&store, &doc_rev)?;
    let saved = revision_glossary(&store, &doc_rev)?;
    let glossary = glossary.or(saved.as_ref());
    let saved_langpack = match doc_rev_id.strip_prefix("rev:") {
        Some(job_id_str) => store
            .latest_job_event(job_id_str, "langpack_v1")?
            .map(|raw| langpack::LanguagePack::from_json_str(&raw))
            .transpose()?,
        None => None,
    };
    let saved_catalog_ctx = doc_rev_id
        .strip_prefix("rev:")
        .and_then(|id| load_settings(&store, id).ok().flatten())
        .and_then(|s| s.catalog_context);
    let stored = find_stored_segment(&store, doc_rev_id, seg_id)?;
    let is_catalog = stored.segment.locator.part_path == JSON_CATALOG_PART_PATH;
    let prev = store.load_active_revision(&stored.seg_id)?;

    let cfg = resolve_worker_config(
        worker_exe,
        backend_spec,
        &project.source_locale,
        &project.target_locale,
    )?;
    let mut sup = WorkerSupervisor::spawn_cancellable(&cfg, cancel)?;
    let matched = glossary
        .map(|g| {
            g.match_source(
                &stored.segment.source_plain,
                &project.source_locale,
                &project.target_locale,
            )
        })
        .unwrap_or_default();
    let mut translator_notes = saved_langpack
        .as_ref()
        .and_then(|pack| {
            langpack::retrieve_mtob_context(pack, &stored.segment.source_plain, 1050).ok()
        })
        .map(|pkt| pkt.translator_notes)
        .unwrap_or_default();
    if is_catalog {
        let key_ctx = saved_catalog_ctx
            .as_ref()
            .and_then(|m| m.get_by_pointer(&stored.segment.id));
        translator_notes.push(format_catalog_translator_note(&stored.segment.id, key_ctx));
    }
    let req = TranslationRequest {
        job_id: JobId::new(),
        segment_id: stored.segment.id.clone(),
        source_lang: project.source_locale.clone(),
        target_lang: project.target_locale.clone(),
        source_wire: stored.segment.ir.to_wire_string(),
        matched_terms: matched,
        style: project.style_profile.clone(),
        past_context: vec![],
        fuzzy_examples: vec![],
        retry_feedback: feedback.map(ToString::to_string),
        section_heading: None,
        next_source: None,
        translator_notes,
    };
    let (raw_out, _, _) = sup.translate(
        req,
        PromptConfig {
            template_version: "ut-prompt-v1".into(),
            mode: PromptMode::IndexTranslateInst,
            disable_thinking: true,
        },
        cancel,
    )?;
    let _ = sup.flush_state();
    sup.shutdown();

    let target_ir = stored
        .segment
        .ir
        .parse_wire_output(&raw_out)
        .map_err(|errs| {
            UtError::Usage(format!(
                "Retry output corrupted tags: {}",
                errs.iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("; ")
            ))
        })?;
    if is_catalog {
        let restored = render_catalog_ir(&target_ir);
        let is_complex = ut_formats::is_complex_icu_message(&stored.segment.source_plain);
        verify_placeholder_parity(&stored.segment.source_plain, &restored, is_complex).map_err(
            |reason| {
                UtError::QaThresholdTripped(format!(
                    "PLACEHOLDER_DRIFT at '{}': {reason}",
                    stored.segment.id
                ))
            },
        )?;
    }
    let qa = ut_core::check_segment_qa(
        &stored.segment.ir,
        &target_ir,
        glossary,
        Some(&stored.segment.locator),
        &QaConfig::new(&project.source_locale, &project.target_locale),
    );
    let new_rev_id = format!("rty:{}", JobId::new());
    store.save_segment_revision(
        &new_rev_id,
        &stored.seg_id,
        &target_ir,
        SegmentProvenance::FreshMt,
        prev.as_ref().map(|r| r.seg_rev_id.as_str()),
        &project.style_profile_hash,
        &[],
        &[],
    )?;
    Ok((target_ir.to_wire_string(), qa.warnings))
}

/// Optional separate-layer Invariant-Locked Polish on ONE segment (never silently overwrites base!).
#[allow(clippy::too_many_arguments)]
pub fn polish_review_segment(
    db_path: &Path,
    doc_rev_id: &str,
    seg_id: &str,
    backend_spec: &str,
    worker_exe: &Path,
    glossary: Option<&Glossary>,
    cancel: &CancelToken,
) -> UtResult<(Option<String>, Vec<Warning>)> {
    let mut store = UtStore::open(db_path)?;
    let doc_rev = store
        .get_doc_revision(doc_rev_id)?
        .ok_or_else(|| UtError::Usage(format!("Document revision '{doc_rev_id}' not found")))?;
    let project = revision_project(&store, &doc_rev)?;
    let saved = revision_glossary(&store, &doc_rev)?;
    let glossary = glossary.or(saved.as_ref());
    let stored = find_stored_segment(&store, doc_rev_id, seg_id)?;
    let base_rev: StoredSegmentRevision =
        store.load_active_revision(&stored.seg_id)?.ok_or_else(|| {
            UtError::Usage("Segment has no translated base revision to polish".into())
        })?;

    let cfg = resolve_worker_config(
        worker_exe,
        backend_spec,
        &project.source_locale,
        &project.target_locale,
    )?;
    let mut sup = WorkerSupervisor::spawn_cancellable(&cfg, cancel)?;
    let style = project.style_profile.clone();
    let target_locale = project.target_locale.clone();
    let source_locale = project.source_locale.clone();
    let seg_id_clone = stored.segment.id.clone();

    let result = ut_review::apply_invariant_locked_polish(
        &mut store,
        &stored.seg_id,
        &base_rev,
        &target_locale,
        glossary,
        Some((&stored.segment.source_plain, &source_locale)),
        |wire| {
            let req = TranslationRequest {
                job_id: JobId::new(),
                segment_id: seg_id_clone.clone(),
                source_lang: target_locale.clone(),
                target_lang: target_locale.clone(),
                source_wire: wire.to_string(),
                matched_terms: vec![],
                style: style.clone(),
                past_context: vec![],
                fuzzy_examples: vec![],
                retry_feedback: None,
                section_heading: None,
                next_source: None,
                translator_notes: vec![],
            };
            let (out, _, _) = sup.translate(
                req,
                PromptConfig {
                    template_version: "ut-polish-v1".into(),
                    mode: PromptMode::Polish,
                    disable_thinking: true,
                },
                cancel,
            )?;
            Ok(out)
        },
    );
    let _ = sup.flush_state();
    sup.shutdown();
    result
}

/// Reject an active `PolishedDraft` and cleanly restore its `base_rev_id`.
pub fn reject_polish_segment(db_path: &Path, doc_rev_id: &str, seg_id: &str) -> UtResult<()> {
    let mut store = UtStore::open(db_path)?;
    let stored = find_stored_segment(&store, doc_rev_id, seg_id)?;
    let active = store
        .load_active_revision(&stored.seg_id)?
        .ok_or_else(|| UtError::Usage("No active revision to revert".into()))?;
    if active.provenance != SegmentProvenance::PolishedDraft {
        return Err(UtError::Usage(
            "Only a pending polish can be undone. The saved translation was left unchanged.".into(),
        ));
    }
    let base_id = active
        .base_rev_id
        .ok_or_else(|| UtError::Usage("Active revision has no prior base revision".into()))?;
    store.revert_if_current(&stored.seg_id, &base_id, &active.seg_rev_id)
}

/// Export an entire stored document revision as OASIS XLIFF 2.2.
pub fn export_review_xliff(db_path: &Path, doc_rev_id: &str) -> UtResult<String> {
    let store = UtStore::open(db_path)?;
    let doc_rev = store
        .get_doc_revision(doc_rev_id)?
        .ok_or_else(|| UtError::Usage(format!("Document revision '{doc_rev_id}' not found")))?;
    let project = revision_project(&store, &doc_rev)?;
    let segs = store.load_doc_segments(doc_rev_id)?;
    let mut revs: Vec<(Segment, Option<SegmentIr>, &'static str)> = Vec::with_capacity(segs.len());
    for s in segs {
        let active = store.load_active_revision(&s.seg_id)?;
        let (tgt, state) = match active {
            Some(r) => {
                let st = match r.provenance {
                    SegmentProvenance::HumanApproved | SegmentProvenance::LockedIce => "final",
                    SegmentProvenance::HumanEdited => "reviewed",
                    _ => "translated",
                };
                (Some(r.target_ir), st)
            }
            None => (None, "initial"),
        };
        revs.push((s.segment, tgt, state));
    }
    let refs: Vec<(&Segment, Option<&SegmentIr>, &str)> =
        revs.iter().map(|(s, t, st)| (s, t.as_ref(), *st)).collect();
    Ok(export_xliff_22(
        &doc_rev.source_path,
        &project.source_locale,
        &project.target_locale,
        &refs,
    ))
}

/// Import reviewed targets from an OASIS XLIFF 2.2 file back into an existing document revision.
/// Only `state="final"` with `approve_final = true` enters `HumanApproved` / Project TM;
/// non-final segments are stored strictly as `HumanEdited` (preventing unapproved TM laundering!).
pub fn import_review_xliff(
    db_path: &Path,
    doc_rev_id: &str,
    xliff_xml: &str,
    approve_final: bool,
) -> UtResult<usize> {
    let mut store = UtStore::open(db_path)?;
    let doc_rev = store
        .get_doc_revision(doc_rev_id)?
        .ok_or_else(|| UtError::Usage(format!("Document revision '{doc_rev_id}' not found")))?;
    let project = revision_project(&store, &doc_rev)?;
    let units = import_xliff_22(xliff_xml);
    let mut updated = 0usize;
    for u in units {
        let Some(wire) = u.target_as_wire() else {
            continue;
        };
        let is_final_approved = approve_final && u.state == "final";
        if is_final_approved {
            drop(store);
            approve_review_segment(db_path, doc_rev_id, &u.unit_id, Some(&wire), true)?;
            store = UtStore::open(db_path)?;
            updated += 1;
        } else if let Ok(stored) = find_stored_segment(&store, doc_rev_id, &u.unit_id) {
            let active = store.load_active_revision(&stored.seg_id)?;
            let target_ir = stored.segment.ir.parse_wire_output(&wire).map_err(|errs| {
                let msg = errs
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("; ");
                UtError::Usage(format!(
                    "XLIFF unit '{}' broke inline tags: {msg}",
                    u.unit_id
                ))
            })?;
            let new_rev_id = format!("xlf:{}", JobId::new());
            store.save_segment_revision(
                &new_rev_id,
                &stored.seg_id,
                &target_ir,
                SegmentProvenance::HumanEdited,
                active.as_ref().map(|r| r.seg_rev_id.as_str()),
                &project.style_profile_hash,
                &[],
                &[],
            )?;
            updated += 1;
        }
    }
    Ok(updated)
}

/// Re-emit a clean translated OOXML copy directly from stored SQLite review revisions (ZERO LLM calls!).
pub fn export_reviewed_document(
    db_path: &Path,
    doc_rev_id: &str,
    output_path: &Path,
    collision: CollisionPolicy,
) -> UtResult<PathBuf> {
    Ok(export_reviewed_copy(db_path, doc_rev_id, output_path, collision)?.output_path)
}

fn output_status(inaccessible: usize, warnings: &[Warning]) -> &'static str {
    if inaccessible > 0
        || warnings.iter().any(|w| {
            w.severity == Severity::Blocking
                || matches!(
                    w.code,
                    WarningCode::ImageTextUnhandled
                        | WarningCode::SmartArtSkipped
                        | WarningCode::ChartSkipped
                )
        })
    {
        "partial"
    } else if !warnings.is_empty() {
        "completed_with_warnings"
    } else {
        "completed"
    }
}

#[derive(Debug, Serialize)]
pub struct ReviewedCopy {
    pub output_path: PathBuf,
    pub warnings: Vec<Warning>,
    pub status: &'static str,
    pub skipped: usize,
    pub inaccessible: usize,
    pub missing: usize,
}

/// Rebuild with the original policy and report the warnings for the new bytes.
pub fn export_reviewed_copy(
    db_path: &Path,
    doc_rev_id: &str,
    output_path: &Path,
    collision: CollisionPolicy,
) -> UtResult<ReviewedCopy> {
    let store = UtStore::open(db_path)?;
    let doc_rev = store
        .get_doc_revision(doc_rev_id)?
        .ok_or_else(|| UtError::Usage(format!("Document revision '{doc_rev_id}' not found")))?;
    let project = revision_project(&store, &doc_rev)?;
    let segs = store.load_doc_segments(doc_rev_id)?;
    let saved_settings = doc_rev_id
        .strip_prefix("rev:")
        .and_then(|id| load_settings(&store, id).ok().flatten());
    let is_json_catalog = saved_settings
        .as_ref()
        .is_some_and(|s| is_json_catalog_mode(s.format_mode.as_deref()))
        || segs
            .first()
            .is_some_and(|s| s.segment.locator.part_path == JSON_CATALOG_PART_PATH);
    let mut missing = 0;
    let mut targets = HashMap::with_capacity(segs.len());
    for s in segs {
        if let Some(rev) = store.load_active_revision(&s.seg_id)? {
            let rendered = if is_json_catalog {
                render_catalog_ir(&rev.target_ir)
            } else {
                rev.target_ir.to_wire_string()
            };
            targets.insert(s.segment.id, rendered);
        } else {
            missing += 1;
        }
    }
    let source = Path::new(&doc_rev.source_path);
    if is_json_catalog {
        return json_catalog_job::export_reviewed_json_catalog(
            source,
            &doc_rev.source_sha256,
            &targets,
            saved_settings
                .as_ref()
                .and_then(|s| s.catalog_context.as_ref()),
            output_path,
            collision,
            missing,
        );
    }
    let glossary = revision_glossary(&store, &doc_rev)?;

    let mut translator = StoredRevisionTranslator { targets };
    protect_original(source, output_path)?;
    if ext_lower(source) != ext_lower(output_path) {
        return Err(UtError::Usage(format!(
            "Save the reviewed copy as a .{} file.",
            ext_lower(source)
        )));
    }
    let mut src_file = File::open(source)?;
    if ut_core::sha256_reader(&mut src_file)?.as_str() != doc_rev.source_sha256 {
        return Err(changed_source());
    }
    std::io::Seek::rewind(&mut src_file)?;
    let mut out_cursor = Cursor::new(Vec::new());
    let mut export_policy = saved_settings.map_or_else(OoxmlPolicy::default, |s| s.ooxml_policy);
    export_policy.skip_blocking_qa = true;
    let (_, result) = translate_stream(
        src_file,
        &mut out_cursor,
        &project.source_locale,
        &project.target_locale,
        &export_policy,
        glossary.as_ref(),
        &mut translator,
    )?;

    // Also catch replacement or edits during XML processing, before publication.
    check_source(source, &doc_rev.source_sha256)?;
    let job_id = JobId::new();
    let staged = StagedOutput::write_bytes(output_path, &job_id, &out_cursor.into_inner())?;
    let output_path = commit_staged_file(&staged.staged_path, output_path, collision)?;
    Ok(ReviewedCopy {
        output_path,
        status: output_status(result.inaccessible + missing, &result.warnings),
        warnings: result.warnings,
        skipped: result.skipped,
        inaccessible: result.inaccessible,
        missing,
    })
}

/// Transcribe an audio clip directly into source `.ut-transcript.json`, SRT, or WebVTT (without translating).
pub fn transcribe_audio_file(
    input_path: &Path,
    output_path: &Path,
    source_lang: &str,
    asr_spec: &str,
    allow_ffmpeg: bool,
) -> UtResult<(ut_audio::Transcript, PathBuf)> {
    let transcript = speech::recognize(
        input_path,
        source_lang,
        asr_spec,
        allow_ffmpeg,
        &CancelToken::new(),
    )?;
    let out_name = output_path.to_string_lossy().to_ascii_lowercase();
    let rendered = if out_name.ends_with(".ut-transcript.json") || out_name.ends_with(".json") {
        captions::encode(&transcript)?
    } else {
        captions::original(
            &transcript,
            SubtitleMode::ResegmentTurns,
            &ext_lower(output_path),
        )?
        .0
        .into_bytes()
    };
    let job_id = JobId::new();
    let staged = StagedOutput::write_bytes(output_path, &job_id, &rendered)?;
    let final_path = commit_staged_file(&staged.staged_path, output_path, CollisionPolicy::Fail)?;
    Ok((transcript, final_path))
}

fn build_asr_backend(spec: &str) -> UtResult<Box<dyn AsrBackend>> {
    if spec == "fake" {
        return Ok(Box::new(FakeAsrBackend::new(vec![
            "Welcome to Universal Translator local audio transcription.".into(),
            "All timestamps and silences remain completely intact.".into(),
        ])));
    }
    if let Some(model_path) = spec.strip_prefix("whisper-cli:") {
        return Ok(Box::new(WhisperCppCliBackend::new(PathBuf::from(
            model_path,
        ))?));
    }
    Err(UtError::ModelNotInstalled(format!(
        "Unknown ASR backend '{spec}'. Use 'parakeet', 'fake' or 'whisper-cli:<model.bin>'."
    )))
}

fn ext_lower(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn collect_redacted_discourse_warnings(
    store: &UtStore,
    doc_rev_id: &str,
    opts: &TranslateJobOptions,
) -> UtResult<Vec<Warning>> {
    let segs = store.load_doc_segments(doc_rev_id)?;
    let mut pairs: Vec<(usize, String, String)> = Vec::new();
    for (idx, seg) in segs.iter().enumerate() {
        if let Some(rev) = store.load_active_revision(&seg.seg_id)?
            && !rev.target_plain.trim().is_empty()
        {
            pairs.push((idx, seg.segment.source_plain.clone(), rev.target_plain));
        }
    }
    if pairs.is_empty() {
        return Ok(Vec::new());
    }

    let pref_pred = format!(
        "preferred_{}",
        ut_core::glossary::primary_lang(&opts.target_lang).to_ascii_lowercase()
    );
    let tkg_edges = store
        .query_tkg_active(&format!("project:{}", opts.project_id), "", None, None, 64)
        .unwrap_or_default();
    let seeded_owned: Vec<(String, String)> = tkg_edges
        .into_iter()
        .filter(|e| {
            e.predicate == "preferred"
                || e.predicate == "preferred_term"
                || e.predicate == pref_pred
        })
        .map(|e| (e.subject_name, e.object_text))
        .collect();
    let seeded_refs: Vec<(&str, &str)> = seeded_owned
        .iter()
        .map(|(s, t)| (s.as_str(), t.as_str()))
        .collect();
    let pair_refs: Vec<(&str, &str)> = pairs
        .iter()
        .map(|(_, s, t)| (s.as_str(), t.as_str()))
        .collect();
    let raw = crate::repair::check_discourse_coherence(
        &pair_refs,
        &opts.source_lang,
        &opts.target_lang,
        &seeded_refs,
    );

    let mut seen_seg = HashSet::new();
    let mut out = Vec::new();
    for dw in raw {
        let orig_idx = pairs
            .get(dw.segment_index)
            .map_or(dw.segment_index, |p| p.0);
        if !seen_seg.insert(orig_idx) {
            continue;
        }
        let loc = segs.get(orig_idx).map(|s| s.segment.locator.clone());
        out.push(Warning {
            code: WarningCode::GlossaryMissing,
            severity: Severity::Warning,
            locator: loc,
            message: format!(
                "Cross-segment discourse terminology inconsistency near segment #{} (check approved TKG terms or recurring names).",
                orig_idx + 1
            ),
            detail: None,
        });
        if out.len() >= 8 {
            break;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod bounded_io_tests {
    use super::*;

    #[test]
    fn bounded_reader_and_inspect_refuse_directories_and_oversized_text() {
        let dir = std::env::temp_dir().join(format!("ut-bounded-{}", JobId::new()));
        fs::create_dir_all(&dir).expect("mkdir");
        let dir_txt = dir.join("subdir.txt");
        fs::create_dir_all(&dir_txt).expect("mkdir txt");

        let err_dir = inspect_file(&dir_txt, &OoxmlPolicy::default());
        assert!(matches!(
            err_dir,
            Err(UtError::UnsupportedInput { ref code, .. }) if code == "FILE_NOT_REGULAR"
        ));

        let big_file = dir.join("huge.txt");
        fs::write(&big_file, vec![b'a'; 128]).expect("write sample");
        assert!(matches!(
            read_bounded_utf8(&big_file, 64, "Test text"),
            Err(UtError::SecurityRefusal { ref code, .. }) if code == "INPUT_FILE_TOO_LARGE"
        ));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn redacted_discourse_warnings_never_leak_raw_tkg_or_prose() {
        let mut store = UtStore::open_in_memory().expect("mem");
        store
            .assert_tkg_edge(&ut_store::TkgAssertion {
                scope: "project:rail".into(),
                entity_type: "term".into(),
                subject_name: "Quarterly".into(),
                predicate: "preferred_de".into(),
                object_text: "Quartals".into(),
                valid_from: Some(0),
                provenance: "user_approved".into(),
                approval_state: "approved".into(),
                confidence: 1.0,
                supersede_existing: true,
            })
            .expect("tkg");
        let doc_bytes = ut_ooxml::fixtures::synthetic_rich_docx();
        let doc_hash = sha256_bytes(&doc_bytes);
        let segs =
            extract_segments_stream(std::io::Cursor::new(&doc_bytes), &OoxmlPolicy::default())
                .expect("extract")
                .1;
        store
            .save_doc_revision("rev:test", "rail", "doc.docx", &doc_hash, None, &segs)
            .expect("save rev");
        let mut any_target_term = false;
        for s in &segs {
            let db_id = format!("rev:test::{}", s.id);
            if s.source_plain.to_ascii_lowercase().contains("quarterly") {
                any_target_term = true;
            }
            let tgt = SegmentIr::plain("Wrong translation");
            store
                .save_segment_revision(
                    &format!("sr:{}", JobId::new()),
                    &db_id,
                    &tgt,
                    SegmentProvenance::FreshMt,
                    None,
                    "sh",
                    &[],
                    &[],
                )
                .expect("save seg");
        }
        assert!(any_target_term);
        let opts = TranslateJobOptions {
            input_path: PathBuf::from("doc.docx"),
            output_path: None,
            source_lang: "en".into(),
            target_lang: "de".into(),
            backend_spec: "fake".into(),
            asr_spec: "fake".into(),
            worker_exe: PathBuf::from("translator"),
            project_id: "rail".into(),
            db_path: None,
            glossary: None,
            style: StyleProfile::default_for("de"),
            collision: CollisionPolicy::Fail,
            allow_ffmpeg: false,
            subtitle_mode: SubtitleMode::PreserveCues,
            bilingual_subtitles: false,
            ooxml_policy: OoxmlPolicy::default(),
            write_receipt_file: false,
            revise_from_doc_rev_id: None,
            concurrency: 1,
            format_mode: None,
            catalog_context: None,
        };
        let warns = collect_redacted_discourse_warnings(&store, "rev:test", &opts).expect("warns");
        assert!(!warns.is_empty());
        for w in &warns {
            assert!(!w.message.contains("Quarterly"));
            assert!(!w.message.contains("Quartals"));
            assert!(!w.message.contains("Wrong translation"));
        }
    }

    #[test]
    fn llama_server_detection_and_end_of_job_digest_checks_work() {
        let dir = std::env::temp_dir().join(format!("ut-pack-srv-{}", JobId::new()));
        fs::create_dir_all(&dir).expect("mkdir");
        let bin_name = if cfg!(windows) {
            "llama-server.exe"
        } else {
            "llama-server"
        };
        let bin_path = dir.join(bin_name);
        fs::write(&bin_path, b"stub").expect("write bin");

        assert!(llama_server_available_from(
            None,
            Some(bin_path.to_str().expect("p")),
            None
        ));
        assert!(!llama_server_available_from(
            Some("1"),
            Some(bin_path.to_str().expect("p")),
            None
        ));
        assert!(!llama_server_available_from(
            Some("true"),
            None,
            Some(dir.as_os_str())
        ));
        assert!(llama_server_available_from(
            None,
            None,
            Some(dir.as_os_str())
        ));
        assert!(!llama_server_available_from(
            None,
            Some(dir.join("missing-server").to_str().expect("m")),
            None
        ));

        let gguf = dir.join("model.gguf");
        fs::write(&gguf, b"weights-v1").expect("write gguf");
        let digest = sha256_file(&gguf).expect("sha").0;
        let spec = format!("llama-server-gguf:{}", gguf.display());
        assert!(verify_expected_model_digest(Some(&digest), &spec).is_ok());

        // Simulate in-place file replacement during job -> end-of-job digest check MUST refuse
        fs::write(&gguf, b"weights-tampered").expect("tamper");
        let err = verify_expected_model_digest(Some(&digest), &spec).expect_err("tamper");
        assert!(matches!(
            err,
            UtError::SecurityRefusal { ref code, .. } if code == "MODEL_DIGEST_MISMATCH"
        ));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn translate_file_with_langpack_rejects_bad_pack_and_persists_langpack_v1_event() {
        let dir = std::env::temp_dir().join(format!("ut-langpack-persist-{}", JobId::new()));
        fs::create_dir_all(&dir).expect("mkdir");
        let input = dir.join("sample.txt");
        fs::write(&input, "lumakad siya").expect("write input");
        let missing_pack = dir.join("missing.pack.json");

        let opts = TranslateJobOptions {
            input_path: input.clone(),
            output_path: Some(dir.join("out.txt")),
            source_lang: "tl".into(),
            target_lang: "en".into(),
            backend_spec: "fake".into(),
            asr_spec: "fake".into(),
            worker_exe: TranslateJobOptions::default_worker_exe(),
            project_id: "tl-proj".into(),
            db_path: Some(dir.join("jobs.utdb")),
            glossary: None,
            style: StyleProfile::default_for("en"),
            collision: CollisionPolicy::Fail,
            allow_ffmpeg: false,
            bilingual_subtitles: false,
            subtitle_mode: SubtitleMode::PreserveCues,
            write_receipt_file: false,
            ooxml_policy: OoxmlPolicy::default(),
            revise_from_doc_rev_id: None,
            concurrency: 1,
            format_mode: None,
            catalog_context: None,
        };
        assert!(
            translate_file_with_langpack(&opts, Some(&missing_pack), &CancelToken::new()).is_err()
        );

        let pack = langpack::LanguagePack {
            schema_version: 1,
            iso_tag: "tl".into(),
            target_iso_tag: Some("en".into()),
            name: "Tagalog".into(),
            typology: langpack::TypologyProfile {
                word_order: langpack::WordOrder::Vso,
                alignment: langpack::Alignment::SymmetricalVoice,
                evidentiality: langpack::Evidentiality::None,
                clusivity: langpack::Clusivity::FirstPersonPlural,
                notes: vec![
                    "Actor-voice infix -um- inserts after the initial consonant onset while maintaining VSO constituent order across declarative clauses and preserves clusivity distinctions.".into(),
                ],
            },
            morphology_rules: vec![crate::morphology_fst::MorphRule::infix(
                "tl-um",
                "um",
                crate::morphology_fst::InfixAnchor::AfterInitialOnset,
                "AV.PRF",
            )],
            lexicon: vec![langpack::LexiconEntry {
                headword: "lakad".into(),
                pos: Some("V".into()),
                leipzig_gloss: "walk".into(),
                target_equivalents: vec!["walk".into(), "walked".into()],
                paradigm_class: None,
                source_anchor: langpack::SourceAnchor {
                    source_id: "tl-gram".into(),
                    page: Some(42),
                    ..Default::default()
                },
            }],
            parallel_examples: vec![],
        };
        let pack_json = pack.to_json_pretty().expect("json");
        let pack_path = dir.join("tl.pack.json");
        fs::write(&pack_path, &pack_json).expect("write pack");

        let loaded = langpack::load_language_pack_file(&pack_path).expect("load");
        let pkt =
            langpack::retrieve_mtob_context(&loaded, &plain_for_mtob("<g1>lumakad</g1>"), 1050)
                .expect("ctx");
        assert!(pkt.translator_notes[0].chars().count() > 200);
        assert!(pkt.translator_notes.iter().any(|n| n.contains("lakad")));

        let mut store = UtStore::open_in_memory().expect("mem store");
        let jid = JobId::new();
        store
            .ensure_project(
                "tl-proj",
                "tl-proj",
                "tl",
                "en",
                &StyleProfile::default_for("en"),
            )
            .expect("proj");
        store
            .create_job(
                &jid,
                "tl-proj",
                "file_translate",
                &input.display().to_string(),
                &sha256_bytes(b"lumakad siya"),
                None,
                "tl",
                "en",
                "fake",
            )
            .expect("job");
        store
            .append_job_event(
                &jid,
                "langpack_v1",
                &serde_json::to_value(&loaded).expect("val"),
            )
            .expect("append");
        let restored = store
            .latest_job_event(jid.as_str(), "langpack_v1")
            .expect("load")
            .map(|s| langpack::LanguagePack::from_json_str(&s).expect("parse"))
            .expect("some");
        assert_eq!(restored, loaded);

        // Verify strict monotonic langpack repair candidate selection & false-PolarityShift filtering
        let neg_pack = langpack::LanguagePack {
            schema_version: 1,
            iso_tag: "qaa".into(),
            target_iso_tag: Some("en".into()),
            name: "Koro-Synth".into(),
            typology: langpack::TypologyProfile {
                word_order: langpack::WordOrder::Sov,
                alignment: langpack::Alignment::ErgativeAbsolutive,
                evidentiality: langpack::Evidentiality::None,
                clusivity: langpack::Clusivity::None,
                notes: vec!["Suffix -ti marks negation.".into()],
            },
            morphology_rules: vec![crate::morphology_fst::MorphRule::suffix(
                "qaa-neg", "ti", "NEG",
            )],
            lexicon: vec![
                langpack::LexiconEntry {
                    headword: "kalo".into(),
                    pos: Some("N".into()),
                    leipzig_gloss: "boat".into(),
                    target_equivalents: vec!["boat".into()],
                    paradigm_class: None,
                    source_anchor: langpack::SourceAnchor {
                        source_id: "koro-gram".into(),
                        ..Default::default()
                    },
                },
                langpack::LexiconEntry {
                    headword: "mepi".into(),
                    pos: Some("N".into()),
                    leipzig_gloss: "harbor".into(),
                    target_equivalents: vec!["harbor".into()],
                    paradigm_class: None,
                    source_anchor: langpack::SourceAnchor {
                        source_id: "koro-gram".into(),
                        ..Default::default()
                    },
                },
            ],
            parallel_examples: vec![],
        };
        let qa_cfg = QaConfig::new("qaa", "en");
        let (acc0, warns0) = evaluate_wire_segment(
            "kaloti mepi",
            "The boat at the harbor.",
            ut_core::Locator::default(),
            &qa_cfg,
            None,
            false,
        );
        let audit0 =
            langpack::verify_against_langpack(&neg_pack, "kaloti mepi", "The boat at the harbor.")
                .expect("audit0");
        let (acc1, mut warns1) = evaluate_wire_segment(
            "kaloti mepi",
            "The boat did not dock at the harbor.",
            ut_core::Locator::default(),
            &qa_cfg,
            None,
            false,
        );
        let audit1 = langpack::verify_against_langpack(
            &neg_pack,
            "kaloti mepi",
            "The boat did not dock at the harbor.",
        )
        .expect("audit1");
        filter_langpack_polarity_warnings(&neg_pack, "kaloti mepi", "qaa", &audit1, &mut warns1);
        assert!(warns1.is_empty());
        assert!(is_better_repair_candidate(
            acc0,
            &warns0,
            Some(&audit0),
            acc1,
            &warns1,
            Some(&audit1),
        ));

        // Regressive candidate adding a QA error or dropping lexicon coverage must be rejected
        let (acc_bad, warns_bad) = evaluate_wire_segment(
            "kaloti mepi",
            "The vessel did not float 999.",
            ut_core::Locator::default(),
            &qa_cfg,
            None,
            false,
        );
        let audit_bad = langpack::verify_against_langpack(
            &neg_pack,
            "kaloti mepi",
            "The vessel did not float 999.",
        )
        .expect("audit_bad");
        assert!(!is_better_repair_candidate(
            acc0,
            &warns0,
            Some(&audit0),
            acc_bad,
            &warns_bad,
            Some(&audit_bad),
        ));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn verified_scaffold_fallback_rescues_failed_leakage_without_overriding_passing_or_markup() {
        let mut pack = langpack::LanguagePack {
            schema_version: 1,
            iso_tag: "qaa".into(),
            target_iso_tag: Some("en".into()),
            name: "Koro-Synth".into(),
            typology: langpack::TypologyProfile {
                word_order: langpack::WordOrder::Sov,
                alignment: langpack::Alignment::ErgativeAbsolutive,
                evidentiality: langpack::Evidentiality::None,
                clusivity: langpack::Clusivity::None,
                notes: vec!["Suffix -ti marks negation and -ra marks plural.".into()],
            },
            morphology_rules: vec![
                crate::morphology_fst::MorphRule::suffix("qaa-pl", "ra", "PL"),
                crate::morphology_fst::MorphRule::suffix("qaa-neg", "ti", "NEG"),
            ],
            lexicon: vec![
                langpack::LexiconEntry {
                    headword: "kalo".into(),
                    pos: Some("N".into()),
                    leipzig_gloss: "boat".into(),
                    target_equivalents: vec!["boat".into()],
                    paradigm_class: None,
                    source_anchor: langpack::SourceAnchor {
                        source_id: "koro-gram".into(),
                        ..Default::default()
                    },
                },
                langpack::LexiconEntry {
                    headword: "mepi".into(),
                    pos: Some("N".into()),
                    leipzig_gloss: "harbor".into(),
                    target_equivalents: vec!["harbor".into()],
                    paradigm_class: None,
                    source_anchor: langpack::SourceAnchor {
                        source_id: "koro-gram".into(),
                        ..Default::default()
                    },
                },
                langpack::LexiconEntry {
                    headword: "tano".into(),
                    pos: Some("V".into()),
                    leipzig_gloss: "carry".into(),
                    target_equivalents: vec!["carry".into()],
                    paradigm_class: None,
                    source_anchor: langpack::SourceAnchor {
                        source_id: "koro-gram".into(),
                        ..Default::default()
                    },
                },
                langpack::LexiconEntry {
                    headword: "pira".into(),
                    pos: Some("N".into()),
                    leipzig_gloss: "oar".into(),
                    target_equivalents: vec!["oar".into()],
                    paradigm_class: None,
                    source_anchor: langpack::SourceAnchor {
                        source_id: "koro-gram".into(),
                        ..Default::default()
                    },
                },
            ],
            parallel_examples: vec![],
        };
        let qa_cfg = QaConfig::new("qaa", "en");
        let loc = ut_core::Locator::default();
        let src = "kalora mepi pirara tanoti.";

        // 1. Passing neural candidate must NEVER be overridden.
        let good_neural = "The boats do not carry the oars to the harbor.";
        let (acc_good, warns_good) =
            evaluate_wire_segment(src, good_neural, loc.clone(), &qa_cfg, None, false);
        let audit_good =
            langpack::verify_against_langpack(&pack, src, good_neural).expect("audit_good");
        assert!(audit_good.passed);
        assert!(
            try_verified_scaffold_fallback(
                &pack,
                src,
                src,
                &loc,
                &qa_cfg,
                None,
                false,
                acc_good,
                &warns_good,
                &audit_good,
            )
            .is_none()
        );

        // 2. Failed neural candidate leaking Leipzig tags ('oar-PL') or dropping NEG is rescued.
        let bad_neural = "The boats carry the oar-PL to the harbor.";
        let (acc_bad, warns_bad) =
            evaluate_wire_segment(src, bad_neural, loc.clone(), &qa_cfg, None, false);
        let audit_bad =
            langpack::verify_against_langpack(&pack, src, bad_neural).expect("audit_bad");
        assert!(!audit_bad.passed);
        let (rescued, sc_acc, sc_warns, sc_audit) = try_verified_scaffold_fallback(
            &pack, src, src, &loc, &qa_cfg, None, false, acc_bad, &warns_bad, &audit_bad,
        )
        .expect("rescued");
        assert!(sc_acc);
        assert!(sc_warns.is_empty());
        assert!(sc_audit.passed);
        assert!(rescued.ends_with('.'));
        assert!(rescued.chars().next().is_some_and(char::is_uppercase));
        assert!(!rescued.contains("-PL") && !rescued.contains("NEG"));

        // 3. Segments with inline markup (<g1>) never bypass tag reconstruction via plain fallback.
        let wire_markup = "<g1>kalora</g1> mepi pirara tanoti.";
        assert!(
            try_verified_scaffold_fallback(
                &pack,
                wire_markup,
                src,
                &loc,
                &qa_cfg,
                None,
                false,
                acc_bad,
                &warns_bad,
                &audit_bad,
            )
            .is_none()
        );

        // 4. Verbless nominal fragments without a resolved predicate never invoke fallback.
        let frag_src = "kaloti mepi.";
        let frag_bad = "The boat at the harbor.";
        let (acc_frag, warns_frag) =
            evaluate_wire_segment(frag_src, frag_bad, loc.clone(), &qa_cfg, None, false);
        let audit_frag =
            langpack::verify_against_langpack(&pack, frag_src, frag_bad).expect("audit_frag");
        assert!(!audit_frag.passed);
        assert!(
            try_verified_scaffold_fallback(
                &pack,
                frag_src,
                frag_src,
                &loc,
                &qa_cfg,
                None,
                false,
                acc_frag,
                &warns_frag,
                &audit_frag,
            )
            .is_none()
        );

        // 5. Segments with unknown stems (< 100% coverage) never invoke fallback.
        pack.lexicon.pop();
        let audit_partial =
            langpack::verify_against_langpack(&pack, src, bad_neural).expect("audit_partial");
        assert!(
            try_verified_scaffold_fallback(
                &pack,
                src,
                src,
                &loc,
                &qa_cfg,
                None,
                false,
                acc_bad,
                &warns_bad,
                &audit_partial,
            )
            .is_none()
        );
    }
}
