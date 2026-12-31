//! Thin, panic-safe C-ABI facade over `ut-engine` (ready for SwiftUI macOS/iOS,
//! WinUI 3 NativeAOT Windows, GTK4 Linux, and Jetpack Compose Android).
//!
//! Every string-returning function returns a heap-allocated UTF-8 JSON C string
//! freed via `ut_free_string`, guaranteeing zero panic unwinding across the FFI boundary.

use std::ffi::{CStr, CString, c_char};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::Deserialize;
use ut_core::{CancelToken, CollisionPolicy, Glossary, StyleProfile};
use ut_engine::{SubtitleMode, TranslateJobOptions};
use ut_ooxml::OoxmlPolicy;
use ut_store::UtStore;

static CONFIGURED_WORKER_EXE: OnceLock<PathBuf> = OnceLock::new();

/// C-ABI contract version for runtime capability negotiation.
pub const UT_ABI_VERSION: u32 = 1;

/// Opaque cancellation token handle for native UI Cancel buttons across threads.
pub struct UtCancelHandle {
    token: CancelToken,
}

/// Return integer C-ABI version (`UT_ABI_VERSION`) for host runtime compatibility checks.
#[unsafe(no_mangle)]
pub extern "C" fn ut_abi_version() -> u32 {
    UT_ABI_VERSION
}

/// Return version & ABI metadata JSON.
#[unsafe(no_mangle)]
pub extern "C" fn ut_version_json() -> *mut c_char {
    let result = std::panic::catch_unwind(|| {
        serde_json::json!({
            "schema_version": ut_core::SCHEMA_VERSION,
            "abi_version": UT_ABI_VERSION,
            "crate_version": env!("CARGO_PKG_VERSION"),
            "network_egress": "denied"
        })
        .to_string()
    });
    into_c_string(
        result.unwrap_or_else(|_| error_json("PANIC", "internal panic caught at FFI boundary")),
    )
}

/// Pin the isolated worker executable path once at native host startup.
/// Once configured, per-request `worker_exe` overrides in `ut_translate_file_json` are refused.
///
/// # Safety
/// `path_utf8` must be a valid null-terminated UTF-8 C string pointing to an existing regular executable file.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ut_configure_worker_exe(path_utf8: *const c_char) -> *mut c_char {
    let result = std::panic::catch_unwind(|| {
        let Some(raw) = read_c_str(path_utf8) else {
            return error_json("USAGE", "null or invalid UTF-8 worker_exe path");
        };
        let canon = match validate_worker_exe_path(&raw) {
            Ok(p) => p,
            Err((code, msg)) => return error_json(&code, &msg),
        };
        if let Some(existing) = CONFIGURED_WORKER_EXE.get() {
            if existing != &canon {
                return error_json(
                    "ALREADY_CONFIGURED",
                    "worker_exe was already pinned by host startup and cannot be rebound",
                );
            }
            return serde_json::json!({
                "ok": true,
                "worker_exe": existing.display().to_string()
            })
            .to_string();
        }
        let active = CONFIGURED_WORKER_EXE.get_or_init(|| canon.clone());
        if active != &canon {
            return error_json(
                "ALREADY_CONFIGURED",
                "Worker was pinned concurrently by another host call.",
            );
        }
        serde_json::json!({
            "ok": true,
            "worker_exe": active.display().to_string()
        })
        .to_string()
    });
    into_c_string(
        result.unwrap_or_else(|_| error_json("PANIC", "internal panic caught at FFI boundary")),
    )
}

/// Allocate a thread-safe cancellation token handle (free with `ut_cancel_token_free`).
#[unsafe(no_mangle)]
pub extern "C" fn ut_cancel_token_new() -> *mut UtCancelHandle {
    Box::into_raw(Box::new(UtCancelHandle {
        token: CancelToken::new(),
    }))
}

/// Signal cancellation on an active handle (safe to call from UI thread while worker translates).
///
/// # Safety
/// `handle` must be null or a valid pointer from `ut_cancel_token_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ut_cancel_token_cancel(handle: *const UtCancelHandle) {
    if !handle.is_null() {
        // SAFETY: `handle` is a valid non-null pointer owned by the caller until `ut_cancel_token_free`.
        unsafe {
            (*handle).token.cancel();
        }
    }
}

/// Free a cancellation token handle returned by `ut_cancel_token_new`.
///
/// # Safety
/// `handle` must be null or a valid pointer from `ut_cancel_token_new` not previously freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ut_cancel_token_free(handle: *mut UtCancelHandle) {
    if !handle.is_null() {
        // SAFETY: pointer originated from `Box::into_raw` in `ut_cancel_token_new`.
        unsafe {
            let _ = Box::from_raw(handle);
        }
    }
}

/// Inspect local device capabilities (OS, CPU, RAM, local runtimes, CAS packs, formats) with zero egress.
#[unsafe(no_mangle)]
pub extern "C" fn ut_doctor_json(verify_models: i32) -> *mut c_char {
    let result = std::panic::catch_unwind(|| match ut_engine::run_doctor(verify_models != 0) {
        Ok(report) => serde_json::to_string(&report)
            .unwrap_or_else(|e| error_json("SERIALIZE", &e.to_string())),
        Err(e) => error_json(&format!("EXIT_{}", e.exit_code()), &e.to_string()),
    });
    into_c_string(
        result.unwrap_or_else(|_| error_json("PANIC", "internal panic caught at FFI boundary")),
    )
}

/// Detect dominant language of a UTF-8 text string locally (zero network/model).
///
/// # Safety
/// `text_utf8` must be a valid null-terminated UTF-8 C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ut_detect_language_json(text_utf8: *const c_char) -> *mut c_char {
    let result = std::panic::catch_unwind(|| {
        let Some(text) = read_c_str(text_utf8) else {
            return error_json("USAGE", "null or invalid UTF-8 text");
        };
        let det = ut_core::identify_text(&text);
        serde_json::to_string(&det).unwrap_or_else(|e| error_json("SERIALIZE", &e.to_string()))
    });
    into_c_string(
        result.unwrap_or_else(|_| error_json("PANIC", "internal panic caught at FFI boundary")),
    )
}

/// Inspect a document/audio file and return JSON `InspectReport` or `{"error": ...}`.
///
/// # Safety
/// `path_utf8` must be a valid null-terminated UTF-8 C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ut_inspect_file_json(path_utf8: *const c_char) -> *mut c_char {
    let result = std::panic::catch_unwind(|| {
        let Some(path) = read_c_str(path_utf8) else {
            return error_json("USAGE", "null or invalid UTF-8 path");
        };
        match ut_engine::inspect_file(Path::new(&path), &OoxmlPolicy::default()) {
            Ok(report) => serde_json::to_string(&report)
                .unwrap_or_else(|e| error_json("SERIALIZE", &e.to_string())),
            Err(e) => error_json(&format!("EXIT_{}", e.exit_code()), &e.to_string()),
        }
    });
    into_c_string(
        result.unwrap_or_else(|_| error_json("PANIC", "internal panic caught at FFI boundary")),
    )
}

/// Translate plain text locally and return JSON `{"translation": ..., "warnings": ..., "model": ...}`.
///
/// # Safety
/// All pointer arguments must be valid null-terminated UTF-8 C strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ut_translate_text_json(
    text_utf8: *const c_char,
    source_lang_utf8: *const c_char,
    target_lang_utf8: *const c_char,
    backend_spec_utf8: *const c_char,
) -> *mut c_char {
    let result = std::panic::catch_unwind(|| {
        let (Some(text), Some(src), Some(tgt), Some(backend)) = (
            read_c_str(text_utf8),
            read_c_str(source_lang_utf8),
            read_c_str(target_lang_utf8),
            read_c_str(backend_spec_utf8),
        ) else {
            return error_json("USAGE", "null or invalid UTF-8 argument");
        };
        if let Err(e) = ut_core::validate_lang_code(&src, true) {
            return error_json("USAGE", &e.to_string());
        }
        if let Err(e) = ut_core::validate_lang_code(&tgt, false) {
            return error_json("USAGE", &e.to_string());
        }
        let worker = match resolve_ffi_worker_exe(None) {
            Ok(p) => p,
            Err((code, msg)) => return error_json(&code, &msg),
        };
        let style = StyleProfile::default_for(&tgt);
        match ut_engine::translate_text(
            &text,
            &src,
            &tgt,
            &backend,
            &worker,
            None,
            &style,
            &CancelToken::new(),
        ) {
            Ok((translation, warnings, model)) => serde_json::json!({
                "schema_version": ut_core::SCHEMA_VERSION,
                "translation": translation,
                "warnings": warnings,
                "model": model
            })
            .to_string(),
            Err(e) => error_json(&format!("EXIT_{}", e.exit_code()), &e.to_string()),
        }
    });
    into_c_string(
        result.unwrap_or_else(|_| error_json("PANIC", "internal panic caught at FFI boundary")),
    )
}

#[derive(Debug, Deserialize)]
struct FfiTranslateFileRequest {
    input_path: String,
    output_path: Option<String>,
    #[serde(default = "default_auto")]
    source_lang: String,
    target_lang: String,
    #[serde(default = "default_fake")]
    backend_spec: String,
    #[serde(default = "default_fake")]
    asr_spec: String,
    worker_exe: Option<String>,
    #[serde(default = "default_project")]
    project_id: String,
    db_path: Option<String>,
    glossary_path: Option<String>,
    #[serde(default)]
    collision: Option<String>,
    #[serde(default)]
    allow_ffmpeg: bool,
    #[serde(default)]
    bilingual_subtitles: bool,
    #[serde(default)]
    subtitle_mode: Option<String>,
    #[serde(default)]
    write_receipt_file: bool,
    #[serde(default)]
    formality: Option<String>,
    #[serde(default)]
    style_instructions: Option<String>,
    #[serde(default)]
    mirror_vml_fallback: bool,
    revise_from_doc_rev_id: Option<String>,
}

fn default_auto() -> String {
    "auto".into()
}
fn default_fake() -> String {
    "fake".into()
}
fn default_project() -> String {
    "ffi".into()
}

const MAX_GLOSSARY_BYTES: u64 = 4 * 1024 * 1024;

fn read_bounded_glossary(path: &str) -> Result<String, (String, String)> {
    use std::io::Read;
    let map_io = |e: std::io::Error| {
        (
            "USAGE".into(),
            format!("failed to read glossary_path '{path}': {e}"),
        )
    };
    if !std::fs::metadata(path).map_err(map_io)?.is_file() {
        return Err((
            "USAGE".into(),
            format!("glossary_path '{path}' must be a regular file"),
        ));
    }
    let file = std::fs::File::open(path).map_err(map_io)?;
    if !file.metadata().map_err(map_io)?.is_file() {
        return Err((
            "USAGE".into(),
            format!("glossary_path '{path}' must be a regular file"),
        ));
    }
    let mut bytes = Vec::new();
    file.take(MAX_GLOSSARY_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| {
            (
                "USAGE".into(),
                format!("failed to read glossary_path '{path}': {e}"),
            )
        })?;
    if bytes.len() as u64 > MAX_GLOSSARY_BYTES {
        return Err((
            "INPUT_FILE_TOO_LARGE".into(),
            "glossary_path exceeded 4 MiB limit".into(),
        ));
    }
    String::from_utf8(bytes).map_err(|_| {
        (
            "USAGE".into(),
            format!("glossary_path '{path}' must be valid UTF-8"),
        )
    })
}

/// Translate a local file using a UTF-8 JSON request payload and optional cancellation handle.
///
/// # Safety
/// `request_json_utf8` must be a valid null-terminated UTF-8 C string; `cancel_handle` may be null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ut_translate_file_json(
    request_json_utf8: *const c_char,
    cancel_handle: *const UtCancelHandle,
) -> *mut c_char {
    let result = std::panic::catch_unwind(|| {
        let Some(raw_req) = read_c_str(request_json_utf8) else {
            return error_json("USAGE", "null or invalid UTF-8 request JSON");
        };
        let req: FfiTranslateFileRequest = match serde_json::from_str(&raw_req) {
            Ok(r) => r,
            Err(e) => return error_json("USAGE", &format!("invalid request JSON: {e}")),
        };
        if let Err(e) = ut_core::validate_lang_code(&req.source_lang, true) {
            return error_json("USAGE", &e.to_string());
        }
        if let Err(e) = ut_core::validate_lang_code(&req.target_lang, false) {
            return error_json("USAGE", &e.to_string());
        }
        let worker_exe = match resolve_ffi_worker_exe(req.worker_exe.as_deref()) {
            Ok(p) => p,
            Err((code, msg)) => return error_json(&code, &msg),
        };
        let collision = match req.collision.as_deref() {
            Some("next-available") => CollisionPolicy::NextAvailable,
            Some("overwrite") => CollisionPolicy::Overwrite,
            None | Some("fail") => CollisionPolicy::Fail,
            Some(_) => {
                return error_json(
                    "USAGE",
                    "Expected collision fail, next-available or overwrite.",
                );
            }
        };
        let glossary = match req.glossary_path.as_deref() {
            Some(gp) if !gp.trim().is_empty() => {
                let raw = match read_bounded_glossary(gp) {
                    Ok(s) => s,
                    Err((code, msg)) => return error_json(&code, &msg),
                };
                if raw.contains("<tbx") {
                    Some(Glossary::from_tbx(gp, &raw))
                } else {
                    Some(Glossary::from_delimited(
                        gp,
                        &raw,
                        &req.source_lang,
                        &req.target_lang,
                    ))
                }
            }
            _ => None,
        };
        let cancel = if cancel_handle.is_null() {
            CancelToken::new()
        } else {
            // SAFETY: caller guarantees `cancel_handle` stays alive for the duration of this call.
            unsafe { (*cancel_handle).token.clone() }
        };
        let mut style = StyleProfile::default_for(&req.target_lang);
        if let Some(f) = req.formality.as_deref() {
            if let Err(e) = ut_core::validate_formality(f) {
                return error_json("USAGE", &e.to_string());
            }
            style.formality = f.trim().to_ascii_lowercase();
        }
        if let Some(instr) = req.style_instructions {
            style.instructions = instr;
        }
        let opts = TranslateJobOptions {
            input_path: PathBuf::from(req.input_path),
            output_path: req.output_path.map(PathBuf::from),
            source_lang: req.source_lang,
            target_lang: req.target_lang.clone(),
            backend_spec: req.backend_spec,
            asr_spec: req.asr_spec,
            worker_exe,
            project_id: req.project_id,
            db_path: req.db_path.map(PathBuf::from),
            glossary,
            style,
            collision,
            allow_ffmpeg: req.allow_ffmpeg,
            bilingual_subtitles: req.bilingual_subtitles,
            subtitle_mode: match req.subtitle_mode.as_deref() {
                Some("resegment-turns") => SubtitleMode::ResegmentTurns,
                None | Some("preserve-cues") => SubtitleMode::PreserveCues,
                Some(_) => {
                    return error_json(
                        "USAGE",
                        "Expected subtitle_mode preserve-cues or resegment-turns.",
                    );
                }
            },
            write_receipt_file: req.write_receipt_file,
            ooxml_policy: OoxmlPolicy {
                mirror_vml_fallback: req.mirror_vml_fallback,
                ..Default::default()
            },
            revise_from_doc_rev_id: req.revise_from_doc_rev_id,
            concurrency: 1,
            format_mode: None,
            catalog_context: None,
        };
        match ut_engine::translate_file(&opts, &cancel) {
            Ok(receipt) => serde_json::to_string(&receipt)
                .unwrap_or_else(|e| error_json("SERIALIZE", &e.to_string())),
            Err(e) => error_json(&format!("EXIT_{}", e.exit_code()), &e.to_string()),
        }
    });
    into_c_string(
        result.unwrap_or_else(|_| error_json("PANIC", "internal panic caught at FFI boundary")),
    )
}

/// List recent jobs from the shared SQLite WAL database (`db_path_utf8` may be null for default path).
///
/// # Safety
/// `db_path_utf8` must be null or a valid null-terminated UTF-8 C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ut_list_jobs_json(db_path_utf8: *const c_char, limit: u32) -> *mut c_char {
    let result = std::panic::catch_unwind(|| {
        let db = read_c_str(db_path_utf8)
            .map(PathBuf::from)
            .unwrap_or_else(ut_engine::default_db_path);
        match UtStore::open(&db).and_then(|s| s.list_jobs(limit.clamp(1, 10_000) as usize)) {
            Ok(jobs) => serde_json::to_string(&jobs)
                .unwrap_or_else(|e| error_json("SERIALIZE", &e.to_string())),
            Err(e) => error_json(&format!("EXIT_{}", e.exit_code()), &e.to_string()),
        }
    });
    into_c_string(
        result.unwrap_or_else(|_| error_json("PANIC", "internal panic caught at FFI boundary")),
    )
}

/// Load reviewable segments and provenance badges for a stored `doc_rev_id`.
///
/// # Safety
/// `db_path_utf8` may be null; `doc_rev_id_utf8` must be a valid null-terminated UTF-8 C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ut_load_review_rows_json(
    db_path_utf8: *const c_char,
    doc_rev_id_utf8: *const c_char,
) -> *mut c_char {
    let result = std::panic::catch_unwind(|| {
        let Some(rev_id) = read_c_str(doc_rev_id_utf8) else {
            return error_json("USAGE", "null or invalid doc_rev_id");
        };
        let db = read_c_str(db_path_utf8)
            .map(PathBuf::from)
            .unwrap_or_else(ut_engine::default_db_path);
        match ut_engine::load_review_rows(&db, &rev_id) {
            Ok(rows) => serde_json::to_string(&rows)
                .unwrap_or_else(|e| error_json("SERIALIZE", &e.to_string())),
            Err(e) => error_json(&format!("EXIT_{}", e.exit_code()), &e.to_string()),
        }
    });
    into_c_string(
        result.unwrap_or_else(|_| error_json("PANIC", "internal panic caught at FFI boundary")),
    )
}

/// Approve (and optionally edit) a segment revision; commits to Project TM only when `commit_to_tm != 0`.
///
/// # Safety
/// `db_path_utf8` and `edited_wire_utf8` may be null; `doc_rev_id_utf8` and `seg_id_utf8` must be valid UTF-8 C strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ut_approve_segment_json(
    db_path_utf8: *const c_char,
    doc_rev_id_utf8: *const c_char,
    seg_id_utf8: *const c_char,
    edited_wire_utf8: *const c_char,
    commit_to_tm: i32,
) -> *mut c_char {
    let result = std::panic::catch_unwind(|| {
        let (Some(rev_id), Some(seg_id)) = (read_c_str(doc_rev_id_utf8), read_c_str(seg_id_utf8))
        else {
            return error_json("USAGE", "null or invalid doc_rev_id/seg_id");
        };
        let db = read_c_str(db_path_utf8)
            .map(PathBuf::from)
            .unwrap_or_else(ut_engine::default_db_path);
        let edited = read_c_str(edited_wire_utf8);
        match ut_engine::approve_review_segment(
            &db,
            &rev_id,
            &seg_id,
            edited.as_deref(),
            commit_to_tm != 0,
        ) {
            Ok((seg_rev_id, tm_entry_id)) => serde_json::json!({
                "ok": true,
                "seg_rev_id": seg_rev_id,
                "tm_entry_id": tm_entry_id
            })
            .to_string(),
            Err(e) => error_json(&format!("EXIT_{}", e.exit_code()), &e.to_string()),
        }
    });
    into_c_string(
        result.unwrap_or_else(|_| error_json("PANIC", "internal panic caught at FFI boundary")),
    )
}

/// Re-emit a clean translated OOXML document strictly from reviewed SQLite revisions (zero LLM calls).
///
/// # Safety
/// `db_path_utf8` may be null; `doc_rev_id_utf8` and `out_path_utf8` must be valid UTF-8 C strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ut_export_reviewed_doc_json(
    db_path_utf8: *const c_char,
    doc_rev_id_utf8: *const c_char,
    out_path_utf8: *const c_char,
) -> *mut c_char {
    let result = std::panic::catch_unwind(|| {
        let (Some(rev_id), Some(out_path)) =
            (read_c_str(doc_rev_id_utf8), read_c_str(out_path_utf8))
        else {
            return error_json("USAGE", "null or invalid doc_rev_id/out_path");
        };
        let db = read_c_str(db_path_utf8)
            .map(PathBuf::from)
            .unwrap_or_else(ut_engine::default_db_path);
        match ut_engine::export_reviewed_document(
            &db,
            &rev_id,
            Path::new(&out_path),
            CollisionPolicy::NextAvailable,
        ) {
            Ok(written) => serde_json::json!({
                "ok": true,
                "output_path": written.display().to_string()
            })
            .to_string(),
            Err(e) => error_json(&format!("EXIT_{}", e.exit_code()), &e.to_string()),
        }
    });
    into_c_string(
        result.unwrap_or_else(|_| error_json("PANIC", "internal panic caught at FFI boundary")),
    )
}

/// Run the offline pure-Rust First Contact BOED/EIG synthetic benchmark and return JSON scorecard.
#[unsafe(no_mangle)]
pub extern "C" fn ut_first_contact_benchmark_json(seeds: u32, budget: u32) -> *mut c_char {
    let result = std::panic::catch_unwind(|| {
        let card = ut_first_contact::run_synthetic_benchmark(
            seeds.clamp(1, 5_000) as usize,
            budget.clamp(1, 500) as usize,
        );
        serde_json::to_string(&card).unwrap_or_else(|e| error_json("SERIALIZE", &e.to_string()))
    });
    into_c_string(
        result.unwrap_or_else(|_| error_json("PANIC", "internal panic caught at FFI boundary")),
    )
}

/// Analyze unfamiliar UTF-8 text via pure-Rust MDL morphology and information-theoretic profiling.
///
/// # Safety
/// `text_utf8` must be a valid null-terminated UTF-8 C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ut_discover_text_json(text_utf8: *const c_char) -> *mut c_char {
    let result = std::panic::catch_unwind(|| {
        let Some(text) = read_c_str(text_utf8) else {
            return error_json("USAGE", "null or invalid UTF-8 text");
        };
        match ut_engine::multimodal_discover::discover_text(&text) {
            Ok(report) => serde_json::to_string(&report)
                .unwrap_or_else(|e| error_json("SERIALIZE", &e.to_string())),
            Err(e) => error_json(&format!("EXIT_{}", e.exit_code()), &e.to_string()),
        }
    });
    into_c_string(
        result.unwrap_or_else(|_| error_json("PANIC", "internal panic caught at FFI boundary")),
    )
}

/// Deterministically verify a candidate translation against an MTOB-style JSON `LanguagePack`.
///
/// # Safety
/// `pack_json_utf8`, `source_utf8`, and `target_utf8` must be valid null-terminated UTF-8 C strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ut_langpack_verify_json(
    pack_json_utf8: *const c_char,
    source_utf8: *const c_char,
    target_utf8: *const c_char,
) -> *mut c_char {
    const MAX_PACK_JSON_BYTES: usize = 2 * 1024 * 1024;
    let result = std::panic::catch_unwind(|| {
        let (Some(pack_json), Some(source_text), Some(target_text)) = (
            read_c_str(pack_json_utf8),
            read_c_str(source_utf8),
            read_c_str(target_utf8),
        ) else {
            return error_json("USAGE", "null or invalid UTF-8 langpack verify argument");
        };
        if pack_json.len() > MAX_PACK_JSON_BYTES {
            return error_json(
                "INPUT_FILE_TOO_LARGE",
                "pack_json exceeds 2 MiB FFI safety limit",
            );
        }
        let pack: ut_engine::langpack::LanguagePack = match serde_json::from_str(&pack_json) {
            Ok(p) => p,
            Err(e) => return error_json("USAGE", &format!("invalid LanguagePack JSON: {e}")),
        };
        match ut_engine::langpack::verify_against_langpack(&pack, &source_text, &target_text) {
            Ok(audit) => serde_json::to_string(&audit)
                .unwrap_or_else(|e| error_json("SERIALIZE", &e.to_string())),
            Err(e) => error_json(&format!("EXIT_{}", e.exit_code()), &e.to_string()),
        }
    });
    into_c_string(
        result.unwrap_or_else(|_| error_json("PANIC", "internal panic caught at FFI boundary")),
    )
}

/// Free a string previously returned by any `ut_*` FFI function.
///
/// # Safety
/// `ptr` must be null or a pointer returned by a `ut_*` FFI function and not previously freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ut_free_string(ptr: *mut c_char) {
    if !ptr.is_null() {
        // SAFETY: `ptr` was allocated by `CString::into_raw` inside this library.
        unsafe {
            let _ = CString::from_raw(ptr);
        }
    }
}

fn validate_worker_exe_path(raw: &str) -> Result<PathBuf, (String, String)> {
    let trimmed = raw.trim();
    let bytes = trimmed.as_bytes();
    let mixed_unc_or_device =
        (bytes.len() >= 2 && matches!(bytes[0], b'\\' | b'/') && matches!(bytes[1], b'\\' | b'/'))
            || trimmed.starts_with(r"\?\")
            || trimmed.starts_with(r"\.\")
            || (cfg!(windows) && trimmed.starts_with('\\'));
    if trimmed.is_empty() || trimmed.bytes().any(|b| b < 0x20 || b == 0x7f) || mixed_unc_or_device {
        return Err((
            "INVALID_WORKER_EXE".into(),
            "worker_exe must be a local file path (UNC/device/control paths refused)".into(),
        ));
    }
    let canon = std::fs::canonicalize(trimmed).map_err(|e| {
        (
            "INVALID_WORKER_EXE".into(),
            format!("worker_exe cannot be resolved: {e}"),
        )
    })?;
    let meta = std::fs::metadata(&canon).map_err(|e| {
        (
            "INVALID_WORKER_EXE".into(),
            format!("worker_exe metadata error: {e}"),
        )
    })?;
    if !meta.is_file() {
        return Err((
            "INVALID_WORKER_EXE".into(),
            "worker_exe must point to an existing regular file".into(),
        ));
    }
    Ok(canon)
}

fn resolve_ffi_worker_exe(req_override: Option<&str>) -> Result<PathBuf, (String, String)> {
    if let Some(pinned) = CONFIGURED_WORKER_EXE.get() {
        if let Some(raw) = req_override {
            let requested = validate_worker_exe_path(raw)?;
            if &requested != pinned {
                return Err((
                    "WORKER_OVERRIDE_DENIED".into(),
                    "worker_exe is pinned by host via ut_configure_worker_exe and cannot be overridden per request".into(),
                ));
            }
        }
        return Ok(pinned.clone());
    }
    if let Some(raw) = req_override {
        return validate_worker_exe_path(raw);
    }
    Ok(TranslateJobOptions::default_worker_exe())
}

fn read_c_str(ptr: *const c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    // SAFETY: caller guarantees null-terminated C string.
    let cstr = unsafe { CStr::from_ptr(ptr) };
    cstr.to_str().ok().map(ToString::to_string)
}

fn into_c_string(s: String) -> *mut c_char {
    CString::new(s)
        .unwrap_or_else(|_| CString::new("{\"error\":\"NUL\"}").expect("valid fallback"))
        .into_raw()
}

fn error_json(code: &str, message: &str) -> String {
    serde_json::json!({
        "error": {
            "code": code,
            "message": message
        }
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ffi_inspect_detect_version_and_cancel_handle_work_cleanly() {
        let dir = std::env::temp_dir().join(format!("ut_ffi_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let path = dir.join("sample.docx");
        std::fs::write(&path, ut_ooxml::fixtures::synthetic_rich_docx()).expect("write");

        let c_path = CString::new(path.to_string_lossy().as_ref()).expect("cstr");
        let c_de = CString::new("Prüfen Sie die wichtigen Zahlen lokal.").expect("cstr de");

        // SAFETY: valid C strings and handles freed symmetrically via `ut_free_string` / `ut_cancel_token_free`.
        unsafe {
            assert_eq!(ut_abi_version(), UT_ABI_VERSION);
            let v_ptr = ut_version_json();
            let v_str = CStr::from_ptr(v_ptr).to_str().expect("utf8").to_string();
            ut_free_string(v_ptr);
            let v_val: serde_json::Value = serde_json::from_str(&v_str).expect("version json");
            assert_eq!(v_val["network_egress"], "denied");
            assert_eq!(v_val["abi_version"], UT_ABI_VERSION);

            // Pure-Rust text discovery & LanguagePack verification over C-ABI.
            let sample = CString::new(
                "kalora mepi tano.\nkalora pira tano.\nmepi pira tano.\nkalora mepi pirara.",
            )
            .expect("cstr sample");
            let disc_ptr = ut_discover_text_json(sample.as_ptr());
            let disc_str = CStr::from_ptr(disc_ptr).to_str().expect("utf8").to_string();
            ut_free_string(disc_ptr);
            let disc: serde_json::Value = serde_json::from_str(&disc_str).expect("disc json");
            assert_eq!(disc["schema_version"], ut_core::SCHEMA_VERSION);
            assert!(disc["token_count"].as_u64().unwrap_or(0) >= 8);

            let null_disc = ut_discover_text_json(std::ptr::null());
            let null_disc_str = CStr::from_ptr(null_disc)
                .to_str()
                .expect("utf8")
                .to_string();
            ut_free_string(null_disc);
            assert!(null_disc_str.contains("\"code\":\"USAGE\""));

            let pack_json = serde_json::json!({
                "schema_version": 1,
                "iso_tag": "qaa",
                "target_iso_tag": "en",
                "name": "Koro-Test",
                "typology": {
                    "word_order": "sov",
                    "alignment": "nominative_accusative",
                    "evidentiality": "none",
                    "clusivity": "none",
                    "notes": []
                },
                "morphology_rules": [],
                "lexicon": [{
                    "headword": "kalo",
                    "pos": "N",
                    "leipzig_gloss": "boat",
                    "target_equivalents": ["boat"],
                    "source_anchor": { "source_id": "ffi-test" }
                }],
                "parallel_examples": []
            })
            .to_string();
            let c_pack = CString::new(pack_json).expect("c pack");
            let c_src = CString::new("kalo").expect("c src");
            let c_tgt = CString::new("The boat.").expect("c tgt");
            let lp_ptr = ut_langpack_verify_json(c_pack.as_ptr(), c_src.as_ptr(), c_tgt.as_ptr());
            let lp_str = CStr::from_ptr(lp_ptr).to_str().expect("utf8").to_string();
            ut_free_string(lp_ptr);
            let lp: serde_json::Value = serde_json::from_str(&lp_str).expect("lp json");
            assert_eq!(lp["passed"], true);

            let bad_pack = CString::new("{not-json").expect("bad pack");
            let bad_lp_ptr =
                ut_langpack_verify_json(bad_pack.as_ptr(), c_src.as_ptr(), c_tgt.as_ptr());
            let bad_lp_str = CStr::from_ptr(bad_lp_ptr)
                .to_str()
                .expect("utf8")
                .to_string();
            ut_free_string(bad_lp_ptr);
            assert!(bad_lp_str.contains("\"code\":\"USAGE\""));

            let ptr = ut_inspect_file_json(c_path.as_ptr());
            assert!(!ptr.is_null());
            let json = CStr::from_ptr(ptr).to_str().expect("utf8").to_string();
            ut_free_string(ptr);
            let parsed: serde_json::Value = serde_json::from_str(&json).expect("valid json");
            assert_eq!(parsed["format"], "docx");
            assert_eq!(parsed["supported"], true);

            let det_ptr = ut_detect_language_json(c_de.as_ptr());
            let det_json = CStr::from_ptr(det_ptr).to_str().expect("utf8").to_string();
            ut_free_string(det_ptr);
            let det: serde_json::Value = serde_json::from_str(&det_json).expect("det json");
            assert_eq!(det["lang"], "de");

            let h = ut_cancel_token_new();
            assert!(!h.is_null());
            ut_cancel_token_cancel(h);
            ut_cancel_token_free(h);

            // Adversarial FFI checks: reject UNC worker_exe and path-traversal target_lang!
            let unc = CString::new(r"\\attacker\share\evil.exe").expect("unc");
            let unc_ptr = ut_configure_worker_exe(unc.as_ptr());
            let unc_json = CStr::from_ptr(unc_ptr).to_str().expect("utf8").to_string();
            ut_free_string(unc_ptr);
            assert!(unc_json.contains("INVALID_WORKER_EXE"), "got: {unc_json}");

            let bad_req = CString::new(
                r#"{"input_path":"sample.docx","target_lang":"../../evil","backend_spec":"fake"}"#,
            )
            .expect("bad req");
            let bad_ptr = ut_translate_file_json(bad_req.as_ptr(), std::ptr::null());
            let bad_json = CStr::from_ptr(bad_ptr).to_str().expect("utf8").to_string();
            ut_free_string(bad_ptr);
            assert!(bad_json.contains("\"code\":\"USAGE\""), "got: {bad_json}");

            // Directory and oversized glossary paths must be refused safely without OOM.
            let dir_gloss = serde_json::json!({
                "input_path": path.to_string_lossy(),
                "target_lang": "de",
                "backend_spec": "fake",
                "glossary_path": dir.to_string_lossy(),
            })
            .to_string();
            let dir_req = CString::new(dir_gloss).expect("dir req");
            let dir_ptr = ut_translate_file_json(dir_req.as_ptr(), std::ptr::null());
            let dir_json = CStr::from_ptr(dir_ptr).to_str().expect("utf8").to_string();
            ut_free_string(dir_ptr);
            assert!(dir_json.contains("regular file"), "got: {dir_json}");

            let big_gloss = dir.join("oversized.csv");
            std::fs::write(&big_gloss, vec![b'a'; (MAX_GLOSSARY_BYTES + 1) as usize])
                .expect("write oversized glossary");
            let big_req_str = serde_json::json!({
                "input_path": path.to_string_lossy(),
                "target_lang": "de",
                "backend_spec": "fake",
                "glossary_path": big_gloss.to_string_lossy(),
            })
            .to_string();
            let big_req = CString::new(big_req_str).expect("big req");
            let big_ptr = ut_translate_file_json(big_req.as_ptr(), std::ptr::null());
            let big_json = CStr::from_ptr(big_ptr).to_str().expect("utf8").to_string();
            ut_free_string(big_ptr);
            assert!(big_json.contains("INPUT_FILE_TOO_LARGE"), "got: {big_json}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
