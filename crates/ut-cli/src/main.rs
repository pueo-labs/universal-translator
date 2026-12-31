mod agent;
mod completions;
mod explore;
mod interop_cmd;
mod live_captions;
mod mcp;
mod phd_cmd;
mod replay;
mod service;
mod tui;

use std::collections::HashSet;
use std::fs;
use std::io::{IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode as StdExitCode;

use ut_core::{
    CancelToken, CollisionPolicy, ExitCode, Glossary, ProjectPreset, StyleProfile, UtError,
    UtResult,
};
use ut_engine::{
    BatchJobOptions, CatalogContextMap, SubtitleMode, TranslateJobOptions, approve_visible_segment,
    default_db_path, export_review_xliff, export_reviewed_copy, import_review_xliff,
    inspect_file_with_options, load_changed_review_rows, load_review_rows,
    normalize_file_format_mode, polish_review_segment, preview_revision_impact,
    reject_polish_segment, resume_job, retry_review_segment, retry_save_job, run_batch, run_doctor,
    transcribe_audio_file, translate_file_with_langpack, translate_text,
};
use ut_ooxml::{OoxmlPolicy, extract_segments_stream, fixtures};
use ut_registry::ModelRegistry;
use ut_store::{
    ProjectPurgePreview, SegmentProvenance, StagedOutput, StoredSegment, StoredSegmentRevision,
    UtStore, commit_staged_file,
};

fn main() -> StdExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    // Hidden multi-call isolated worker mode (zero TCP, stdio NDJSON pipes!)
    if args.first().map(String::as_str) == Some("__worker") {
        let backend = flag_value(&args, "--backend").unwrap_or_else(|| "fake".into());
        if has_flag(&args[1..], "--sandbox-canary") {
            let code = ut_worker::run_worker_sandbox_canary(&backend);
            return StdExitCode::from(code as u8);
        }
        let expected_sha = flag_value(&args, "--expected-sha256");
        let code = ut_worker::run_worker_stdio_loop(&backend, expected_sha);
        return StdExitCode::from(code as u8);
    }

    let json_mode = has_flag(args.get(1..).unwrap_or_default(), "--json");
    match run_cli(&args, json_mode) {
        Ok(()) => StdExitCode::from(ExitCode::OK as u8),
        Err(err) => {
            let code = err.exit_code();
            if json_mode {
                if !matches!(&err, UtError::UnsupportedInput { code, .. } if code == "INSPECT_BLOCKERS" || code == "BATCH_PARTIAL" || code == "MANIFEST_VERIFY_FAILED")
                {
                    let payload = serde_json::json!({
                        "schema_version": ut_core::SCHEMA_VERSION,
                        "ok": false,
                        "exit_code": code,
                        "error": err.to_string(),
                    });
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&payload).unwrap_or_default()
                    );
                }
            } else {
                eprintln!(
                    "error: {}",
                    ut_core::sanitize_terminal_text(&err.to_string())
                );
            }
            StdExitCode::from(code as u8)
        }
    }
}

fn run_cli(args: &[String], json_mode: bool) -> UtResult<()> {
    let Some(cmd) = args.first().map(String::as_str) else {
        print_help();
        return Ok(());
    };
    // Resolve help before any subcommand opens a database or changes local files.
    if cmd == "help"
        || args
            .iter()
            .take_while(|s| *s != "--")
            .any(|s| matches!(s.as_str(), "-h" | "--help"))
    {
        print_help();
        return Ok(());
    }
    if matches!(cmd, "-V" | "--version" | "version") {
        if json_mode {
            println!(
                "{}",
                serde_json::json!({
                    "name": "universal-translator",
                    "version": env!("CARGO_PKG_VERSION"),
                    "schema_version": ut_core::SCHEMA_VERSION,
                    "network_egress": "denied"
                })
            );
        } else {
            println!("universal-translator {}", env!("CARGO_PKG_VERSION"));
        }
        return Ok(());
    }

    validate_value_flags(&args[1..])?;

    match cmd {
        "doctor" => cmd_doctor(&args[1..], json_mode),
        "inspect" => cmd_inspect(&args[1..], json_mode),
        "pdf" => cmd_pdf(&args[1..], json_mode),
        "conllu" => interop_cmd::cmd_conllu(&args[1..], json_mode),
        "tei" => interop_cmd::cmd_tei(&args[1..], json_mode),
        "jsonl" => interop_cmd::cmd_jsonl(&args[1..], json_mode),
        "detect" => cmd_detect(&args[1..], json_mode),
        "frame" => phd_cmd::cmd_frame(&args[1..], json_mode),
        "langpack" => phd_cmd::cmd_langpack(&args[1..], json_mode),
        "morphology" => phd_cmd::cmd_morphology(&args[1..], json_mode),
        "audio" => phd_cmd::cmd_audio(&args[1..], json_mode),
        "discover" => phd_cmd::cmd_discover(&args[1..], json_mode),
        "decipher" => phd_cmd::cmd_decipher(&args[1..], json_mode),
        "translate" => cmd_translate(&args[1..], json_mode),
        "batch" => cmd_batch(&args[1..], json_mode),
        "joke" | "comedy" | "tutor" => cmd_assist(cmd, &args[1..], json_mode),
        "image" => cmd_image(&args[1..], json_mode),
        "text" => cmd_text(&args[1..], json_mode),
        "transcribe" => cmd_transcribe(&args[1..], json_mode),
        "jobs" => cmd_jobs(&args[1..], json_mode),
        "tm" => cmd_tm(&args[1..], json_mode),
        "models" => cmd_models(&args[1..], json_mode),
        "glossary" => cmd_glossary(&args[1..], json_mode),
        "preset" => cmd_preset(&args[1..], json_mode),
        "review" => cmd_review(&args[1..], json_mode),
        "eval" => cmd_eval(&args[1..], json_mode),
        "agent" => agent::run(&args[1..], json_mode),
        "tui" => tui::run(&args[1..]),
        "mcp-serve" => cmd_mcp_serve(&args[1..]),
        "serve" => service::cmd_serve(&args[1..], json_mode),
        "manifest" => service::cmd_manifest(&args[1..], json_mode),
        "replay" => replay::run(&args[1..], json_mode),
        "live-captions" => live_captions::run(&args[1..], json_mode),
        "explore" => explore::run(&args[1..], json_mode),
        "first-contact" => cmd_first_contact(&args[1..], json_mode),
        "fixtures" => cmd_fixtures(&args[1..]),
        "completions" => cmd_completions(&args[1..]),
        other => Err(UtError::Usage(format!(
            "unknown subcommand '{other}'. Run `translator --help`."
        ))),
    }
}

fn load_preset_file(path: &str) -> UtResult<(ProjectPreset, Option<Glossary>)> {
    let raw = read_bounded_utf8_file(Path::new(path), 4 * 1024 * 1024, "Preset file")?;
    let preset: ProjectPreset = serde_json::from_str(&raw)?;
    preset.validate()?;
    let gloss = if let Some(inline) = preset.inline_glossary.clone() {
        Some(inline)
    } else if let Some(ref gp) = preset.glossary_path {
        let base_dir = Path::new(path).parent().unwrap_or_else(|| Path::new("."));
        let resolved = if Path::new(gp).is_absolute() {
            PathBuf::from(gp)
        } else {
            base_dir.join(gp)
        };
        Some(load_glossary_file(
            &resolved.to_string_lossy(),
            &preset.source_lang,
            &preset.target_lang,
        )?)
    } else {
        None
    };
    Ok((preset, gloss))
}

fn cmd_doctor(args: &[String], json_mode: bool) -> UtResult<()> {
    let verify_models = has_flag(args, "--verify-models");
    let report = run_doctor(verify_models)?;
    if json_mode {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!(
            "Universal Translator Device Doctor ({}/{} · {} threads · {:.1} GiB RAM · network={})",
            report.os, report.arch, report.cpu_threads, report.total_ram_gib, report.network_egress
        );
        println!("  {}", report.recommended_tier);
        if let Some(n) = report.available_ram_bytes {
            println!(
                "  Available system memory: {:.1} GiB",
                n as f64 / 1073741824.0
            );
        }
        if let Some(n) = report.memory_limit_bytes {
            println!("  Container limit: {:.1} GiB", n as f64 / 1073741824.0);
        }
        for m in &report.specialist_models {
            println!("  {} [{}] {}", m.backend, m.status, m.advice);
        }
        println!(
            "  Parakeet and Silero files found: {}",
            report.recording_models_found
        );
        println!(
            "  Shared SQLite DB: {} (writable={})",
            report.db_path, report.db_writable
        );
        println!("  Local runtimes:");
        for rt in &report.runtimes {
            println!(
                "    - {:16} available={:<5} {} ({})",
                rt.name,
                rt.available,
                rt.path_or_endpoint.as_deref().unwrap_or("-"),
                rt.detail
            );
        }
        if !report.ollama_local_models.is_empty() {
            println!(
                "  Ollama loopback models: {}",
                report.ollama_local_models.join(", ")
            );
        }
        println!(
            "  Installed CAS packs ({}): {}",
            report.installed_packs.len(),
            report.registry_root
        );
        for p in &report.installed_packs {
            println!(
                "    - {} v{} [{}] pairs={:?} fits_ram={} verified={:?}",
                p.pack_id,
                p.version,
                p.backend,
                p.qualified_pairs,
                p.fits_device_ram,
                p.sha256_verified
            );
        }
        println!("  Built-in formats: {}", report.builtin_formats.join(", "));
        println!(
            "  Audio codecs: Tier-1 pure-Rust [{}] | Tier-2 opt-in FFmpeg available={}",
            report.tier1_audio_codecs.join(", "),
            report.tier2_ffmpeg_available
        );
        println!(
            "  Worker isolation: out_of_process={}, parent_death={}, kernel_sandbox={}, core_dumps_disabled={}, win_job_ui_limits={}",
            report.worker_sandbox.out_of_process,
            report.worker_sandbox.parent_death_bound,
            report.worker_sandbox.kernel_network_sandbox,
            report.worker_sandbox.core_dumps_disabled_on_worker,
            report.worker_sandbox.windows_job_ui_restrictions
        );
        for n in &report.notes {
            println!("  Note: {n}");
        }
    }
    Ok(())
}

fn read_bounded_regular_bytes(path: &Path, max_bytes: u64, label: &str) -> UtResult<Vec<u8>> {
    let sym = fs::symlink_metadata(path).map_err(|_| UtError::UnsupportedInput {
        code: "FILE_NOT_FOUND".into(),
        message: format!("{label} does not exist: {}", path.display()),
    })?;
    if sym.file_type().is_symlink() || !sym.is_file() {
        return Err(UtError::SecurityRefusal {
            code: "SYMLINK_OR_NON_REGULAR".into(),
            message: format!("{label} must be a regular non-symlink file"),
        });
    }
    let file = fs::File::open(path)?;
    let mut bytes = Vec::new();
    file.take(max_bytes + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max_bytes {
        return Err(UtError::SecurityRefusal {
            code: "INPUT_FILE_TOO_LARGE".into(),
            message: format!("{label} exceeded {max_bytes}-byte safety limit"),
        });
    }
    Ok(bytes)
}

pub(crate) fn read_bounded_utf8_file(path: &Path, max_bytes: u64, label: &str) -> UtResult<String> {
    let bytes = read_bounded_regular_bytes(path, max_bytes, label)?;
    String::from_utf8(bytes).map_err(|_| UtError::Usage(format!("{label} must be valid UTF-8")))
}

pub(crate) fn commit_staged_or_cleanup(
    staged: &StagedOutput,
    target: &Path,
    collision: CollisionPolicy,
) -> UtResult<PathBuf> {
    match commit_staged_file(&staged.staged_path, target, collision) {
        Ok(path) => Ok(path),
        Err(err) => {
            let _ = fs::remove_file(&staged.staged_path);
            Err(err)
        }
    }
}

fn write_copy(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) -> UtResult<()> {
    let staged = StagedOutput::write_bytes(path.as_ref(), &ut_core::JobId::new(), bytes.as_ref())?;
    commit_staged_or_cleanup(&staged, path.as_ref(), CollisionPolicy::Fail)?;
    Ok(())
}

fn cmd_preset(args: &[String], json_mode: bool) -> UtResult<()> {
    let sub = args.first().map(String::as_str).unwrap_or("");
    match sub {
        "init" => {
            let out_file = positional(&args[1..], 0).ok_or_else(|| {
                UtError::Usage("preset init requires <file.ut-preset.json>".into())
            })?;
            let name = flag_value(args, "--name").unwrap_or_else(|| "Default Local Preset".into());
            let project_id = flag_value(args, "--project").unwrap_or_else(|| "default".into());
            let source_lang = flag_value(args, "--from").unwrap_or_else(|| "auto".into());
            let target_lang = flag_value(args, "--to").unwrap_or_else(|| "de".into());
            let formality = flag_value(args, "--formality").unwrap_or_else(|| "default".into());
            let mut preset =
                ProjectPreset::new(name, project_id, source_lang, target_lang, formality);
            preset.backend_spec = flag_value(args, "--backend");
            if let Some(gp) = flag_value(args, "--glossary") {
                if has_flag(args, "--embed-glossary") {
                    preset.inline_glossary = Some(load_glossary_file(
                        &gp,
                        &preset.source_lang,
                        &preset.target_lang,
                    )?);
                } else {
                    // Resolve the CLI argument from the caller's directory once. On load,
                    // relative references are resolved from the saved preset instead.
                    let glossary = std::path::absolute(&gp)?;
                    if !glossary.is_file() {
                        return Err(UtError::Usage(format!("Glossary file not found: {gp}")));
                    }
                    let output = std::path::absolute(&out_file)?;
                    let base = output.parent().unwrap_or_else(|| Path::new("."));
                    let reference = glossary.strip_prefix(base).unwrap_or(&glossary);
                    preset.glossary_path = Some(reference.to_string_lossy().into_owned());
                }
            }
            preset.validate()?;
            let json = serde_json::to_string_pretty(&preset)?;
            write_copy(&out_file, json)?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&preset)?);
            } else {
                println!(
                    "Created portable preset '{}' ({}->{}, formality={}) -> {out_file}",
                    preset.name, preset.source_lang, preset.target_lang, preset.style.formality
                );
            }
            Ok(())
        }
        "show" | "validate" => {
            let file = positional(&args[1..], 0).ok_or_else(|| {
                UtError::Usage(format!("preset {sub} requires <file.ut-preset.json>"))
            })?;
            let (preset, gloss) = load_preset_file(&file)?;
            if json_mode {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "valid": true,
                        "digest": preset.digest().0,
                        "glossary_concepts": gloss.as_ref().map(|g| g.concepts.len()).unwrap_or(0),
                        "preset": preset
                    }))?
                );
            } else {
                println!(
                    "Preset '{}' [project={}] {} -> {} (formality={}, style_hash={}, glossary_concepts={})",
                    preset.name,
                    preset.project_id,
                    preset.source_lang,
                    preset.target_lang,
                    preset.style.formality,
                    preset.style.hash().short(),
                    gloss.as_ref().map(|g| g.concepts.len()).unwrap_or(0)
                );
            }
            Ok(())
        }
        other => Err(UtError::Usage(format!(
            "unknown preset subcommand '{other}' (expected init|show|validate)"
        ))),
    }
}

fn cmd_completions(args: &[String]) -> UtResult<()> {
    let shell = positional(args, 0)
        .ok_or_else(|| UtError::Usage("completions requires <bash|zsh|fish|powershell>".into()))?;
    let script = completions::generate_completion_script(&shell)?;
    print!("{script}");
    Ok(())
}

fn load_glossary_file(path: &str, src_lang: &str, tgt_lang: &str) -> UtResult<Glossary> {
    let raw = read_bounded_utf8_file(Path::new(path), 4 * 1024 * 1024, "Glossary file")?;
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".tbx")
        || lower.ends_with(".xml")
        || raw.trim_start().starts_with("<?xml")
        || raw.contains("<tbx")
    {
        Ok(Glossary::from_tbx(path, &raw))
    } else {
        Ok(Glossary::from_delimited(path, &raw, src_lang, tgt_lang))
    }
}

fn parse_concurrency(args: &[String]) -> UtResult<usize> {
    match flag_value(args, "--concurrency") {
        None => Ok(1),
        Some(raw) => {
            let n = raw.trim().parse::<usize>().map_err(|_| {
                UtError::Usage("Use an integer from 1 to 8 with --concurrency.".into())
            })?;
            if !(1..=8).contains(&n) {
                return Err(UtError::Usage(
                    "Use an integer from 1 to 8 with --concurrency.".into(),
                ));
            }
            Ok(n)
        }
    }
}

pub(crate) fn parse_collision(args: &[String]) -> UtResult<CollisionPolicy> {
    match flag_value(args, "--collision").as_deref() {
        Some("next-available") => Ok(CollisionPolicy::NextAvailable),
        Some("overwrite") => Ok(CollisionPolicy::Overwrite),
        Some("fail") | None => Ok(CollisionPolicy::Fail),
        Some(other) => Err(UtError::Usage(format!(
            "invalid --collision '{other}' (expected fail|next-available|overwrite)"
        ))),
    }
}

fn load_catalog_context_file(path: &str) -> UtResult<CatalogContextMap> {
    let raw = read_bounded_utf8_file(Path::new(path), 16 * 1024 * 1024, "Catalog context file")?;
    CatalogContextMap::from_json_str(&raw)
}

fn cmd_inspect(args: &[String], json_mode: bool) -> UtResult<()> {
    let path = positional(args, 0)
        .ok_or_else(|| UtError::Usage("inspect requires an input file path".into()))?;
    let format_mode = normalize_file_format_mode(flag_value(args, "--format").as_deref())?;
    let catalog_context = flag_value(args, "--context")
        .as_deref()
        .map(load_catalog_context_file)
        .transpose()?;
    let report = inspect_file_with_options(
        Path::new(&path),
        &OoxmlPolicy::default(),
        format_mode.as_deref(),
        catalog_context.as_ref(),
    )?;
    if json_mode {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!(
            "{} [{}] — supported: {}, segments: {}, parts: {}, blockers: {}, warnings: {}",
            report.source_path,
            report.format,
            report.supported,
            report.translatable_segments,
            report.parts_inspected,
            report.blockers.len(),
            report.warnings.len()
        );
        for b in &report.blockers {
            println!(
                "  BLOCKER [{:?}] {}",
                b.code,
                ut_core::sanitize_terminal_text(&b.message)
            );
        }
        for w in &report.warnings {
            println!(
                "  WARN    [{:?}] {}",
                w.code,
                ut_core::sanitize_terminal_text(&w.message)
            );
        }
    }
    if !report.supported {
        return Err(UtError::UnsupportedInput {
            code: "INSPECT_BLOCKERS".into(),
            message: format!(
                "{} blocking issue(s) prevent safe translation",
                report.blockers.len()
            ),
        });
    }
    Ok(())
}

fn refuse_same_pdf_path(input: &Path, output: &Path) -> UtResult<()> {
    if output == input {
        return Err(UtError::SecurityRefusal {
            code: "SAME_PATH".into(),
            message: "PDF output path must be distinct from the non-destructive source PDF.".into(),
        });
    }
    if fs::symlink_metadata(output).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(UtError::SecurityRefusal {
            code: "SYMLINK_OUTPUT".into(),
            message: "Refusing to write PDF output through a symlink.".into(),
        });
    }
    if output.try_exists()? && fs::canonicalize(output)? == fs::canonicalize(input)? {
        return Err(UtError::SecurityRefusal {
            code: "SAME_PATH".into(),
            message: "PDF output path must be distinct from the non-destructive source PDF.".into(),
        });
    }
    Ok(())
}

fn cmd_pdf(args: &[String], json_mode: bool) -> UtResult<()> {
    const MAX_PDF_BYTES: u64 = 32 * 1024 * 1024;
    let sub = positional(args, 0).ok_or_else(|| {
        UtError::Usage("pdf requires `extract`, `overlay`, or `ocr-track`".into())
    })?;
    match sub.as_str() {
        "extract" => {
            let input = positional(args, 1)
                .ok_or_else(|| UtError::Usage("pdf extract requires an input PDF path".into()))?;
            let bytes = read_bounded_regular_bytes(Path::new(&input), MAX_PDF_BYTES, "PDF file")?;
            let ir = ut_formats::extract_pdf_ir(&bytes)?;
            let encoded = serde_json::to_string_pretty(&ir)?;
            if let Some(out_str) = flag_value(args, "--out") {
                let out_path = PathBuf::from(&out_str);
                refuse_same_pdf_path(Path::new(&input), &out_path)?;
                let collision = parse_collision(args)?;
                let staged = StagedOutput::write_bytes(
                    &out_path,
                    &ut_core::JobId::new(),
                    encoded.as_bytes(),
                )?;
                let committed = commit_staged_or_cleanup(&staged, &out_path, collision)?;
                if json_mode {
                    println!(
                        "{}",
                        serde_json::json!({
                            "schema_version": ut_core::SCHEMA_VERSION,
                            "output_path": committed,
                            "pages": ir.pages.len(),
                            "spans": ir.spans.len(),
                            "source_sha256": ir.source_sha256,
                        })
                    );
                } else {
                    println!(
                        "Extracted {} span(s) across {} page(s) -> {}",
                        ir.spans.len(),
                        ir.pages.len(),
                        committed.display()
                    );
                }
            } else if json_mode {
                println!("{encoded}");
            } else {
                let selectable: usize = ir.pages.iter().map(|p| p.selectable_spans).sum();
                let protected: usize = ir.pages.iter().map(|p| p.protected_spans).sum();
                let ocr_pages: usize = ir.pages.iter().filter(|p| p.requires_ocr).count();
                println!(
                    "{} (PDF {}): {} page(s), {} span(s) ({} protected), {} OCR page(s)",
                    ut_core::sanitize_terminal_text(&input),
                    ir.pdf_version,
                    ir.pages.len(),
                    selectable,
                    protected,
                    ocr_pages
                );
            }
            Ok(())
        }
        "overlay" => {
            let input = positional(args, 1)
                .ok_or_else(|| UtError::Usage("pdf overlay requires an input PDF path".into()))?;
            let out_str = flag_value(args, "--out")
                .ok_or_else(|| UtError::Usage("pdf overlay requires --out <path.html>".into()))?;
            let out_path = PathBuf::from(&out_str);
            refuse_same_pdf_path(Path::new(&input), &out_path)?;
            let target_lang = flag_value(args, "--to").unwrap_or_else(|| "de".into());
            let source_lang = flag_value(args, "--from").unwrap_or_else(|| "auto".into());
            let backend = flag_value(args, "--backend");
            let collision = parse_collision(args)?;
            let concurrency = parse_concurrency(args)?;
            let style = StyleProfile::default_for(&target_lang);

            let bytes = read_bounded_regular_bytes(Path::new(&input), MAX_PDF_BYTES, "PDF file")?;
            let ir = ut_formats::extract_pdf_ir(&bytes)?;

            let mut translations = std::collections::BTreeMap::new();
            let mut span_warnings: std::collections::BTreeMap<String, Vec<String>> =
                std::collections::BTreeMap::new();
            let mut all_warnings: Vec<ut_core::Warning> = ir
                .warnings
                .iter()
                .map(|msg| ut_core::Warning {
                    code: ut_core::WarningCode::PdfFidelityTier,
                    severity: ut_core::Severity::Info,
                    locator: None,
                    message: msg.clone(),
                    detail: None,
                })
                .collect();
            let mut translated_spans = 0usize;
            let mut unchanged_spans = 0usize;
            if let Some(ref backend_spec) = backend {
                let mut session = ut_engine::QuickSession::default();
                let worker_exe = TranslateJobOptions::default_worker_exe();
                let cancel = CancelToken::new();

                let mut active_heading: Option<String> = None;
                let mut active_page = 0usize;
                let mut pending_inputs: Vec<(usize, ut_engine::QuickSpanInput)> = Vec::new();
                for (idx, span) in ir.spans.iter().enumerate() {
                    if span.page != active_page {
                        active_page = span.page;
                        active_heading = None;
                    }
                    if span.kind == ut_formats::PdfSpanKind::Heading {
                        active_heading = Some(span.text.clone());
                    }
                    if span.protected {
                        translations.insert(span.span_id.clone(), span.text.clone());
                        unchanged_spans += 1;
                        continue;
                    }
                    let next_source = ir.spans[idx + 1..]
                        .iter()
                        .find(|s| s.page == span.page && !s.protected)
                        .map(|s| s.text.clone());
                    let locator = ut_core::Locator {
                        part_path: format!("page:{}", span.page),
                        native_anchor: Some(span.span_id.clone()),
                        display: format!("Page {} · {}", span.page, span.span_id),
                        ..Default::default()
                    };
                    pending_inputs.push((
                        idx,
                        ut_engine::QuickSpanInput {
                            text: span.text.clone(),
                            locator,
                            section_heading: active_heading.clone(),
                            next_source,
                        },
                    ));
                }

                let inputs: Vec<ut_engine::QuickSpanInput> =
                    pending_inputs.iter().map(|(_, q)| q.clone()).collect();
                let checked = session.translate_spans_checked(
                    &inputs,
                    &source_lang,
                    &target_lang,
                    backend_spec,
                    &worker_exe,
                    None,
                    &style,
                    concurrency,
                    &cancel,
                )?;
                for ((orig_idx, _), (final_text, accepted, span_warns, _model)) in
                    pending_inputs.into_iter().zip(checked)
                {
                    if accepted {
                        translated_spans += 1;
                    } else {
                        unchanged_spans += 1;
                    }
                    let span_id = ir.spans[orig_idx].span_id.clone();
                    if !span_warns.is_empty() {
                        span_warnings.insert(
                            span_id.clone(),
                            span_warns
                                .iter()
                                .map(|w| format!("[{:?}] {}", w.code, w.message))
                                .collect(),
                        );
                    }
                    all_warnings.extend(span_warns);
                    translations.insert(span_id, final_text);
                }
            }

            let html = ut_formats::render_bilingual_overlay_html_with_warnings(
                &ir,
                &translations,
                &span_warnings,
                &source_lang,
                &target_lang,
            );
            let staged =
                StagedOutput::write_bytes(&out_path, &ut_core::JobId::new(), html.as_bytes())?;
            let committed = commit_staged_or_cleanup(&staged, &out_path, collision)?;
            if json_mode {
                println!(
                    "{}",
                    serde_json::json!({
                        "schema_version": ut_core::SCHEMA_VERSION,
                        "output_path": committed,
                        "pages": ir.pages.len(),
                        "spans": ir.spans.len(),
                        "translated_spans": translated_spans,
                        "unchanged_spans": unchanged_spans,
                        "source_sha256": ir.source_sha256,
                        "extraction_warnings": ir.warnings,
                        "warnings": all_warnings,
                    })
                );
            } else {
                println!(
                    "Wrote PDF bilingual overlay ({} span(s), {} translated, {} warning(s)) -> {}",
                    ir.spans.len(),
                    translated_spans,
                    all_warnings.len(),
                    committed.display()
                );
            }
            Ok(())
        }
        "ocr-track" => {
            let input = positional(args, 1)
                .ok_or_else(|| UtError::Usage("pdf ocr-track requires an input PDF path".into()))?;
            let bytes = read_bounded_regular_bytes(Path::new(&input), MAX_PDF_BYTES, "PDF file")?;
            let ir = ut_formats::extract_pdf_ir(&bytes)?;
            let manifest = ut_formats::export_pdf_ocr_track_manifest(&ir);
            let encoded = serde_json::to_string_pretty(&manifest)?;
            if let Some(out_str) = flag_value(args, "--out") {
                let out_path = PathBuf::from(&out_str);
                refuse_same_pdf_path(Path::new(&input), &out_path)?;
                let collision = parse_collision(args)?;
                let staged = StagedOutput::write_bytes(
                    &out_path,
                    &ut_core::JobId::new(),
                    encoded.as_bytes(),
                )?;
                let committed = commit_staged_or_cleanup(&staged, &out_path, collision)?;
                if json_mode {
                    println!(
                        "{}",
                        serde_json::json!({
                            "schema_version": ut_core::SCHEMA_VERSION,
                            "output_path": committed,
                            "total_pages": manifest.total_pages,
                            "ocr_required_pages": manifest.ocr_required_pages,
                            "source_sha256": manifest.source_sha256,
                            "manifest": manifest,
                        })
                    );
                } else {
                    println!(
                        "Wrote PDF OCR track manifest ({}/{} page(s) require vision/OCR) -> {}",
                        manifest.ocr_required_pages,
                        manifest.total_pages,
                        committed.display()
                    );
                }
            } else if json_mode {
                println!("{encoded}");
            } else {
                println!(
                    "{}: {}/{} page(s) require vision/OCR",
                    ut_core::sanitize_terminal_text(&input),
                    manifest.ocr_required_pages,
                    manifest.total_pages
                );
            }
            Ok(())
        }
        other => Err(UtError::Usage(format!(
            "unknown pdf subcommand '{other}' (expected extract|overlay|ocr-track)"
        ))),
    }
}

fn cmd_translate(args: &[String], json_mode: bool) -> UtResult<()> {
    let input = positional(args, 0)
        .ok_or_else(|| UtError::Usage("translate requires an input file path".into()))?;
    let loaded_preset = match flag_value(args, "--preset") {
        Some(p) => Some(load_preset_file(&p)?),
        None => None,
    };
    let (preset_opt, preset_gloss) = match loaded_preset {
        Some((p, g)) => (Some(p), g),
        None => (None, None),
    };

    let target_lang = flag_value(args, "--to")
        .or_else(|| preset_opt.as_ref().map(|p| p.target_lang.clone()))
        .ok_or_else(|| {
            UtError::Usage("translate requires --to <lang> (or --preset <file>)".into())
        })?;
    let source_lang = flag_value(args, "--from")
        .or_else(|| preset_opt.as_ref().map(|p| p.source_lang.clone()))
        .unwrap_or_else(|| "en".into());
    let output_path = flag_value(args, "--out").map(PathBuf::from);
    let backend_spec = flag_value(args, "--backend")
        .or_else(|| preset_opt.as_ref().and_then(|p| p.backend_spec.clone()))
        .unwrap_or_else(|| "fake".into());
    let asr_spec = flag_value(args, "--asr").unwrap_or_else(|| {
        if backend_spec == "fake" || backend_spec.starts_with("fake:") {
            "fake"
        } else {
            "parakeet"
        }
        .into()
    });
    let project_id = flag_value(args, "--project")
        .or_else(|| preset_opt.as_ref().map(|p| p.project_id.clone()))
        .unwrap_or_else(|| "default".into());
    let db_path = flag_value(args, "--db").map(PathBuf::from);
    let formality = flag_value(args, "--formality")
        .or_else(|| preset_opt.as_ref().map(|p| p.style.formality.clone()))
        .unwrap_or_else(|| "default".into());
    ut_core::validate_formality(&formality)?;
    let collision = parse_collision(args)?;

    let glossary = if let Some(gp) = flag_value(args, "--glossary") {
        Some(load_glossary_file(&gp, &source_lang, &target_lang)?)
    } else {
        preset_gloss
    };

    let mut style = preset_opt
        .as_ref()
        .map(|p| p.style.clone())
        .unwrap_or_else(|| StyleProfile::default_for(&target_lang));
    style.formality = formality.trim().to_ascii_lowercase();

    let mut ooxml_policy = OoxmlPolicy::default();
    if has_flag(args, "--mirror-vml-fallback") {
        ooxml_policy.mirror_vml_fallback = true;
    }
    if has_flag(args, "--translate-comments") {
        ooxml_policy.translate_comments = true;
    }
    if has_flag(args, "--no-translate-notes") {
        ooxml_policy.translate_notes = false;
    }
    if has_flag(args, "--allow-tracked-changes") {
        ooxml_policy.allow_tracked_changes = true;
    }
    if has_flag(args, "--translate-master-text") {
        ooxml_policy.translate_master_static = true;
    }

    let subtitle_mode = match flag_value(args, "--subtitle-mode").as_deref() {
        Some("resegment-turns") => SubtitleMode::ResegmentTurns,
        Some("preserve-cues") | None => SubtitleMode::PreserveCues,
        Some(other) => {
            return Err(UtError::Usage(format!(
                "invalid --subtitle-mode '{other}' (expected preserve-cues|resegment-turns)"
            )));
        }
    };

    let concurrency = parse_concurrency(args)?;
    let langpack_path = flag_value(args, "--langpack").map(PathBuf::from);
    let format_mode = normalize_file_format_mode(flag_value(args, "--format").as_deref())?;
    let catalog_context = flag_value(args, "--context")
        .as_deref()
        .map(load_catalog_context_file)
        .transpose()?;

    let opts = TranslateJobOptions {
        input_path: PathBuf::from(&input),
        output_path,
        source_lang,
        target_lang,
        backend_spec,
        asr_spec,
        worker_exe: TranslateJobOptions::default_worker_exe(),
        project_id,
        db_path,
        glossary,
        style,
        collision,
        allow_ffmpeg: has_flag(args, "--allow-ffmpeg"),
        bilingual_subtitles: has_flag(args, "--bilingual"),
        subtitle_mode,
        write_receipt_file: has_flag(args, "--receipt"),
        ooxml_policy,
        revise_from_doc_rev_id: flag_value(args, "--revise-from"),
        concurrency,
        format_mode,
        catalog_context,
    };

    let receipt =
        translate_file_with_langpack(&opts, langpack_path.as_deref(), &CancelToken::new())?;
    print_receipt(&receipt, json_mode)?;
    Ok(())
}

fn cmd_detect(args: &[String], json_mode: bool) -> UtResult<()> {
    let target = positional(args, 0)
        .ok_or_else(|| UtError::Usage("detect requires a file path or text string".into()))?;
    let want_conformal = has_flag(args, "--conformal") || flag_value(args, "--alpha").is_some();
    let want_code_switches = has_flag(args, "--code-switches");
    let alpha = phd_cmd::parse_detect_alpha(args)?;
    let handoff = flag_value(args, "--explore");
    let mut handoff_source = None;
    let inline_sample = if Path::new(&target).is_file() {
        None
    } else {
        Some(target.clone())
    };
    let report = if has_flag(args, "--preview-base64") {
        if handoff.is_some() {
            return Err(UtError::Usage(
                "Preview and evidence import are separate actions.".into(),
            ));
        }
        if want_conformal || want_code_switches {
            return Err(UtError::Usage(
                "Preview cannot be combined with --conformal, --alpha, or --code-switches.".into(),
            ));
        }
        let decoded = ut_core::identify::preview_base64(&target)?;
        if json_mode {
            println!(
                "{}",
                serde_json::json!({"schema_version":1,"format":"base64","preview":decoded})
            );
        } else {
            println!(
                "Preview only: {}",
                ut_core::sanitize_terminal_text(&decoded)
            );
        }
        return Ok(());
    } else if handoff.is_some() && Path::new(&target).is_file() {
        let file = Path::new(&target);
        let ext = file
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        if !matches!(ext.as_str(), "txt" | "md" | "text" | "") {
            return Err(UtError::Usage(
                "Use a plain UTF-8 transcription or Markdown for Explore.".into(),
            ));
        }
        let mut raw = String::new();
        fs::File::open(file)?
            .take(128 * 1024 + 1)
            .read_to_string(&mut raw)?;
        let mut r = ut_core::identify_text(&raw);
        if !ext.is_empty() {
            r.format = ext;
        }
        handoff_source = Some((
            file.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            raw,
        ));
        r
    } else if Path::new(&target).is_file() {
        ut_engine::identify_file(Path::new(&target))?
    } else {
        ut_core::identify_text(&target)
    };
    let report = ut_engine::identify_route(
        report,
        flag_value(args, "--from").as_deref().unwrap_or("auto"),
        flag_value(args, "--to").as_deref(),
        flag_value(args, "--backend").as_deref().unwrap_or_default(),
    )?;
    let sample_text = if want_conformal || want_code_switches {
        phd_cmd::extract_detect_sample_text(
            &target,
            &report,
            handoff_source
                .as_ref()
                .map(|(_, s)| s.as_str())
                .or(inline_sample.as_deref()),
        )?
    } else {
        String::new()
    };
    if let Some(dest) = handoff {
        let mut packet = ut_engine::discovery::Packet::empty();
        let (name, raw) = handoff_source.unwrap_or_else(|| ("Pasted text".into(), target));
        packet.add_text(name, raw, Some(&report))?;
        if has_flag(args, "--no-export") {
            packet.restrict();
        }
        packet.save(Path::new(&dest), false, false)?;
    }
    if want_conformal || want_code_switches {
        return phd_cmd::emit_enriched_detect(
            &report,
            &sample_text,
            want_conformal,
            want_code_switches,
            alpha,
            json_mode,
        );
    }
    if json_mode {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!(
            "lang={} script={} status={:?} pair={}\n{} {}",
            report.detection.lang,
            report.detection.script,
            report.status,
            report.pair_support,
            report.evidence,
            ut_core::sanitize_terminal_text(&report.action)
        );
    }
    Ok(())
}

fn cmd_batch(args: &[String], json_mode: bool) -> UtResult<()> {
    let input_dir = positional(args, 0).ok_or_else(|| {
        UtError::Usage("batch requires <input_dir> --to <lang> --out-dir <dir>".into())
    })?;
    let loaded_preset = match flag_value(args, "--preset") {
        Some(p) => Some(load_preset_file(&p)?),
        None => None,
    };
    let (preset_opt, preset_gloss) = match loaded_preset {
        Some((p, g)) => (Some(p), g),
        None => (None, None),
    };
    let target_lang = flag_value(args, "--to")
        .or_else(|| preset_opt.as_ref().map(|p| p.target_lang.clone()))
        .ok_or_else(|| UtError::Usage("batch requires --to <lang> (or --preset <file>)".into()))?;
    let output_dir = flag_value(args, "--out-dir")
        .ok_or_else(|| UtError::Usage("batch requires --out-dir <dir>".into()))?;
    let source_lang = flag_value(args, "--from")
        .or_else(|| preset_opt.as_ref().map(|p| p.source_lang.clone()))
        .unwrap_or_else(|| "auto".into());
    let backend_spec = flag_value(args, "--backend")
        .or_else(|| preset_opt.as_ref().and_then(|p| p.backend_spec.clone()))
        .unwrap_or_else(|| "fake".into());
    let asr_spec = flag_value(args, "--asr").unwrap_or_else(|| {
        if backend_spec == "fake" || backend_spec.starts_with("fake:") {
            "fake"
        } else {
            "parakeet"
        }
        .into()
    });
    let project_id = flag_value(args, "--project")
        .or_else(|| preset_opt.as_ref().map(|p| p.project_id.clone()))
        .unwrap_or_else(|| "batch".into());
    let formality = flag_value(args, "--formality")
        .or_else(|| preset_opt.as_ref().map(|p| p.style.formality.clone()))
        .unwrap_or_else(|| "default".into());
    ut_core::validate_formality(&formality)?;
    let db_path = flag_value(args, "--db").map(PathBuf::from);
    let collision = if has_flag(args, "--resume") && !has_flag(args, "--collision") {
        CollisionPolicy::NextAvailable
    } else {
        parse_collision(args)?
    };
    let extensions: Vec<String> = flag_value(args, "--ext")
        .map(|s| {
            s.split(',')
                .map(|x| x.trim().to_string())
                .filter(|x| !x.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let glossary = if let Some(gp) = flag_value(args, "--glossary") {
        Some(load_glossary_file(&gp, &source_lang, &target_lang)?)
    } else {
        preset_gloss
    };
    let mut style = preset_opt
        .as_ref()
        .map(|p| p.style.clone())
        .unwrap_or_else(|| StyleProfile::default_for(&target_lang));
    style.formality = formality.trim().to_ascii_lowercase();

    let concurrency = parse_concurrency(args)?;

    let opts = BatchJobOptions {
        input_dir: PathBuf::from(input_dir),
        output_dir: PathBuf::from(output_dir),
        recursive: has_flag(args, "--recursive"),
        extensions,
        source_lang,
        target_lang: target_lang.clone(),
        backend_spec,
        asr_spec,
        worker_exe: TranslateJobOptions::default_worker_exe(),
        project_id,
        db_path,
        glossary,
        style,
        collision,
        allow_ffmpeg: has_flag(args, "--allow-ffmpeg"),
        write_receipt_files: has_flag(args, "--receipt"),
        concurrency,
    };
    let limit = flag_value(args, "--limit")
        .map(|s| s.parse::<usize>())
        .transpose()
        .map_err(|_| UtError::Usage("Use a positive integer with --limit.".into()))?;
    let resume = has_flag(args, "--resume");
    if limit.is_some() && !resume {
        return Err(UtError::Usage(
            "Use --resume with --limit so the next run can continue.".into(),
        ));
    }
    let report = run_batch(
        &opts,
        &CancelToken::new(),
        resume,
        limit.unwrap_or(usize::MAX),
    )?;
    if json_mode {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!(
            "Batch {}: {}/{} succeeded, {} failed ({} ms) -> {}",
            if report.pending > 0 {
                "paused"
            } else {
                "finished"
            },
            report.succeeded,
            report.total_files,
            report.failed,
            report.elapsed_ms,
            ut_core::sanitize_terminal_text(&report.output_dir)
        );
        println!("{} reused, {} pending", report.reused, report.pending);
        for f in &report.files {
            println!(
                "  [{}] {}",
                f.status,
                ut_core::sanitize_terminal_text(&f.source_path)
            );
        }
    }
    if report.failed > 0 && (resume || has_flag(args, "--strict")) {
        return Err(UtError::UnsupportedInput {
            code: "BATCH_PARTIAL".into(),
            message: "Some files failed. Inspect the batch report.".into(),
        });
    }
    Ok(())
}

fn print_receipt(receipt: &ut_core::TranslationReceipt, json_mode: bool) -> UtResult<()> {
    if json_mode {
        println!("{}", serde_json::to_string_pretty(receipt)?);
    } else {
        println!(
            "Job {} [{}] -> {}",
            receipt.job_id,
            receipt.status,
            receipt.output_path.as_deref().unwrap_or("(none)")
        );
        println!(
            "  Model: {} ({}, network={}) | Translated: {}/{} (ICE={}, TM={}) | Skipped: {} | Warnings: {} ({} ms)",
            receipt.model.model_id,
            receipt.model.execution_mode,
            receipt.model.network_egress,
            receipt.coverage.translated,
            receipt.coverage.total_segments,
            receipt.coverage.reused_ice,
            receipt.coverage.reused_tm,
            receipt.coverage.skipped,
            receipt.warnings.len(),
            receipt.elapsed_ms
        );
        for w in &receipt.warnings {
            let loc = w
                .locator
                .as_ref()
                .map(|l| format!(" [{}]", ut_core::sanitize_terminal_text(&l.display)))
                .unwrap_or_default();
            println!(
                "  [{:?}]{loc} {}",
                w.code,
                ut_core::sanitize_terminal_text(&w.message)
            );
        }
    }
    Ok(())
}

fn parse_comedy_check_options(args: &[String]) -> UtResult<ut_engine::comedy::ComedyCheckOptions> {
    let gap_ms = match flag_value(args, "--gap-ms") {
        Some(raw) => raw
            .parse::<u32>()
            .map_err(|_| UtError::Usage("Choose --gap-ms between 0 and 5000.".into()))?,
        None => 180,
    };
    let target_seconds = match flag_value(args, "--target-seconds") {
        Some(raw) => Some(raw.parse::<u32>().map_err(|_| {
            UtError::Usage("Choose a positive integer for --target-seconds.".into())
        })?),
        None => None,
    };
    Ok(ut_engine::comedy::ComedyCheckOptions {
        gap_ms,
        keep: flag_value(args, "--keep"),
        setup: flag_value(args, "--setup"),
        target_seconds,
        expect_dialogue: has_flag(args, "--dialogue"),
    })
}

fn parse_comedy_guard_options(args: &[String]) -> ut_engine::comedy::ComedyGuardOptions {
    let split_list = |flag: &str| -> Vec<String> {
        flag_values(args, flag)
            .into_iter()
            .flat_map(|raw| {
                raw.split([',', '、'])
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
            })
            .collect()
    };
    ut_engine::comedy::ComedyGuardOptions {
        brief_path: flag_value(args, "--brief").map(PathBuf::from),
        audience: flag_value(args, "--audience"),
        protected_facts: split_list("--protected-fact"),
        pun_sources: split_list("--pun-source"),
    }
}

fn cmd_comedy_check(args: &[String], json_mode: bool) -> UtResult<()> {
    let file = positional(args, 0).ok_or_else(|| {
        UtError::Usage("comedy check requires a script or .utset file path.".into())
    })?;
    let opts = parse_comedy_check_options(args)?;
    let guard_opts = parse_comedy_guard_options(args);
    let (report, kind) =
        ut_engine::comedy::check_file_with_guard(Path::new(&file), &opts, &guard_opts)?;
    if json_mode {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        let kind_label = kind.as_deref().unwrap_or("script");
        let sr = &report.script_report;
        println!(
            "Comedy {kind_label}: {} beats (A={}, B={}, solo={}), ~{:.1} s ({} ms speech + {} ms pauses)",
            sr.beats_count,
            sr.role_a_count,
            sr.role_b_count,
            sr.unassigned_role_count,
            sr.estimated_seconds,
            sr.estimated_speech_ms,
            sr.total_pause_ms,
        );
        println!("  {}", sr.estimate_note);
        if let Some(bg) = &report.brief_guard {
            let status = if bg.passed { "passed" } else { "warnings" };
            println!(
                "  brief guard ({:?}, audience={}): {status} (missing_facts={}, boundary_violations={})",
                bg.format,
                ut_core::sanitize_terminal_text(&bg.audience),
                bg.missing_protected_facts.len(),
                bg.boundary_violations.len(),
            );
        }
        if let Some(sb) = &report.storyboard_report {
            let status = if sb.passed { "passed" } else { "warnings" };
            println!(
                "  storyboard '{}': {} ({} beats, {:.2} s, max_cps={:.2}, warnings={})",
                ut_core::sanitize_terminal_text(&sb.title),
                status,
                sb.beats_count,
                sb.total_seconds,
                sb.max_caption_cps,
                sb.warnings.len(),
            );
            for w in &sb.warnings {
                let beat = w
                    .beat_index
                    .map(|i| format!(" [beat {i}]"))
                    .unwrap_or_default();
                println!(
                    "  storyboard warning ({}{}): {}",
                    w.code,
                    beat,
                    ut_core::sanitize_terminal_text(&w.message)
                );
            }
        }
        if sr.warnings.is_empty() {
            println!("  0 warnings.");
        } else {
            for w in &sr.warnings {
                let beat = w
                    .beat_index
                    .map(|i| format!(" [beat {i}]"))
                    .unwrap_or_default();
                println!(
                    "  warning ({}{}): {}",
                    w.code,
                    beat,
                    ut_core::sanitize_terminal_text(&w.message)
                );
            }
        }
    }
    Ok(())
}

fn cmd_comedy_diff(args: &[String], json_mode: bool) -> UtResult<()> {
    let before = positional(args, 0).ok_or_else(|| {
        UtError::Usage("comedy diff requires <before.txt|.utset> <after.txt|.utset>.".into())
    })?;
    let after = positional(args, 1).ok_or_else(|| {
        UtError::Usage("comedy diff requires <before.txt|.utset> <after.txt|.utset>.".into())
    })?;
    let opts = parse_comedy_check_options(args)?;
    let report = ut_engine::comedy::diff_files(Path::new(&before), Path::new(&after), &opts)?;
    if json_mode {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!(
            "Comedy diff: {} -> {} beats ({} unchanged, {} retimed, {} reworded, +{} added, -{} removed) | audio cache: {} reused, {} rerender | est delta {:+} ms",
            report.before_beats,
            report.after_beats,
            report.unchanged_count,
            report.retimed_count,
            report.reworded_count,
            report.added_count,
            report.removed_count,
            report.reusable_audio_beats,
            report.rerender_audio_beats,
            report.estimated_delta_ms,
        );
        if let Some(cb) = &report.callback_warning {
            println!(
                "  callback warning ({}): {}",
                cb.code,
                ut_core::sanitize_terminal_text(&cb.message)
            );
        }
        if let Some(sb_repair) = &report.storyboard_repair {
            println!(
                "  storyboard repair: passed={} (untouched_preserved={}, digests_identical={}, earlier_vtt_identical={}, voice_continuity={})",
                sb_repair.passed,
                sb_repair.untouched_beats_preserved,
                sb_repair.untouched_digests_identical,
                sb_repair.earlier_vtt_cues_byte_identical,
                sb_repair.voice_continuity_preserved,
            );
        }
        for c in report
            .changes
            .iter()
            .filter(|c| c.kind != ut_engine::comedy::BeatDiffKind::Unchanged)
        {
            println!(
                "  beat {} [{:?}, audio_reused={}]: {} -> {}",
                c.beat_index,
                c.kind,
                c.audio_reused,
                ut_core::sanitize_terminal_text(c.before_display.as_deref().unwrap_or("-")),
                ut_core::sanitize_terminal_text(c.after_display.as_deref().unwrap_or("-")),
            );
        }
    }
    Ok(())
}

fn cmd_comedy_repair(args: &[String], json_mode: bool) -> UtResult<()> {
    let file = positional(args, 0).ok_or_else(|| {
        UtError::Usage(
            "comedy repair requires <file.utset> --beat-id <id> --text <line> [--out <repaired.utset>] [--vtt-out <captions.vtt>] [--json].".into(),
        )
    })?;
    let beat_id = flag_value(args, "--beat-id")
        .ok_or_else(|| UtError::Usage("comedy repair requires --beat-id <id>.".into()))?;
    let new_line = flag_value(args, "--text")
        .ok_or_else(|| UtError::Usage("comedy repair requires --text <localized-line>.".into()))?;
    let opts = parse_comedy_check_options(args)?;
    let (repaired_utset, report) = ut_engine::short_film::repair_single_beat_in_utset_file(
        Path::new(&file),
        &beat_id,
        &new_line,
        &opts,
    )?;

    let out_written = if let Some(out_path) = flag_value(args, "--out") {
        let mut pretty = serde_json::to_string_pretty(&repaired_utset)?;
        pretty.push('\n');
        write_copy(&out_path, pretty)?;
        Some(out_path)
    } else {
        None
    };
    let vtt_written = if let Some(vtt_path) = flag_value(args, "--vtt-out") {
        write_copy(&vtt_path, &report.after_report.webvtt)?;
        Some(vtt_path)
    } else {
        None
    };

    if json_mode {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "schema_version": ut_core::SCHEMA_VERSION,
                "repaired_utset_path": out_written,
                "webvtt_path": vtt_written,
                "repair_report": report,
            }))?
        );
    } else {
        println!(
            "Comedy repair beat '{}': passed={} | untouched_preserved={} | digests_identical={} | earlier_vtt_identical={} | audio reuse {}/{}",
            beat_id,
            report.passed,
            report.untouched_beats_preserved,
            report.untouched_digests_identical,
            report.earlier_vtt_cues_byte_identical,
            report.reusable_audio_beats,
            report.after_beats,
        );
        for w in &report.warnings {
            println!(
                "  warning ({}): {}",
                w.code,
                ut_core::sanitize_terminal_text(&w.message)
            );
        }
    }
    Ok(())
}

fn cmd_assist(cmd: &str, args: &[String], json_mode: bool) -> UtResult<()> {
    if cmd == "comedy" && args.first().map(String::as_str) == Some("check") {
        return cmd_comedy_check(&args[1..], json_mode);
    }
    if cmd == "comedy" && args.first().map(String::as_str) == Some("diff") {
        return cmd_comedy_diff(&args[1..], json_mode);
    }
    if cmd == "comedy" && args.first().map(String::as_str) == Some("repair") {
        return cmd_comedy_repair(&args[1..], json_mode);
    }
    use ut_engine::assistant::{self, AssistantRequest, ComedyFormat, Purpose, TutorTools};
    let backend = flag_value(args, "--backend")
        .ok_or_else(|| UtError::Usage("Choose --backend ollama:<model>.".into()))?;
    let mut input = positional(args, 0).unwrap_or_default();
    let mut image = None;
    if let Some(p) = flag_value(args, "--file") {
        let path = Path::new(&p);
        if !input.is_empty() {
            return Err(UtError::Usage("Choose a file or text.".into()));
        }
        if path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("png"))
        {
            let mut bytes = Vec::new();
            fs::File::open(path)?
                .take(ut_engine::vision::MAX_PNG as u64 + 1)
                .read_to_end(&mut bytes)?;
            image = Some(assistant::picture(&bytes)?);
        } else {
            input = assistant::file_text(path)?;
        }
    }
    for flag in ["--tool-budget", "--tool-model", "--keep", "--out"] {
        if has_flag(args, flag) && flag_value(args, flag).is_none() {
            return Err(UtError::Usage(format!("Missing value for {flag}")));
        }
    }
    let mut tools = TutorTools::default();
    if let Some(n) = flag_value(args, "--tool-budget") {
        if cmd != "tutor" {
            return Err(UtError::Usage("--tool-budget applies to the tutor.".into()));
        }
        tools.max_calls = n
            .parse()
            .map_err(|_| UtError::Usage("Choose --tool-budget 0 to 6.".into()))?;
    }
    tools.translator = flag_value(args, "--tool-model");
    let req = AssistantRequest {
        tools: tools.clone(),
        keep: flag_value(args, "--keep").unwrap_or_default(),
        purpose: if cmd == "joke" {
            Purpose::Joke
        } else if cmd == "comedy" {
            Purpose::Comedy(match flag_value(args, "--format").as_deref() {
                Some("angles") => ComedyFormat::Angles,
                Some("adapt") => ComedyFormat::Adapt,
                Some("dialogue") => ComedyFormat::Dialogue,
                Some("minute") => ComedyFormat::Minute,
                Some("set") => ComedyFormat::Set,
                None if !has_flag(args, "--format") => ComedyFormat::Minute,
                _ => {
                    return Err(UtError::Usage(
                        "Choose --format angles, adapt, dialogue, minute or set.".into(),
                    ));
                }
            })
        } else {
            Purpose::Tutor
        },
        input,
        image,
        source: flag_value(args, "--from").unwrap_or_else(|| "auto".into()),
        target: flag_value(args, "--to").ok_or_else(|| UtError::Usage("Choose --to.".into()))?,
        audience: flag_value(args, "--audience").unwrap_or_default(),
        previous: flag_value(args, "--previous").unwrap_or_default(),
        feedback: flag_value(args, "--feedback").unwrap_or_default(),
    };
    let result = assistant::run(
        req,
        &backend,
        &TranslateJobOptions::default_worker_exe(),
        &CancelToken::new(),
    )?;
    if cmd == "comedy"
        && let Some(path) = flag_value(args, "--out")
    {
        let path = Path::new(&path);
        let staged =
            StagedOutput::write_bytes(path, &ut_core::JobId::new(), result.text.as_bytes())?;
        if let Err(error) = commit_staged_file(&staged.staged_path, path, CollisionPolicy::Fail) {
            let _ = fs::remove_file(&staged.staged_path);
            return Err(error);
        }
    }
    if json_mode {
        println!(
            "{}",
            serde_json::json!({"schema_version":1,"purpose":cmd,"backend":backend,"answer":result.text,"steps":result.steps,"tutor_tools":(cmd=="tutor").then_some(&tools)})
        );
    } else {
        println!("{}", ut_core::sanitize_terminal_text(&result.text));
    }
    Ok(())
}

fn cmd_image(args: &[String], json_mode: bool) -> UtResult<()> {
    let file = positional(args, 0).ok_or_else(|| UtError::Usage("Choose a PNG file.".into()))?;
    let from = flag_value(args, "--from").unwrap_or_else(|| "auto".into());
    let to = flag_value(args, "--to").ok_or_else(|| UtError::Usage("Supply --to.".into()))?;
    let backend = flag_value(args, "--backend").ok_or_else(|| {
        UtError::Usage("Choose --backend index:q4, index:q6 or ollama:<vision model>.".into())
    })?;
    let mut bytes = Vec::new();
    fs::File::open(&file)?
        .take(ut_engine::vision::MAX_PNG as u64 + 1)
        .read_to_end(&mut bytes)?;
    let timer = std::time::Instant::now();
    let (translation, model) = ut_engine::vision::translate_image(
        &bytes,
        &from,
        &to,
        &backend,
        &TranslateJobOptions::default_worker_exe(),
        &CancelToken::new(),
    )?;
    let elapsed = timer.elapsed().as_millis();
    if let Some(path) = flag_value(args, "--out") {
        let staged = StagedOutput::write_bytes(
            Path::new(&path),
            &ut_core::JobId::new(),
            translation.as_bytes(),
        )?;
        commit_staged_or_cleanup(&staged, Path::new(&path), CollisionPolicy::Fail)?;
    }
    if json_mode {
        println!(
            "{}",
            serde_json::json!({"schema_version":1,"source_sha256":ut_core::sha256_bytes(&bytes),"translation":translation,"model":model,"from":from,"to":to,"elapsed_ms":elapsed,"review_required":true})
        );
    } else {
        println!("{}", ut_core::sanitize_terminal_text(&translation));
    }
    Ok(())
}

fn cmd_text(args: &[String], json_mode: bool) -> UtResult<()> {
    let raw_pos = positional(args, 0);
    let text = match raw_pos.as_deref() {
        Some("-") | None => {
            const MAX_STDIN_BYTES: u64 = 4 * 1024 * 1024;
            let mut buf = Vec::new();
            std::io::stdin()
                .take(MAX_STDIN_BYTES + 1)
                .read_to_end(&mut buf)?;
            if buf.len() as u64 > MAX_STDIN_BYTES {
                return Err(UtError::SecurityRefusal {
                    code: "STDIN_TOO_LARGE".into(),
                    message: "Stdin input exceeded 4 MiB safety limit".into(),
                });
            }
            let s = String::from_utf8(buf)
                .map_err(|_| UtError::Usage("Stdin text must be valid UTF-8".into()))?;
            let trimmed = s.trim_end_matches(['\r', '\n']).to_string();
            if trimmed.is_empty() {
                return Err(UtError::Usage(
                    "text requires a string argument or UTF-8 input on stdin".into(),
                ));
            }
            trimmed
        }
        Some(s) => s.to_string(),
    };

    let loaded_preset = match flag_value(args, "--preset") {
        Some(p) => Some(load_preset_file(&p)?),
        None => None,
    };
    let (preset_opt, preset_gloss) = match loaded_preset {
        Some((p, g)) => (Some(p), g),
        None => (None, None),
    };
    let target_lang = flag_value(args, "--to")
        .or_else(|| preset_opt.as_ref().map(|p| p.target_lang.clone()))
        .ok_or_else(|| UtError::Usage("text requires --to <lang> (or --preset <file>)".into()))?;
    let source_lang = flag_value(args, "--from")
        .or_else(|| preset_opt.as_ref().map(|p| p.source_lang.clone()))
        .unwrap_or_else(|| "en".into());
    let backend = flag_value(args, "--backend")
        .or_else(|| preset_opt.as_ref().and_then(|p| p.backend_spec.clone()))
        .unwrap_or_else(|| "fake".into());
    let formality = flag_value(args, "--formality")
        .or_else(|| preset_opt.as_ref().map(|p| p.style.formality.clone()))
        .unwrap_or_else(|| "default".into());
    ut_core::validate_formality(&formality)?;
    let glossary = if let Some(gp) = flag_value(args, "--glossary") {
        Some(load_glossary_file(&gp, &source_lang, &target_lang)?)
    } else {
        preset_gloss
    };
    let mut style = preset_opt
        .as_ref()
        .map(|p| p.style.clone())
        .unwrap_or_else(|| StyleProfile::default_for(&target_lang));
    style.formality = formality.trim().to_ascii_lowercase();

    let (translated, warnings, model) = translate_text(
        &text,
        &source_lang,
        &target_lang,
        &backend,
        &TranslateJobOptions::default_worker_exe(),
        glossary.as_ref(),
        &style,
        &CancelToken::new(),
    )?;

    let written_out = if let Some(out_path_str) = flag_value(args, "--out") {
        let collision = parse_collision(args)?;
        let out_path = PathBuf::from(&out_path_str);
        let staged =
            StagedOutput::write_bytes(&out_path, &ut_core::JobId::new(), translated.as_bytes())?;
        let final_path = commit_staged_or_cleanup(&staged, &out_path, collision)?;
        Some(final_path.display().to_string())
    } else {
        None
    };

    if json_mode {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "schema_version": ut_core::SCHEMA_VERSION,
                "source": text,
                "translation": translated,
                "output_path": written_out,
                "model": model,
                "warnings": warnings,
            }))?
        );
    } else {
        if let Some(p) = written_out {
            println!("Saved translated text -> {p}");
        } else {
            println!("{}", ut_core::sanitize_terminal_text(&translated));
        }
        for w in warnings {
            eprintln!(
                "warn [{:?}]: {}",
                w.code,
                ut_core::sanitize_terminal_text(&w.message)
            );
        }
    }
    Ok(())
}

fn cmd_transcribe(args: &[String], json_mode: bool) -> UtResult<()> {
    let input = positional(args, 0)
        .ok_or_else(|| UtError::Usage("transcribe requires an audio file path".into()))?;
    let out = flag_value(args, "--out").ok_or_else(|| {
        UtError::Usage(
            "transcribe requires --out <file.srt|file.vtt|file.ut-transcript.json>".into(),
        )
    })?;
    let source_lang = flag_value(args, "--from").unwrap_or_else(|| "en".into());
    let asr_spec = flag_value(args, "--asr").unwrap_or_else(|| "parakeet".into());
    let (transcript, written) = transcribe_audio_file(
        Path::new(&input),
        Path::new(&out),
        &source_lang,
        &asr_spec,
        has_flag(args, "--allow-ffmpeg"),
    )?;
    if json_mode {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "schema_version": ut_core::SCHEMA_VERSION,
                "output_path": written.display().to_string(),
                "transcript": transcript,
            }))?
        );
    } else {
        println!(
            "Transcribed {} ({} ms, {} units, {} warnings) -> {}",
            input,
            transcript.duration_ms,
            transcript.units.len(),
            transcript.warnings.len(),
            written.display()
        );
    }
    Ok(())
}

// Destructive commands must never ignore a scope option or an extra target.
fn deletion_target<'a>(args: &'a [String], usage: &str, allow_db: bool) -> UtResult<&'a str> {
    let invalid = || UtError::Usage(usage.to_owned());
    let mut target = None;
    let mut seen_db = false;
    let mut literal = false;
    let mut it = args.iter().map(String::as_str);
    while let Some(arg) = it.next() {
        if !literal {
            match arg {
                "--" => {
                    literal = true;
                    continue;
                }
                "--json" => continue,
                _ if allow_db && !seen_db && (arg == "--db" || arg.starts_with("--db=")) => {
                    let path = arg
                        .strip_prefix("--db=")
                        .or_else(|| it.next())
                        .ok_or_else(invalid)?;
                    if path.trim().is_empty() {
                        return Err(invalid());
                    }
                    seen_db = true;
                    continue;
                }
                _ if arg.starts_with('-') => return Err(invalid()),
                _ => {}
            }
        }
        if arg.trim().is_empty() || target.replace(arg).is_some() {
            return Err(invalid());
        }
    }
    target.ok_or_else(invalid)
}

fn validate_purge_db_path(db_path: &Path) -> UtResult<PathBuf> {
    ut_store::validate_purge_db_path(db_path)
}

enum JobsPurgeMode {
    Preview,
    ConfirmToken(String),
    ConfirmInteractive,
}

struct JobsPurgeRequest<'a> {
    project_id: &'a str,
    db_override: Option<PathBuf>,
    mode: JobsPurgeMode,
}

fn parse_jobs_purge_args<'a>(args: &'a [String]) -> UtResult<JobsPurgeRequest<'a>> {
    const USAGE: &str = "jobs purge <project_id> (--preview | --confirm-token <sha256> | --confirm-interactive) [--db <path>] [--json]";
    let invalid = || UtError::Usage(USAGE.to_owned());
    let mut target: Option<&'a str> = None;
    let mut db_override: Option<PathBuf> = None;
    let mut mode: Option<JobsPurgeMode> = None;
    let mut literal = false;
    let mut it = args.iter().map(String::as_str);

    while let Some(arg) = it.next() {
        if !literal {
            match arg {
                "--" => {
                    literal = true;
                    continue;
                }
                "--json" => continue,
                "--preview" => {
                    if mode.is_some() {
                        return Err(invalid());
                    }
                    mode = Some(JobsPurgeMode::Preview);
                    continue;
                }
                "--confirm-interactive" => {
                    if mode.is_some() {
                        return Err(invalid());
                    }
                    mode = Some(JobsPurgeMode::ConfirmInteractive);
                    continue;
                }
                _ if arg == "--confirm-token" || arg.starts_with("--confirm-token=") => {
                    if mode.is_some() {
                        return Err(invalid());
                    }
                    let token = arg
                        .strip_prefix("--confirm-token=")
                        .or_else(|| it.next())
                        .ok_or_else(invalid)?;
                    if token.trim().is_empty() {
                        return Err(invalid());
                    }
                    mode = Some(JobsPurgeMode::ConfirmToken(token.to_string()));
                    continue;
                }
                _ if arg == "--db" || arg.starts_with("--db=") => {
                    if db_override.is_some() {
                        return Err(invalid());
                    }
                    let path = arg
                        .strip_prefix("--db=")
                        .or_else(|| it.next())
                        .ok_or_else(invalid)?;
                    if path.trim().is_empty() {
                        return Err(invalid());
                    }
                    db_override = Some(PathBuf::from(path));
                    continue;
                }
                _ if arg.starts_with('-') => return Err(invalid()),
                _ => {}
            }
        }
        if arg.trim().is_empty() || target.replace(arg).is_some() {
            return Err(invalid());
        }
    }

    let project_id = target.ok_or_else(invalid)?;
    let Some(mode) = mode else {
        return Err(UtError::Usage(format!(
            "Refusing unconfirmed `jobs purge` for project '{project_id}'. Database was neither modified nor created. Inspect scope first with `translator jobs purge {project_id} --preview`, then confirm with `--confirm-token <token>` or `--confirm-interactive`."
        )));
    };
    Ok(JobsPurgeRequest {
        project_id,
        db_override,
        mode,
    })
}

fn format_cli_db_arg(canon_db: &Path) -> String {
    let raw = canon_db.display().to_string();
    #[cfg(windows)]
    if let Some(rest) = raw.strip_prefix(r"\\?\")
        && rest.as_bytes().get(1) == Some(&b':')
    {
        return rest.to_string();
    }
    raw
}

fn quote_cli_arg(arg: &str) -> String {
    if !arg.is_empty()
        && !arg
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '$' | '`'))
    {
        return arg.to_string();
    }
    let escaped = arg.replace('"', "\\\"");
    format!("\"{escaped}\"")
}

fn print_purge_preview(
    out: &mut impl Write,
    preview: &ProjectPurgePreview,
    next_command: Option<&str>,
) -> UtResult<()> {
    let safe_proj = ut_core::sanitize_terminal_text(&preview.project_id);
    let safe_db = ut_core::sanitize_terminal_text(&preview.db_path);
    writeln!(out, "Purge Preview (read-only; nothing deleted)")?;
    writeln!(out, "  Project ID: {safe_proj}")?;
    writeln!(out, "  Database:   {safe_db}")?;
    writeln!(
        out,
        "  To remove:  projects={}, jobs={}, doc_revisions={}, segments={}, glossaries={}, tm_stores={}, tm_entries={}, qa_suppressions={}, tkg_entities={}, tkg_edges={}",
        preview.remove.projects,
        preview.remove.jobs,
        preview.remove.doc_revisions,
        preview.remove.segments,
        preview.remove.glossaries,
        preview.remove.tm_stores,
        preview.remove.tm_entries,
        preview.remove.qa_suppressions,
        preview.remove.tkg_entities,
        preview.remove.tkg_edges,
    )?;
    if !preview.job_ids.is_empty() {
        writeln!(out, "  Job IDs:    {}", preview.job_ids.join(", "))?;
    }
    writeln!(
        out,
        "  Retained:   other_projects={}, other_jobs={}, other_doc_revisions={}, other_tm_entries={}, original_source_files_retained={}",
        preview.retained.other_projects,
        preview.retained.other_jobs,
        preview.retained.other_doc_revisions,
        preview.retained.other_tm_entries,
        preview.retained.original_source_files_retained,
    )?;
    writeln!(
        out,
        "  Consequences: {}",
        ut_core::sanitize_terminal_text(&preview.consequences)
    )?;
    writeln!(
        out,
        "  Undo/Retention: {}",
        ut_core::sanitize_terminal_text(&preview.undo_and_retention)
    )?;
    writeln!(out, "  Confirm token: {}", preview.scope_fingerprint)?;
    if let Some(cmd) = next_command {
        writeln!(
            out,
            "  Confirm with: {}",
            ut_core::sanitize_terminal_text(cmd)
        )?;
    }
    Ok(())
}

fn print_purged_result(preview: &ProjectPurgePreview, json_mode: bool) -> UtResult<()> {
    if json_mode {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "schema_version": ut_core::SCHEMA_VERSION,
                "ok": true,
                "mode": "purged",
                "purged_project": preview.project_id,
                "db_path": preview.db_path,
                "scope_fingerprint": preview.scope_fingerprint,
                "preview": preview,
            }))?
        );
    } else {
        println!(
            "Purged project '{}' from {} (removed {} job(s), {} doc revision(s), {} TM entry/entries; retained {} other project(s), {} other job(s), and all original files on disk).",
            ut_core::sanitize_terminal_text(&preview.project_id),
            ut_core::sanitize_terminal_text(&preview.db_path),
            preview.remove.jobs,
            preview.remove.doc_revisions,
            preview.remove.tm_entries,
            preview.retained.other_projects,
            preview.retained.other_jobs,
        );
    }
    Ok(())
}

fn cmd_jobs_purge(args: &[String], json_mode: bool) -> UtResult<()> {
    let req = parse_jobs_purge_args(args)?;
    let db_path = req.db_override.unwrap_or_else(default_db_path);
    match req.mode {
        JobsPurgeMode::Preview => {
            let canon_db = validate_purge_db_path(&db_path)?;
            let store = UtStore::open(&canon_db)?;
            let preview = store.preview_project_purge(req.project_id, &canon_db)?;
            if !preview.exists {
                return Err(UtError::SecurityRefusal {
                    code: "PURGE_PROJECT_NOT_FOUND".into(),
                    message: format!(
                        "Project '{}' was not found in '{}'.",
                        req.project_id, preview.db_path
                    ),
                });
            }
            let cli_db = format_cli_db_arg(&canon_db);
            let next_command = format!(
                "translator jobs purge {} --db {} --confirm-token {}",
                quote_cli_arg(&preview.project_id),
                quote_cli_arg(&cli_db),
                preview.scope_fingerprint
            );
            if json_mode {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "schema_version": ut_core::SCHEMA_VERSION,
                        "ok": true,
                        "mode": "preview",
                        "preview": preview,
                        "confirm_token": preview.scope_fingerprint,
                        "next_command": next_command,
                    }))?
                );
            } else {
                let mut out = std::io::stdout().lock();
                print_purge_preview(&mut out, &preview, Some(&next_command))?;
            }
            Ok(())
        }
        JobsPurgeMode::ConfirmToken(token) => {
            let canon_db = validate_purge_db_path(&db_path)?;
            let mut store = UtStore::open(&canon_db)?;
            let purged = store.purge_project_if_fingerprint(req.project_id, &canon_db, &token)?;
            print_purged_result(&purged, json_mode)
        }
        JobsPurgeMode::ConfirmInteractive => {
            if !std::io::stdin().is_terminal() {
                return Err(UtError::Usage(
                    "jobs purge --confirm-interactive requires an interactive terminal (TTY). Inspect with `--preview` and authorize non-interactively with `--confirm-token <token>`.".into(),
                ));
            }
            let canon_db = validate_purge_db_path(&db_path)?;
            let mut store = UtStore::open(&canon_db)?;
            let preview = store.preview_project_purge(req.project_id, &canon_db)?;
            if !preview.exists {
                return Err(UtError::SecurityRefusal {
                    code: "PURGE_PROJECT_NOT_FOUND".into(),
                    message: format!(
                        "Project '{}' was not found in '{}'.",
                        req.project_id, preview.db_path
                    ),
                });
            }
            if json_mode {
                let mut err_out = std::io::stderr().lock();
                print_purge_preview(&mut err_out, &preview, None)?;
                write!(
                    err_out,
                    "Type exact project ID '{}' to confirm irreversible deletion: ",
                    ut_core::sanitize_terminal_text(req.project_id)
                )?;
                err_out.flush()?;
            } else {
                let mut out = std::io::stdout().lock();
                print_purge_preview(&mut out, &preview, None)?;
                write!(
                    out,
                    "Type exact project ID '{}' to confirm irreversible deletion: ",
                    ut_core::sanitize_terminal_text(req.project_id)
                )?;
                out.flush()?;
            }
            let mut entered = String::new();
            std::io::stdin().read_line(&mut entered)?;
            if entered.trim_end_matches(['\r', '\n']) != req.project_id {
                return Err(UtError::SecurityRefusal {
                    code: "PURGE_CONFIRMATION_REFUSED".into(),
                    message: format!(
                        "Confirmation refused: entered project ID did not match '{}'; zero rows deleted.",
                        req.project_id
                    ),
                });
            }
            let purged = store.purge_project_if_fingerprint(
                req.project_id,
                &canon_db,
                &preview.scope_fingerprint,
            )?;
            print_purged_result(&purged, json_mode)
        }
    }
}

fn cmd_jobs(args: &[String], json_mode: bool) -> UtResult<()> {
    let sub = args.first().map(String::as_str).unwrap_or("list");
    if sub == "purge" {
        return cmd_jobs_purge(&args[1..], json_mode);
    }
    let db_path = flag_value(args, "--db")
        .map(PathBuf::from)
        .unwrap_or_else(default_db_path);
    match sub {
        "list" => {
            let store = UtStore::open(&db_path)?;
            let jobs = store.list_jobs(50)?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&jobs)?);
            } else {
                for j in jobs {
                    println!(
                        "{}  [{}]  {} ({}->{})  model={}",
                        j.job_id, j.state, j.source_path, j.source_lang, j.target_lang, j.model_id
                    );
                }
            }
            Ok(())
        }
        "resume" => {
            let job_id = positional(&args[1..], 0)
                .ok_or_else(|| UtError::Usage("jobs resume requires <job_id>".into()))?;
            let backend = flag_value(args, "--backend");
            let collision = parse_collision(args)?;
            let receipt = resume_job(
                &job_id,
                &db_path,
                &TranslateJobOptions::default_worker_exe(),
                backend.as_deref(),
                None,
                collision,
                &CancelToken::new(),
            )?;
            print_receipt(&receipt, json_mode)?;
            Ok(())
        }
        "retry-save" => {
            let job_id = positional(&args[1..], 0)
                .ok_or_else(|| UtError::Usage("jobs retry-save requires <job_id>".into()))?;
            let path = retry_save_job(&job_id, &db_path, parse_collision(args)?)?;
            if json_mode {
                println!(
                    "{}",
                    serde_json::json!({"ok": true, "output_path": path.display().to_string()})
                );
            } else {
                println!("Saved staged output -> {}", path.display());
            }
            Ok(())
        }
        other => Err(UtError::Usage(format!(
            "unknown jobs subcommand '{other}' (expected list|resume|retry-save|purge)"
        ))),
    }
}

fn cmd_tm(args: &[String], json_mode: bool) -> UtResult<()> {
    let sub = args.first().map(String::as_str).unwrap_or("stats");
    let db_path = flag_value(args, "--db")
        .map(PathBuf::from)
        .unwrap_or_else(default_db_path);
    let project_id = flag_value(args, "--project").unwrap_or_else(|| "default".into());
    match sub {
        "import" => {
            let file = positional(&args[1..], 0)
                .ok_or_else(|| UtError::Usage("tm import requires <file.tmx>".into()))?;
            let src = flag_value(args, "--from").unwrap_or_else(|| "en".into());
            let tgt = flag_value(args, "--to").unwrap_or_else(|| "de".into());
            let style = StyleProfile::default_for(&tgt);
            let xml = read_bounded_utf8_file(Path::new(&file), 32 * 1024 * 1024, "TMX file")?;
            let mut store = UtStore::open(&db_path)?;
            store.ensure_project(&project_id, &project_id, &src, &tgt, &style)?;
            let n = store.import_tmx_14b(&project_id, &xml, &src, &tgt, &style.hash().0)?;
            if json_mode {
                println!(
                    "{}",
                    serde_json::json!({"ok": true, "project": project_id, "imported_units": n, "provenance": "ImportedExternal"})
                );
            } else {
                println!(
                    "Imported {n} TMX unit(s) into project '{project_id}' as ImportedExternal"
                );
            }
            Ok(())
        }
        "export" => {
            let src = flag_value(args, "--from").unwrap_or_else(|| "en".into());
            let tgt = flag_value(args, "--to").unwrap_or_else(|| "de".into());
            let store = UtStore::open(&db_path)?;
            let tmx = store.export_tmx_14b(&project_id, &src, &tgt)?;
            if let Some(out) = flag_value(args, "--out") {
                write_copy(&out, &tmx)?;
                println!("Exported TMX 1.4b for project '{project_id}' -> {out}");
            } else {
                print!("{tmx}");
            }
            Ok(())
        }
        "stats" => {
            let store = UtStore::open(&db_path)?;
            let (total, human, imported) = store.tm_stats(&project_id)?;
            if json_mode {
                println!(
                    "{}",
                    serde_json::json!({
                        "project": project_id,
                        "total_entries": total,
                        "human_approved": human,
                        "imported_external": imported,
                    })
                );
            } else {
                println!(
                    "Project '{project_id}' TM: total={total} (HumanApproved={human}, ImportedExternal={imported})"
                );
            }
            Ok(())
        }
        other => Err(UtError::Usage(format!(
            "unknown tm subcommand '{other}' (expected import|export|stats)"
        ))),
    }
}

fn cmd_models(args: &[String], json_mode: bool) -> UtResult<()> {
    let sub = args.first().map(String::as_str).unwrap_or("list");
    let reg = ModelRegistry::open(ModelRegistry::default_root())?;
    match sub {
        "list" => {
            let packs = reg.list_packs()?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&packs)?);
            } else if packs.is_empty() {
                println!(
                    "No local model packs installed. Use `translator models import <pack_id> <file>` explicitly."
                );
            } else {
                for p in packs {
                    println!(
                        "{} v{} [{}] ({})",
                        p.pack_id, p.version, p.backend, p.license_spdx
                    );
                }
            }
            Ok(())
        }
        "import" => {
            let pack_id = positional(&args[1..], 0)
                .ok_or_else(|| UtError::Usage("models import requires <pack_id> <file>".into()))?;
            let file = positional(&args[1..], 1)
                .ok_or_else(|| UtError::Usage("models import requires <pack_id> <file>".into()))?;
            let version = flag_value(args, "--version").unwrap_or_else(|| "1.0.0".into());
            let license = flag_value(args, "--license").unwrap_or_else(|| "NOASSERTION".into());
            let backend = flag_value(args, "--backend").unwrap_or_else(|| "llama_gguf".into());
            let pairs: Vec<String> = flag_value(args, "--pairs")
                .map(|s| {
                    s.split(',')
                        .map(|p| p.trim().to_string())
                        .filter(|p| !p.is_empty())
                        .collect()
                })
                .filter(|v: &Vec<String>| !v.is_empty())
                .unwrap_or_default();
            let min_ram_gb: u64 = match flag_value(args, "--min-ram-gb") {
                Some(raw) => raw.parse::<u64>().map_err(|_| {
                    UtError::Usage(format!(
                        "invalid --min-ram-gb '{raw}' (expected integer GiB)"
                    ))
                })?,
                None => 0,
            };
            let m = reg.import_local_file(
                &pack_id,
                &version,
                &backend,
                &license,
                pairs,
                min_ram_gb.saturating_mul(1024 * 1024 * 1024),
                Path::new(&file),
            )?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&m)?);
            } else {
                println!(
                    "Imported {} v{} (sha256: {})",
                    m.pack_id,
                    m.version,
                    m.files[0].sha256.short()
                );
            }
            Ok(())
        }
        "verify" => {
            let reports = reg.verify_all()?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&reports)?);
            } else {
                for r in &reports {
                    println!("{} v{}: verified={}", r.pack_id, r.version, r.verified);
                }
            }
            if reports.iter().any(|r| !r.verified) {
                return Err(UtError::SecurityRefusal {
                    code: "MODEL_VERIFY_FAILED".into(),
                    message: "One or more installed model blobs failed SHA-256 verification".into(),
                });
            }
            Ok(())
        }
        "remove" => {
            let pack_id = deletion_target(
                &args[1..],
                "models remove <pack_id> [--json] removes all versions",
                false,
            )?;
            let gced = reg.remove_pack(pack_id)?;
            if json_mode {
                println!(
                    "{}",
                    serde_json::json!({"ok": true, "removed_pack": pack_id, "blobs_gced": gced})
                );
            } else {
                println!("Removed pack '{pack_id}' ({gced} unreferenced blob(s) deleted)");
            }
            Ok(())
        }
        other => Err(UtError::Usage(format!(
            "unknown models subcommand '{other}'"
        ))),
    }
}

fn cmd_glossary(args: &[String], json_mode: bool) -> UtResult<()> {
    let sub = args.first().map(String::as_str).unwrap_or("");
    let src = flag_value(args, "--from").unwrap_or_else(|| "en".into());
    let tgt = flag_value(args, "--to").unwrap_or_else(|| "de".into());
    match sub {
        "convert" => {
            let input = positional(&args[1..], 0)
                .ok_or_else(|| UtError::Usage("glossary convert requires input file".into()))?;
            let fmt = flag_value(args, "--format").unwrap_or_else(|| "tbx".into());
            let g = load_glossary_file(&input, &src, &tgt)?;
            match fmt.as_str() {
                "tbx" => print!("{}", g.to_tbx_basic(&src)),
                "csv" => print!("{}", g.to_csv(&src, &tgt)),
                other => return Err(UtError::Usage(format!("unsupported glossary format '{other}'"))),
            }
            Ok(())
        }
        "import" => {
            let input = positional(&args[1..], 0)
                .ok_or_else(|| UtError::Usage("glossary import requires <file.csv|file.tbx>".into()))?;
            let project_id = flag_value(args, "--project").unwrap_or_else(|| "default".into());
            let db_path = flag_value(args, "--db")
                .map(PathBuf::from)
                .unwrap_or_else(default_db_path);
            let g = load_glossary_file(&input, &src, &tgt)?;
            let mut store = UtStore::open(&db_path)?;
            store.ensure_project(&project_id, &project_id, &src, &tgt, &StyleProfile::default_for(&tgt))?;
            store.save_glossary(&project_id, &g)?;
            if json_mode {
                println!(
                    "{}",
                    serde_json::json!({"ok": true, "project": project_id, "concepts": g.concepts.len()})
                );
            } else {
                println!("Saved {} glossary concept(s) into project '{project_id}'", g.concepts.len());
            }
            Ok(())
        }
        "diff" => {
            let old_file = positional(&args[1..], 0)
                .ok_or_else(|| UtError::Usage("glossary diff requires <old_glossary> <new_glossary>".into()))?;
            let new_file = positional(&args[1..], 1)
                .ok_or_else(|| UtError::Usage("glossary diff requires <old_glossary> <new_glossary>".into()))?;
            let g_old = load_glossary_file(&old_file, &src, &tgt)?;
            let g_new = load_glossary_file(&new_file, &src, &tgt)?;
            let diff = ut_review::diff_glossaries(Some(&g_old), Some(&g_new));
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&diff)?);
            } else {
                println!(
                    "Glossary diff: +{} added, -{} removed, ~{} modified, {} unchanged",
                    diff.added, diff.removed, diff.modified, diff.unchanged
                );
                for ch in &diff.changes {
                    println!(
                        "  [{:?}] {}: {} -> {}",
                        ch.change,
                        ch.concept_id,
                        ch.old_summary.as_deref().unwrap_or("(none)"),
                        ch.new_summary.as_deref().unwrap_or("(none)")
                    );
                }
            }
            Ok(())
        }
        _ => Err(UtError::Usage(
            "glossary supports: convert <csv|tbx> --format tbx|csv | import <csv|tbx> --project <id> | diff <old> <new>".into(),
        )),
    }
}

fn check_text_pair(args: &[String], json_mode: bool) -> UtResult<()> {
    let usage = || {
        UtError::Usage(
            "Use review check <source.txt> <translation.txt> --from <language> --to <language>."
                .into(),
        )
    };
    let from = flag_value(args, "--from").ok_or_else(usage)?;
    let to = flag_value(args, "--to").ok_or_else(usage)?;
    ut_core::validate_lang_code(&from, false)?;
    ut_core::validate_lang_code(&to, false)?;
    if positional(args, 2).is_some() {
        return Err(usage());
    }
    let input = |index| -> UtResult<_> {
        let path = positional(args, index).ok_or_else(usage)?;
        const LIMIT: usize = 64 * 1024;
        let invalid =
            || UtError::Usage("Use two nonempty UTF-8 text files, each up to 64 KiB.".into());
        if !fs::metadata(&path)?.is_file() {
            return Err(invalid());
        }
        let file = fs::File::open(path)?;
        if !file.metadata()?.is_file() {
            return Err(invalid());
        }
        let mut bytes = Vec::new();
        file.take((LIMIT + 1) as u64).read_to_end(&mut bytes)?;
        if bytes.len() > LIMIT {
            return Err(invalid());
        }
        let text = std::str::from_utf8(&bytes).map_err(|_| invalid())?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        if text.trim().is_empty() || text.contains('\0') {
            return Err(invalid());
        }
        Ok(ut_core::ir::SegmentIr::plain(text))
    };
    let report = ut_core::check_segment_qa(
        &input(0)?,
        &input(1)?,
        None,
        None,
        &ut_core::QaConfig::new(from, to),
    );
    if json_mode {
        // Omit details that could contain the passage, addresses or amounts.
        let warnings: Vec<_> = report
            .warnings
            .iter()
            .map(|w| serde_json::json!({"code":w.code,"severity":w.severity}))
            .collect();
        println!(
            "{}",
            serde_json::json!({"schema_version":1,"blocking":report.has_blocking(),"warnings":warnings})
        );
    } else if report.warnings.is_empty() {
        println!("No automatic warnings. Check the meaning in context.");
    } else {
        for w in report.warnings {
            println!("{}", ut_core::sanitize_terminal_text(&w.message));
        }
    }
    Ok(())
}

fn cmd_review(args: &[String], json_mode: bool) -> UtResult<()> {
    let sub = args.first().map(String::as_str).unwrap_or("");
    let db_path = flag_value(args, "--db")
        .map(PathBuf::from)
        .unwrap_or_else(default_db_path);
    let review_backend = |revision: &str| -> UtResult<String> {
        if let Some(backend) = flag_value(args, "--backend") {
            return Ok(backend);
        }
        if let Some(id) = revision.strip_prefix("rev:")
            && let Some(job) = UtStore::open(&db_path)?.get_job(id)?
        {
            return Ok(job.model_id);
        }
        Err(UtError::Usage(
            "Select a --backend for this imported revision.".into(),
        ))
    };
    match sub {
        "check" => check_text_pair(&args[1..], json_mode),
        "revisions" => {
            let store = UtStore::open(&db_path)?;
            let revs = store.list_doc_revisions(50)?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&revs)?);
            } else {
                for (id, proj, src, _) in revs {
                    println!("{id}  [project={proj}]  {src}");
                }
            }
            Ok(())
        }
        "list" => {
            let doc_rev_id = positional(&args[1..], 0)
                .ok_or_else(|| UtError::Usage("review list requires <doc_rev_id>".into()))?;
            let rows = if has_flag(&args[1..], "--changed-only") {
                load_changed_review_rows(&db_path, &doc_rev_id)?
            } else {
                load_review_rows(&db_path, &doc_rev_id)?
            };
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&rows)?);
            } else {
                for r in rows {
                    let src_disp = if r.source_plain.is_empty() {
                        &r.source_wire
                    } else {
                        &r.source_plain
                    };
                    let tgt_disp = if r.target_plain.is_empty() {
                        &r.target_wire
                    } else {
                        &r.target_plain
                    };
                    println!(
                        "{}  [{:?}]  {}\n    SRC: {}\n    TGT: {}",
                        ut_core::sanitize_terminal_text(&r.seg_id),
                        r.provenance,
                        ut_core::sanitize_terminal_text(&r.locator_display),
                        ut_core::sanitize_terminal_text(src_disp),
                        ut_core::sanitize_terminal_text(tgt_disp)
                    );
                }
            }
            Ok(())
        }
        "approve" => {
            let doc_rev_id = positional(&args[1..], 0).ok_or_else(|| {
                UtError::Usage("review approve requires <doc_rev_id> <seg_id>".into())
            })?;
            let seg_id = positional(&args[1..], 1).ok_or_else(|| {
                UtError::Usage("review approve requires <doc_rev_id> <seg_id>".into())
            })?;
            let edited = flag_value(args, "--text");
            let commit_tm = !has_flag(args, "--no-tm");
            let (rev_id, tm_id) = approve_visible_segment(
                &db_path,
                &doc_rev_id,
                &seg_id,
                edited.as_deref(),
                commit_tm,
                flag_value(args, "--if-current").as_deref(),
            )?;
            if json_mode {
                println!(
                    "{}",
                    serde_json::json!({"ok": true, "seg_rev_id": rev_id, "tm_entry_id": tm_id})
                );
            } else {
                println!(
                    "Approved segment '{seg_id}' -> {rev_id} (tm={})",
                    tm_id.as_deref().unwrap_or("none")
                );
            }
            Ok(())
        }
        "retry" => {
            let doc_rev_id = positional(&args[1..], 0).ok_or_else(|| {
                UtError::Usage("review retry requires <doc_rev_id> <seg_id>".into())
            })?;
            let seg_id = positional(&args[1..], 1).ok_or_else(|| {
                UtError::Usage("review retry requires <doc_rev_id> <seg_id>".into())
            })?;
            let backend = review_backend(&doc_rev_id)?;
            let feedback = flag_value(args, "--feedback");
            let (wire, warns) = retry_review_segment(
                &db_path,
                &doc_rev_id,
                &seg_id,
                &backend,
                &TranslateJobOptions::default_worker_exe(),
                None,
                feedback.as_deref(),
                &CancelToken::new(),
            )?;
            if json_mode {
                println!(
                    "{}",
                    serde_json::json!({"ok": true, "target_wire": wire, "warnings": warns})
                );
            } else {
                println!("Retried '{seg_id}' -> {wire} ({} warning(s))", warns.len());
            }
            Ok(())
        }
        "polish" => {
            let doc_rev_id = positional(&args[1..], 0).ok_or_else(|| {
                UtError::Usage("review polish requires <doc_rev_id> <seg_id>".into())
            })?;
            let seg_id = positional(&args[1..], 1).ok_or_else(|| {
                UtError::Usage("review polish requires <doc_rev_id> <seg_id>".into())
            })?;
            let backend = review_backend(&doc_rev_id)?;
            let (pol_id, warns) = polish_review_segment(
                &db_path,
                &doc_rev_id,
                &seg_id,
                &backend,
                &TranslateJobOptions::default_worker_exe(),
                None,
                &CancelToken::new(),
            )?;
            if json_mode {
                println!(
                    "{}",
                    serde_json::json!({"ok": pol_id.is_some(), "polish_rev_id": pol_id, "warnings": warns})
                );
            } else if let Some(id) = pol_id {
                println!(
                    "Polished '{seg_id}' -> {id} (base preserved; use `review approve` or `review reject-polish`)"
                );
            } else {
                println!(
                    "Polish rejected by InvariantManifest ({} warning(s))",
                    warns.len()
                );
            }
            Ok(())
        }
        "reject-polish" => {
            let doc_rev_id = positional(&args[1..], 0).ok_or_else(|| {
                UtError::Usage("review reject-polish requires <doc_rev_id> <seg_id>".into())
            })?;
            let seg_id = positional(&args[1..], 1).ok_or_else(|| {
                UtError::Usage("review reject-polish requires <doc_rev_id> <seg_id>".into())
            })?;
            reject_polish_segment(&db_path, &doc_rev_id, &seg_id)?;
            if json_mode {
                println!("{}", serde_json::json!({"ok": true, "reverted": seg_id}));
            } else {
                println!("Reverted '{seg_id}' back to base revision");
            }
            Ok(())
        }
        "export-xliff" => {
            let doc_rev_id = positional(&args[1..], 0).ok_or_else(|| {
                UtError::Usage("review export-xliff requires <doc_rev_id>".into())
            })?;
            let xml = export_review_xliff(&db_path, &doc_rev_id)?;
            if let Some(out) = flag_value(args, "--out") {
                write_copy(&out, &xml)?;
                println!("Exported XLIFF 2.2 -> {out}");
            } else {
                print!("{xml}");
            }
            Ok(())
        }
        "import-xliff" => {
            let doc_rev_id = positional(&args[1..], 0).ok_or_else(|| {
                UtError::Usage("review import-xliff requires <doc_rev_id> <file.xlf>".into())
            })?;
            let file = positional(&args[1..], 1).ok_or_else(|| {
                UtError::Usage("review import-xliff requires <doc_rev_id> <file.xlf>".into())
            })?;
            let xml = read_bounded_utf8_file(Path::new(&file), 32 * 1024 * 1024, "XLIFF file")?;
            let n = import_review_xliff(
                &db_path,
                &doc_rev_id,
                &xml,
                has_flag(args, "--approve-final"),
            )?;
            if json_mode {
                println!("{}", serde_json::json!({"ok": true, "updated_segments": n}));
            } else {
                println!("Imported {n} reviewed XLIFF 2.2 segment(s) into '{doc_rev_id}'");
            }
            Ok(())
        }
        "export-doc" => {
            let doc_rev_id = positional(&args[1..], 0).ok_or_else(|| {
                UtError::Usage("review export-doc requires <doc_rev_id> --out <path>".into())
            })?;
            let out = flag_value(args, "--out")
                .ok_or_else(|| UtError::Usage("review export-doc requires --out <path>".into()))?;
            let collision = parse_collision(args)?;
            let written = export_reviewed_copy(&db_path, &doc_rev_id, Path::new(&out), collision)?;
            if json_mode {
                println!(
                    "{}",
                    serde_json::json!({"ok":true,"output_path":written.output_path,"status":written.status,
                    "warnings":written.warnings,"skipped":written.skipped,"inaccessible":written.inaccessible,"missing":written.missing})
                );
            } else {
                println!(
                    "Reviewed copy [{}] with {} warnings and {} untranslated passages -> {}",
                    written.status,
                    written.warnings.len(),
                    written.missing,
                    written.output_path.display()
                );
            }
            Ok(())
        }
        "align" => {
            let old_path = positional(&args[1..], 0).ok_or_else(|| {
                UtError::Usage("review align requires <old_file> <new_file>".into())
            })?;
            let new_path = positional(&args[1..], 1).ok_or_else(|| {
                UtError::Usage("review align requires <old_file> <new_file>".into())
            })?;
            let src_lang = flag_value(args, "--from").unwrap_or_else(|| "en".into());
            let tgt_lang = flag_value(args, "--to").unwrap_or_else(|| "de".into());
            let format_mode = normalize_file_format_mode(flag_value(args, "--format").as_deref())?;
            let catalog_context = flag_value(args, "--context")
                .as_deref()
                .map(load_catalog_context_file)
                .transpose()?;
            let style = StyleProfile::default_for(&tgt_lang);
            let style_hash = style.hash().0;

            let (old_segs, new_segs) = if ut_formats::is_json_catalog_mode(format_mode.as_deref()) {
                let old_src = read_bounded_utf8_file(
                    Path::new(&old_path),
                    64 * 1024 * 1024,
                    "Old catalog file",
                )?;
                let new_src = read_bounded_utf8_file(
                    Path::new(&new_path),
                    64 * 1024 * 1024,
                    "New catalog file",
                )?;
                let old_doc = ut_formats::parse_json_catalog_strict(&old_src)?;
                let new_doc = ut_formats::parse_json_catalog_strict(&new_src)?;
                (
                    ut_formats::extract_json_catalog_segments(&old_doc, catalog_context.as_ref()),
                    ut_formats::extract_json_catalog_segments(&new_doc, catalog_context.as_ref()),
                )
            } else {
                let (_, old_s, _) =
                    extract_segments_stream(fs::File::open(&old_path)?, &OoxmlPolicy::default())?;
                let (_, new_s, _) =
                    extract_segments_stream(fs::File::open(&new_path)?, &OoxmlPolicy::default())?;
                (old_s, new_s)
            };

            let old_pairs: Vec<(StoredSegment, Option<StoredSegmentRevision>)> = old_segs
                .into_iter()
                .enumerate()
                .map(|(i, s)| {
                    let tgt_ir = s.ir.clone();
                    let tgt_plain = tgt_ir.plain_text();
                    (
                        StoredSegment {
                            seg_id: format!("v1::{}", s.id),
                            doc_rev_id: "v1".into(),
                            seq_index: i as i64,
                            segment: s,
                        },
                        Some(StoredSegmentRevision {
                            seg_rev_id: format!("r{i}"),
                            seg_id: format!("v1::s{i}"),
                            target_ir: tgt_ir,
                            target_plain: tgt_plain,
                            provenance: SegmentProvenance::HumanApproved,
                            base_rev_id: None,
                            style_profile_hash: style_hash.clone(),
                            stale_reasons: vec![],
                            is_active: true,
                            created_at: 0,
                        }),
                    )
                })
                .collect();

            let summary = ut_review::align_document_revision(
                &old_pairs,
                &new_segs,
                None,
                None,
                &src_lang,
                &tgt_lang,
                &style,
                &HashSet::new(),
            );
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&summary)?);
            } else {
                println!(
                    "Aligned {} segments: {} locked/reused, {} reopened",
                    summary.total_segments, summary.locked_reused, summary.reopened_count
                );
            }
            Ok(())
        }
        "impact" => {
            let doc_rev_id = positional(&args[1..], 0).ok_or_else(|| {
                UtError::Usage("review impact requires <doc_rev_id> [--file <v2>] [--glossary <v2>] [--formality <f>] [--preset <p>] [--mark-stale]".into())
            })?;
            let store = UtStore::open(&db_path)?;
            let doc_rev = store.get_doc_revision(&doc_rev_id)?.ok_or_else(|| {
                UtError::Usage(format!("Document revision '{doc_rev_id}' not found"))
            })?;
            let project = store.get_project(&doc_rev.project_id)?.ok_or_else(|| {
                UtError::Usage(format!("Project '{}' not found", doc_rev.project_id))
            })?;
            drop(store);

            let loaded_preset = match flag_value(args, "--preset") {
                Some(p) => Some(load_preset_file(&p)?),
                None => None,
            };
            let (preset_opt, preset_gloss) = match loaded_preset {
                Some((p, g)) => (Some(p), g),
                None => (None, None),
            };
            let new_file = flag_value(args, "--file").map(PathBuf::from);
            let new_glossary = if let Some(gp) = flag_value(args, "--glossary") {
                Some(load_glossary_file(
                    &gp,
                    &project.source_locale,
                    &project.target_locale,
                )?)
            } else {
                preset_gloss
            };
            let new_style = if let Some(f) = flag_value(args, "--formality") {
                ut_core::validate_formality(&f)?;
                let mut s = project.style_profile.clone();
                s.formality = f.trim().to_ascii_lowercase();
                Some(s)
            } else {
                preset_opt.map(|p| p.style)
            };
            let mark_stale = has_flag(args, "--mark-stale");

            let rep = preview_revision_impact(
                &db_path,
                &doc_rev_id,
                new_file.as_deref(),
                new_glossary.as_ref(),
                new_style.as_ref(),
                mark_stale,
            )?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&rep)?);
            } else {
                println!(
                    "Revision Impact ({}): {} total · {} locked/reused · {} reopened (marked_stale={})",
                    rep.base_doc_rev_id,
                    rep.total_segments,
                    rep.locked_reused,
                    rep.reopened_count,
                    rep.marked_stale_in_db
                );
                if let Some(gd) = &rep.glossary_diff {
                    println!(
                        "  Glossary delta: +{} added, -{} removed, ~{} modified, {} unchanged",
                        gd.added, gd.removed, gd.modified, gd.unchanged
                    );
                }
                for seg in rep.segments.iter().filter(|s| s.reopened) {
                    println!(
                        "  REOPEN [{}] {}: {}",
                        ut_core::sanitize_terminal_text(&seg.locator),
                        seg.reasons.join(", "),
                        ut_core::sanitize_terminal_text(&seg.source_plain)
                    );
                }
            }
            Ok(())
        }
        other => Err(UtError::Usage(format!(
            "unknown review subcommand '{other}' (expected revisions|list|approve|retry|polish|reject-polish|impact|export-xliff|import-xliff|export-doc|align)"
        ))),
    }
}

/// Run paired check cases through the deterministic checks. No model is used.
fn eval_checks(args: &[String], json_mode: bool) -> UtResult<()> {
    const LIMIT: u64 = 8 * 1024 * 1024;
    let read = |flag: &str| -> UtResult<Option<Vec<u8>>> {
        let Some(path) = flag_value(args, flag) else {
            return Ok(None);
        };
        let mut bytes = Vec::new();
        fs::File::open(path)?
            .take(LIMIT + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > LIMIT {
            return Err(UtError::Usage(format!("{flag} exceeds 8 MiB.")));
        }
        Ok(Some(bytes))
    };
    let cases = read("--file")?.ok_or_else(|| {
        UtError::Usage(
            "Use eval checks --file <cases.json> [--baseline <file>] [--write-baseline <file>]."
                .into(),
        )
    })?;
    let report = ut_eval::run_twin_checks(&ut_eval::parse_twin_set(&cases)?);
    if let Some(path) = flag_value(args, "--write-baseline") {
        let mut text = serde_json::to_string_pretty(&report.baseline())?;
        text.push('\n');
        fs::write(path, text)?;
    }
    let differences = match read("--baseline")? {
        Some(bytes) => Some(report.differences(&ut_eval::parse_twin_baseline(&bytes)?)),
        None => None,
    };
    if json_mode {
        println!(
            "{}",
            serde_json::json!({"report": report, "baseline_differences": differences})
        );
    } else {
        let line = |name: &str, c: &ut_eval::TwinCounts| {
            println!(
                "{name:<16} {:>5} cases | caught {:>5} | missed {:>5} | false alarms: correct {:>4}, reworded {:>4}",
                c.cases,
                c.harmful_caught,
                c.harmful_missed,
                c.good_false_alarms,
                c.harmless_false_alarms
            );
        };
        println!("Split: {}. Deterministic checks only.", report.split);
        line("all", &report.total);
        for (name, counts) in report.by_phenomenon.iter().chain(&report.by_target) {
            line(name, counts);
        }
        for difference in differences.iter().flatten() {
            println!("{difference}");
        }
    }
    match differences {
        Some(found) if !found.is_empty() => Err(UtError::Usage(format!(
            "{} difference(s) from the recorded baseline. Review them, then record a new baseline on purpose.",
            found.len()
        ))),
        _ => Ok(()),
    }
}

fn eval_short_film(args: &[String], json_mode: bool) -> UtResult<()> {
    const LIMIT: u64 = 8 * 1024 * 1024;
    let read = |flag: &str| -> UtResult<Option<Vec<u8>>> {
        let Some(path) = flag_value(args, flag) else {
            return Ok(None);
        };
        let mut bytes = Vec::new();
        fs::File::open(path)?
            .take(LIMIT + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > LIMIT {
            return Err(UtError::Usage(format!("{flag} exceeds 8 MiB.")));
        }
        Ok(Some(bytes))
    };
    let cases = read("--file")?.ok_or_else(|| {
        UtError::Usage(
            "Use eval short-film --file <contrasts.json> [--baseline <file>] [--write-baseline <file>] [--json].".into(),
        )
    })?;
    let set = ut_engine::short_film::eval::parse_contrast_set(&cases)?;
    let report = ut_engine::short_film::eval::run_short_film_contrast_eval(&set)?;
    if let Some(path) = flag_value(args, "--write-baseline") {
        let mut text = serde_json::to_string_pretty(&report.baseline())?;
        text.push('\n');
        fs::write(path, text)?;
    }
    let differences = match read("--baseline")? {
        Some(bytes) => Some(report.differences(
            &ut_engine::short_film::eval::parse_contrast_baseline(&bytes)?,
        )),
        None => None,
    };
    if json_mode {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "report": report,
                "baseline_differences": differences,
            }))?
        );
    } else {
        println!(
            "Short-film contrast split '{}' (deterministic offline checks only; native reviewer verification still required):",
            report.split
        );
        println!(
            "  total: {} cases | harmful caught {} / missed {} | FA good {} / harmless {} | controls no_ctx {}/{}, swapped {}/{}, timing {}/{}",
            report.total.cases,
            report.total.harmful_caught,
            report.total.harmful_missed,
            report.total.good_false_alarms,
            report.total.harmless_false_alarms,
            report.total.no_context_caught,
            report.total.no_context_controls,
            report.total.swapped_visual_caught,
            report.total.swapped_visual_controls,
            report.total.premature_timing_caught,
            report.total.premature_timing_controls,
        );
        for diff in differences.iter().flatten() {
            println!("  {diff}");
        }
    }
    match differences {
        Some(found) if !found.is_empty() => Err(UtError::Usage(format!(
            "{} difference(s) from the recorded short-film contrast baseline.",
            found.len()
        ))),
        _ => Ok(()),
    }
}

fn cmd_eval(args: &[String], json_mode: bool) -> UtResult<()> {
    let sub = args.first().map(String::as_str).unwrap_or("run");
    if sub == "short-film" {
        return eval_short_film(args, json_mode);
    }
    if sub == "index-prompt" {
        let path = flag_value(args, "--file")
            .ok_or_else(|| UtError::Usage("Supply an evaluation set with --file.".into()))?;
        let mut bytes = Vec::new();
        fs::File::open(path)?
            .take(1024 * 1024 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() > 1024 * 1024 {
            return Err(UtError::Usage("Prompt set exceeds 1 MiB.".into()));
        }
        let report = ut_eval::index::render_set(&bytes)?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    if sub == "checks" {
        return eval_checks(args, json_mode);
    }
    if sub == "quick" {
        let text = flag_value(args, "--text")
            .ok_or_else(|| UtError::Usage("eval quick requires --text".into()))?;
        let from = flag_value(args, "--from").unwrap_or_else(|| "auto".into());
        let to = flag_value(args, "--to")
            .ok_or_else(|| UtError::Usage("eval quick requires --to".into()))?;
        let backend = flag_value(args, "--backend")
            .ok_or_else(|| UtError::Usage("Select a local --backend explicitly.".into()))?;
        let style = StyleProfile::default_for(&to);
        let glossary = flag_value(args, "--glossary")
            .map(|path| load_glossary_file(&path, &from, &to))
            .transpose()?;
        let mut session = ut_engine::QuickSession::default();
        let mut samples = Vec::new();
        let mut previous = None;
        let repeats = flag_value(args, "--trials")
            .unwrap_or_else(|| "1".into())
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=100).contains(n))
            .ok_or_else(|| UtError::Usage("Use 1 to 100 --trials.".into()))?;
        for trial in 1..=repeats {
            session.clear();
            for phase in ["first", "reuse", "restart"] {
                if phase == "restart" {
                    session.clear();
                }
                let result = session.translate(
                    "quick-eval",
                    &text,
                    &from,
                    &to,
                    &backend,
                    &TranslateJobOptions::default_worker_exe(),
                    glossary.as_ref(),
                    &style,
                    &CancelToken::new(),
                )?;
                let same = previous.as_ref().map(|s| s == &result.translation);
                if previous.is_none() {
                    previous = Some(result.translation);
                }
                samples.push(
                serde_json::json!({"trial":trial,"phase":phase,"timing":result.timing,"model":result.model,
                "matches_first":same,"warning_count":result.warnings.len()}),
            );
            }
        }
        if json_mode {
            let mut metrics = serde_json::Map::new();
            for phase in ["first", "reuse", "restart"] {
                let mut times = samples
                    .iter()
                    .filter(|s| s["phase"] == phase)
                    .filter_map(|s| s["timing"]["total_ms"].as_u64())
                    .collect::<Vec<_>>();
                times.sort_unstable();
                metrics.insert(
                    phase.into(),
                    serde_json::json!({"runs":times.len(),
                   "p50_ms":times[(times.len()*50).div_ceil(100)-1],
                   "p95_ms":times[(times.len()*95).div_ceil(100)-1]}),
                );
            }
            println!(
                "{}",
                serde_json::json!({"schema_version":1,"latency":metrics,"samples":samples,"from":from,"to":to})
            );
        } else {
            for sample in samples {
                println!(
                    "{} | startup {} ms | compute {} ms | validated {} ms | matches first {}",
                    sample["phase"],
                    sample["timing"]["startup_ms"],
                    sample["timing"]["compute_ms"],
                    sample["timing"]["total_ms"],
                    sample["matches_first"]
                );
            }
        }
        return Ok(());
    }
    if sub != "run" {
        return Err(UtError::Usage(
            "eval supports checks --file <cases.json>, index-prompt, quick, or run --backend <spec> [--compare <spec_b>] [--cesa-out <file.jsonl>] [--json]".into(),
        ));
    }
    let backend = flag_value(args, "--backend").unwrap_or_else(|| "fake:glossary".into());
    let compare = flag_value(args, "--compare");
    let cesa_out = flag_value(args, "--cesa-out");
    let worker_exe = TranslateJobOptions::default_worker_exe();

    if let Some(backend_b) = compare {
        let (cmp, jsonl, key_json) =
            ut_eval::compare_backends(&backend, &backend_b, &worker_exe, &CancelToken::new())?;
        if let Some(out_path) = cesa_out {
            write_copy(&out_path, &jsonl)?;
            let key_path = format!("{out_path}.unblind-key.json");
            write_copy(&key_path, &key_json)?;
        }
        if json_mode {
            println!("{}", serde_json::to_string_pretty(&cmp)?);
        } else {
            println!(
                "Eval Comparison: {} vs {} (B={} doc-cluster bootstrap)",
                cmp.scorecard_a.model_id,
                cmp.scorecard_b.model_id,
                cmp.chrf_pp_bootstrap.resamples_b
            );
            println!(
                "  chrF++: {:.2} vs {:.2} | delta={:+.2} [95% CI: {:+.2}, {:+.2}] | p={:.4} | win_A={:.1}%",
                cmp.chrf_pp_bootstrap.mean_a,
                cmp.chrf_pp_bootstrap.mean_b,
                cmp.chrf_pp_bootstrap.mean_delta_a_minus_b,
                cmp.chrf_pp_bootstrap.ci95_low,
                cmp.chrf_pp_bootstrap.ci95_high,
                cmp.chrf_pp_bootstrap.p_value_two_sided,
                cmp.chrf_pp_bootstrap.win_rate_a * 100.0
            );
            println!(
                "  Hard invariants: {:.1}% vs {:.1}% | Term adherence: {:.1}% vs {:.1}%",
                cmp.scorecard_a.hard_invariant_pass_rate * 100.0,
                cmp.scorecard_b.hard_invariant_pass_rate * 100.0,
                cmp.scorecard_a.terminology_adherence_rate * 100.0,
                cmp.scorecard_b.terminology_adherence_rate * 100.0,
            );
        }
        return Ok(());
    }

    let card = ut_eval::run_eval_suite(&backend, &worker_exe, &CancelToken::new())?;
    if json_mode {
        println!("{}", serde_json::to_string_pretty(&card)?);
    } else {
        println!(
            "7-Axis Offline Eval Scorecard — {} ({}, network policy {})",
            card.model_id, card.execution_mode, card.network_egress_policy
        );
        println!(
            "  Axis 1 · Hard Invariants:     {:.1}% ({} cases)",
            card.hard_invariant_pass_rate * 100.0,
            card.cases_evaluated
        );
        println!("  Axis 2 · chrF++ Mean:         {:.2}", card.chrf_pp_mean);
        println!(
            "  Axis 3 · Glossary Adherence:  {:.1}% (forbidden hits: {:.1}%)",
            card.terminology_adherence_rate * 100.0,
            card.forbidden_term_hit_rate * 100.0
        );
        println!(
            "  Axis 4 · OOXML/Layout/SubER:  ooxml_ok={} pptx_overflow_flag={} suber={:.3}",
            card.ooxml_roundtrip_ok, card.pptx_overflow_detected, card.subtitle_suber
        );
        println!(
            "  Axis 5 · Prompt Inj. Blocked: {:.1}%",
            card.prompt_injection_block_rate * 100.0
        );
        println!(
            "  Axis 6 · Runtime Latency:     TTFS={} ms | total={} ms | {:.2} seg/s",
            card.ttfs_ms, card.total_elapsed_ms, card.segments_per_sec
        );
        println!(
            "  Axis 7 · Network: policy {}. {}",
            card.network_egress_policy,
            if card.offline_zero_egress_verified {
                "Observed no interface other than loopback."
            } else {
                "Isolation was not observed in this run."
            }
        );
    }
    Ok(())
}

fn cmd_mcp_serve(args: &[String]) -> UtResult<()> {
    let root = flag_value(args, "--allow-root").ok_or_else(|| {
        UtError::Usage(
            "mcp-serve requires explicit --allow-root <dir> (refuses unconfined filesystem access)"
                .into(),
        )
    })?;
    let pinned_backend = flag_value(args, "--backend");
    mcp::run_mcp_stdio_server(Path::new(&root), pinned_backend.as_deref())
}

use ut_first_contact::{FirstContactSessionFile, load_fc_file};
fn save_fc_file(
    path: &str,
    data: &FirstContactSessionFile,
    collision: CollisionPolicy,
) -> UtResult<()> {
    data.validate()?;
    let bytes = serde_json::to_vec_pretty(data)?;
    if bytes.len() > 8 * 1024 * 1024 {
        return Err(UtError::Usage("Session exceeds 8 MiB.".into()));
    }
    let path = Path::new(path);
    let staged = StagedOutput::write_bytes(path, &ut_core::JobId::new(), &bytes)?;
    commit_staged_or_cleanup(&staged, path, collision)?;
    Ok(())
}

fn cmd_first_contact(args: &[String], json_mode: bool) -> UtResult<()> {
    use ut_first_contact::{
        ConsentManifest, Direction, ExactBoedAdapter, ExchangeEvent, GroundedContext,
        InferenceAdapter, PartnerFeedback, PredictionOutcome, Provenance, SessionBundle,
        SignalAnchor, WorldOntology,
    };

    let sub = args.first().map(String::as_str).unwrap_or("benchmark");
    match sub {
        "contrast" => {
            use std::io::Read;
            use ut_first_contact::contrast::{Study, analyze, example};
            let study: Study = if let Some(path) = positional(&args[1..], 0) {
                let mut bytes = Vec::new();
                std::fs::File::open(path)?
                    .take(1024 * 1024 + 1)
                    .read_to_end(&mut bytes)?;
                if bytes.len() > 1024 * 1024 {
                    return Err(UtError::Usage("Contrast study exceeds 1 MiB.".into()));
                }
                serde_json::from_slice(&bytes).map_err(|err| {
                    UtError::Usage(format!(
                        "Check the contrast study fields near line {}, column {}.",
                        err.line(),
                        err.column()
                    ))
                })?
            } else {
                example()
            };
            let bayesian = has_flag(args, "--bayesian");
            let tolerate = flag_value(args, "--tolerate");
            if bayesian && tolerate.is_some() {
                return Err(UtError::Usage(
                    "Use either --tolerate or --bayesian, not both.".into(),
                ));
            }
            if bayesian {
                let analysis = ut_first_contact::contrast::analyze_bayesian(&study)?;
                if json_mode {
                    println!("{}", serde_json::to_string_pretty(&analysis)?);
                } else {
                    println!("{}", analysis.summary());
                }
                return Ok(());
            }
            if let Some(k) = tolerate {
                // Keep a rule until more than k replies contradict it.
                let k = k.parse::<usize>().ok().filter(|k| *k <= 8).ok_or_else(|| {
                    UtError::Usage("--tolerate takes a whole number from 0 to 8.".into())
                })?;
                let tolerant = ut_first_contact::contrast::analyze_tolerant(&study, k)?;
                if json_mode {
                    println!("{}", serde_json::to_string_pretty(&tolerant)?);
                } else {
                    println!("{}", tolerant.report.summary());
                    println!("Allowing {k} mistaken replies: {:?}", tolerant.outcome);
                }
                return Ok(());
            }
            let report = analyze(&study)?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!("{}", report.summary());
            }
            Ok(())
        }
        "init" => {
            let file = positional(&args[1..], 0).ok_or_else(|| {
                UtError::Usage("first-contact init requires <session.json>".into())
            })?;
            let actions: Vec<String> = flag_value(args, "--actions")
                .unwrap_or_else(|| "give,take,open,close".into())
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            let objects: Vec<String> = flag_value(args, "--objects")
                .unwrap_or_else(|| "water,stone,door,food".into())
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            let partner = flag_value(args, "--partner").unwrap_or_else(|| "partner_1".into());
            let notes = flag_value(args, "--notes").unwrap_or_else(|| {
                "Explicit local-only First Contact session; consent required for export.".into()
            });
            let consent = ConsentManifest {
                participants: vec!["local_user".into(), partner],
                local_only: true,
                allow_export: !has_flag(args, "--no-export"),
                notes,
            };
            let ws = FirstContactSessionFile {
                ontology: WorldOntology { actions, objects },
                bundle: SessionBundle::new(format!("fc-{}", ut_core::JobId::new()), consent),
            };
            save_fc_file(&file, &ws, CollisionPolicy::Fail)?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&ws)?);
            } else {
                println!(
                    "Initialized First Contact session '{}' -> {file} ({} actions x {} objects)",
                    ws.bundle.session_id,
                    ws.ontology.actions.len(),
                    ws.ontology.objects.len()
                );
            }
            Ok(())
        }
        "summary" | "confirm" | "retract" => {
            let file = positional(&args[1..], 0)
                .ok_or_else(|| UtError::Usage("Choose a session.".into()))?;
            let mut ws = load_fc_file(&file)?;
            if sub == "retract" {
                ws.retract(
                    &flag_value(args, "--signal")
                        .ok_or_else(|| UtError::Usage("Choose one --signal token.".into()))?,
                )?;
                save_fc_file(&file, &ws, CollisionPolicy::Overwrite)?;
            }
            if sub == "confirm" {
                let id = flag_value(args, "--event")
                    .and_then(|v| v.parse::<u64>().ok())
                    .ok_or_else(|| UtError::Usage("Choose an observation with --event.".into()))?;
                let token = flag_value(args, "--signal")
                    .ok_or_else(|| UtError::Usage("Choose one --signal token.".into()))?;
                let meaning = flag_value(args, "--meaning")
                    .ok_or_else(|| UtError::Usage("Provide the agreed --meaning.".into()))?;
                ws.confirm(id, token, meaning)?;
                save_fc_file(&file, &ws, CollisionPolicy::Overwrite)?;
            }
            let agreements = ws
                .bundle
                .commitments
                .iter()
                .filter(|c| c.active)
                .collect::<Vec<_>>();
            let state = ExactBoedAdapter::default().infer(&ws.bundle, &ws.ontology);
            if json_mode {
                println!(
                    "{}",
                    serde_json::json!({"session":ws.bundle.session_id,"participants":ws.bundle.consent.participants,
                    "observations":ws.bundle.events,"possible_meanings":state.hypotheses,"agreements":agreements,
                    "next":state.next_proposals,"unresolved":state.equivalence_classes})
                );
            } else {
                println!(
                    "Observations {} | Possible meanings {} | Agreements in this encounter {}",
                    ws.bundle.events.len(),
                    state.hypotheses.len(),
                    agreements.len()
                );
                for a in agreements {
                    println!(
                        "We agreed on {:?} for {:?} at observation {}.",
                        a.signal_token, a.meaning, a.confirmed_by_event_id
                    );
                }
                if let Some(p) = state.next_proposals.first() {
                    println!("Try {:?} with {:?}. {}", p.action, p.object, p.rationale);
                }
            }
            Ok(())
        }
        "propose" => {
            let file = positional(&args[1..], 0).ok_or_else(|| {
                UtError::Usage("first-contact propose requires <session.json>".into())
            })?;
            let mut ws = load_fc_file(&file)?;
            let adapter = ExactBoedAdapter::default();
            let state = adapter.infer(&ws.bundle, &ws.ontology);
            let proposal = adapter.propose_next_experiment(&ws.bundle, &ws.ontology);
            ws.bundle.inference_snapshot = Some(state);
            save_fc_file(&file, &ws, CollisionPolicy::Overwrite)?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&proposal)?);
            } else if let Some(p) = proposal {
                println!(
                    "Try '{}' with '{}'. Priority {:.3}. {}",
                    p.action, p.object, p.expected_information_gain, p.rationale
                );
            } else {
                println!("No unused question remains. Check the evidence for unresolved readings.");
            }
            Ok(())
        }
        "observe" => {
            let file = positional(&args[1..], 0).ok_or_else(|| {
                UtError::Usage("first-contact observe requires <session.json>".into())
            })?;
            // A declined demonstration has no signal, referent or audio anchor.
            let mut ws = load_fc_file(&file)?;
            if flag_value(args, "--feedback").as_deref() == Some("skip") {
                if flag_value(args, "--correct-event").is_some() {
                    return Err(UtError::Usage(
                        "A skipped demonstration cannot correct an event.".into(),
                    ));
                }
                if json_mode {
                    println!("{}", serde_json::json!({"skipped":true}));
                } else {
                    println!("Skipped. No evidence recorded.");
                }
                return Ok(());
            }
            let sig_str = flag_value(args, "--signal").ok_or_else(|| {
                UtError::Usage("first-contact observe requires --signal \"tok1 tok2\"".into())
            })?;
            let action = flag_value(args, "--action").ok_or_else(|| {
                UtError::Usage("first-contact observe requires --action <act>".into())
            })?;
            let object = flag_value(args, "--object").ok_or_else(|| {
                UtError::Usage("first-contact observe requires --object <obj>".into())
            })?;
            let tokens: Vec<String> = sig_str
                .split_whitespace()
                .map(ToString::to_string)
                .collect();
            if !ws.ontology.actions.contains(&action)
                || !ws.ontology.objects.contains(&object)
                || tokens.len() != 2
            {
                return Err(UtError::Usage(
                    "Select a known action and object and supply two signal tokens.".into(),
                ));
            }
            if flag_value(args, "--correct-event").is_some()
                && flag_value(args, "--feedback").is_some_and(|value| value != "accepted")
            {
                return Err(UtError::Usage(
                    "A correction cannot also be rejected.".into(),
                ));
            }
            let signal = if let Some(range) = flag_value(args, "--audio-range") {
                let (s_raw, e_raw) = range.split_once(':').ok_or_else(|| {
                    UtError::Usage(format!(
                        "invalid --audio-range '{range}' (expected <start_ms>:<end_ms>)"
                    ))
                })?;
                let start_ms: u64 = s_raw.parse().map_err(|_| {
                    UtError::Usage(format!("invalid --audio-range start_ms '{s_raw}'"))
                })?;
                let end_ms: u64 = e_raw.parse().map_err(|_| {
                    UtError::Usage(format!("invalid --audio-range end_ms '{e_raw}'"))
                })?;
                if end_ms <= start_ms {
                    return Err(UtError::Usage("Audio end must follow the start.".into()));
                }
                let asset_sha256 = if let Some(asset) = flag_value(args, "--file") {
                    if !std::fs::symlink_metadata(&asset)?.is_file() {
                        return Err(UtError::Usage("Choose a regular recording file.".into()));
                    }
                    Some(ut_core::sha256_file(Path::new(&asset))?)
                } else {
                    None
                };
                SignalAnchor::AudioRange {
                    asset_sha256,
                    start_ms,
                    end_ms,
                    tokens,
                }
            } else {
                if flag_value(args, "--file").is_some() {
                    return Err(UtError::Usage("Provide --audio-range with --file.".into()));
                }
                SignalAnchor::Glyphs { tokens }
            };

            let feedback = if let Some(raw_corr) = flag_value(args, "--correct-event") {
                let corr_id: u64 = raw_corr.parse().map_err(|_| {
                    UtError::Usage(format!(
                        "invalid --correct-event '{raw_corr}' (expected positive integer event id)"
                    ))
                })?;
                if !ws
                    .bundle
                    .events
                    .iter()
                    .any(|e| e.event_id == corr_id && e.superseded_by.is_none())
                {
                    return Err(UtError::Usage(
                        "Choose an active observation to correct.".into(),
                    ));
                }
                Some(PartnerFeedback::Corrected {
                    replaces_event_id: corr_id,
                    corrected_action: action.clone(),
                    corrected_object: object.clone(),
                })
            } else {
                match flag_value(args, "--feedback").as_deref() {
                    Some("rejected") => Some(PartnerFeedback::Rejected),
                    None | Some("accepted") => Some(PartnerFeedback::Accepted),
                    _ => return Err(UtError::Usage("Choose accepted, rejected or skip.".into())),
                }
            };

            let ev = ExchangeEvent {
                event_id: 0,
                direction: Direction::SharedDemo,
                signal,
                segmentation_source: Provenance::HumanManual,
                world_context: GroundedContext {
                    candidate_actions: ws.ontology.actions.clone(),
                    candidate_objects: ws.ontology.objects.clone(),
                    demonstrated_pair: Some((action, object)),
                    task_succeeded: Some(!matches!(feedback, Some(PartnerFeedback::Rejected))),
                },
                partner_feedback: feedback,
                superseded_by: None,
            };
            let eid = ws.bundle.push_event(ev);
            let adapter = ExactBoedAdapter::default();
            let state = adapter.infer(&ws.bundle, &ws.ontology);
            let active_hyp = state.hypotheses.len();
            let abstentions = state.equivalence_classes.len();
            ws.bundle.inference_snapshot = Some(state);
            save_fc_file(&file, &ws, CollisionPolicy::Overwrite)?;
            if json_mode {
                println!(
                    "{}",
                    serde_json::json!({
                        "ok": true,
                        "event_id": eid,
                        "hypotheses": active_hyp,
                        "equivalence_classes": abstentions
                    })
                );
            } else {
                println!(
                    "Recorded event #{eid} -> {active_hyp} hypothesis(es), {abstentions} abstention class(es)"
                );
            }
            Ok(())
        }
        "interpret" => {
            let file = positional(&args[1..], 0).ok_or_else(|| {
                UtError::Usage("first-contact interpret requires <session.json>".into())
            })?;
            let sig_str = flag_value(args, "--signal").ok_or_else(|| {
                UtError::Usage("first-contact interpret requires --signal \"tok1 tok2\"".into())
            })?;
            let tokens: Vec<String> = sig_str
                .split_whitespace()
                .map(ToString::to_string)
                .collect();
            let ws = load_fc_file(&file)?;
            let adapter = ExactBoedAdapter::default();
            let outcome = adapter.interpret_inbound(&ws.bundle, &ws.ontology, &tokens);
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&outcome)?);
            } else {
                match outcome {
                    PredictionOutcome::Confident {
                        prediction,
                        posterior,
                    } => {
                        println!(
                            "CONFIDENT: {prediction} (posterior={:.1}%)",
                            posterior * 100.0
                        );
                    }
                    PredictionOutcome::Abstain { equivalence_class } => {
                        println!(
                            "ABSTAIN [{:?}]: competing={:?}",
                            equivalence_class.reason, equivalence_class.competing_interpretations
                        );
                    }
                }
            }
            Ok(())
        }
        "compose" => {
            let file = positional(&args[1..], 0).ok_or_else(|| {
                UtError::Usage("first-contact compose requires <session.json>".into())
            })?;
            let action = flag_value(args, "--action").ok_or_else(|| {
                UtError::Usage("first-contact compose requires --action <act>".into())
            })?;
            let object = flag_value(args, "--object").ok_or_else(|| {
                UtError::Usage("first-contact compose requires --object <obj>".into())
            })?;
            let ws = load_fc_file(&file)?;
            let adapter = ExactBoedAdapter::default();
            let outcome = adapter.compose_outbound(&ws.bundle, &ws.ontology, &action, &object);
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&outcome)?);
            } else {
                match outcome {
                    PredictionOutcome::Confident {
                        prediction,
                        posterior,
                    } => {
                        println!(
                            "OUTBOUND: {prediction} (posterior={:.1}%)",
                            posterior * 100.0
                        );
                    }
                    PredictionOutcome::Abstain { equivalence_class } => {
                        println!(
                            "ABSTAIN [{:?}]: competing={:?}",
                            equivalence_class.reason, equivalence_class.competing_interpretations
                        );
                    }
                }
            }
            Ok(())
        }
        "export" => {
            let file = positional(&args[1..], 0).ok_or_else(|| {
                UtError::Usage("first-contact export requires <session.json>".into())
            })?;
            let fmt = flag_value(args, "--format").unwrap_or_else(|| "cldf".into());
            let out = flag_value(args, "--out").ok_or_else(|| {
                UtError::Usage("first-contact export requires --out <path>".into())
            })?;
            let ws = load_fc_file(&file)?;
            if !ws.bundle.consent.allow_export {
                return Err(UtError::SecurityRefusal {
                    code: "CONSENT_EXPORT_DENIED".into(),
                    message: "Session ConsentManifest prohibits export".into(),
                });
            }
            match fmt.as_str() {
                "cldf" => {
                    let dir = PathBuf::from(&out);
                    fs::create_dir_all(&dir)?;
                    let (csv, meta) = ws.bundle.export_cldf_examples_csv();
                    write_copy(dir.join("examples.csv"), csv)?;
                    write_copy(dir.join("cldf-metadata.json"), meta)?;
                    println!(
                        "Exported CLDF package (examples.csv + cldf-metadata.json) -> {}",
                        dir.display()
                    );
                }
                "elan" => {
                    let eaf = ws.bundle.export_elan_eaf();
                    write_copy(&out, eaf)?;
                    println!("Exported ELAN 3.0 XML -> {out}");
                }
                other => {
                    return Err(UtError::Usage(format!(
                        "unsupported first-contact export format '{other}' (expected cldf|elan)"
                    )));
                }
            }
            Ok(())
        }
        "benchmark" => {
            let seeds: usize = match flag_value(args, "--seeds") {
                Some(raw) => raw.parse::<usize>().map_err(|_| {
                    UtError::Usage(format!(
                        "invalid --seeds '{raw}' (expected integer 1..=5000)"
                    ))
                })?,
                None => 50,
            }
            .clamp(1, 5_000);
            let budget: usize = match flag_value(args, "--budget") {
                Some(raw) => raw.parse::<usize>().map_err(|_| {
                    UtError::Usage(format!(
                        "invalid --budget '{raw}' (expected integer 1..=500)"
                    ))
                })?,
                None => 10,
            }
            .clamp(1, 500);
            let card = ut_first_contact::run_synthetic_benchmark(seeds, budget);
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&card)?);
            } else {
                println!("{}", card.summary());
            }
            Ok(())
        }
        "contamination" => {
            let rep = ut_first_contact::run_contamination_controls();
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&rep)?);
            } else {
                println!(
                    "Historical Contamination Controls: no_evidence_acc={:.1}% bijective_relabel_ok={} negative_markov_abstain={:.0}% iso_abstain={:.0}%",
                    rep.no_evidence_baseline_accuracy * 100.0,
                    rep.bijective_relabel_invariance_ok,
                    rep.negative_markov_abstention_rate * 100.0,
                    rep.isomorphism_abstention_rate * 100.0,
                );
            }
            Ok(())
        }
        "ccg-bench" => phd_cmd::cmd_first_contact_ccg_bench(&args[1..], json_mode),
        "rsa-demo" => phd_cmd::cmd_first_contact_rsa_demo(&args[1..], json_mode),
        "decipher" => phd_cmd::cmd_first_contact_decipher(&args[1..], json_mode),
        "phase2-bench" => phd_cmd::cmd_first_contact_phase2_bench(&args[1..], json_mode),
        "robust-bench" => phd_cmd::cmd_first_contact_robust_bench(&args[1..], json_mode),
        "heldout-bench" => phd_cmd::cmd_first_contact_heldout_bench(&args[1..], json_mode),
        other => Err(UtError::Usage(format!(
            "unknown first-contact subcommand '{other}' (expected init|propose|observe|confirm|retract|summary|interpret|compose|export|contrast|benchmark|contamination|ccg-bench|rsa-demo|decipher|phase2-bench|robust-bench|heldout-bench)"
        ))),
    }
}

fn cmd_fixtures(args: &[String]) -> UtResult<()> {
    let sub = args.first().map(String::as_str).unwrap_or("");
    if sub != "generate" {
        return Err(UtError::Usage(
            "fixtures supports: generate <out_dir>".into(),
        ));
    }
    let dir = PathBuf::from(positional(&args[1..], 0).unwrap_or_else(|| "target/fixtures".into()));
    fs::create_dir_all(&dir)?;
    write_copy(
        dir.join("quarterly-plan.docx"),
        fixtures::synthetic_rich_docx(),
    )?;
    write_copy(
        dir.join("torture-bookmarks.docx"),
        fixtures::synthetic_torture_docx(false),
    )?;
    write_copy(
        dir.join("product-deck.pptx"),
        fixtures::synthetic_rich_pptx(),
    )?;
    write_copy(
        dir.join("sales-q1.xlsx"),
        fixtures::synthetic_formula_xlsx(),
    )?;
    write_copy(
        dir.join("summary-multisheet.xlsx"),
        fixtures::synthetic_multisheet_xlsx(),
    )?;
    write_copy(
        dir.join("captions.vtt"),
        "WEBVTT\n\n00:00:00.000 --> 00:00:02.400\n<v Speaker 1>Welcome to Universal Translator.\n\n00:00:02.500 --> 00:00:05.000\n<v Speaker 1>All files stay completely offline.\n",
    )?;
    write_copy(
        dir.join("glossary.csv"),
        "source,target,forbidden,dnt,domain\nworkspace,Arbeitsbereich,Workspace,false,product\nUniversal Translator,Universal Translator,,true,brand\n",
    )?;
    write_copy(
        dir.join("messages.mf2"),
        ".input {$count :number}\n.match $count\none {{Saved {$count} local file.}}\n* {{Saved {$count} local files.}}\n",
    )?;
    let audio = dir.join("interview-sample.wav");
    let (stage, f) = StagedOutput::open_writer(&audio, &ut_core::JobId::new())?;
    drop(f);
    let digest = ut_first_contact::synthesize_tone_tap_wav(
        &stage.staged_path,
        &[320.0, 440.0, 520.0, 380.0],
        350,
    )?;
    commit_staged_file(&stage.staged_path, &audio, CollisionPolicy::Fail)?;
    let turns = serde_json::json!({"schema_version":1,"mode":"conversation","source_sha256":digest,"recognizer":"Scripted annotations for synthetic tones. No speech recognition.",
        "blocks":[
            {"id":"one","speaker":"A","start_ms":0,"end_ms":350,"text":"Mara pays 12 euros."},
            {"id":"two","speaker":"B","start_ms":430,"end_ms":780,"text":"Nicht 20 Euro."},
            {"id":"three","speaker":"A","start_ms":860,"end_ms":1210,"text":null},
            {"id":"four","speaker":"B","start_ms":1290,"end_ms":1640,"text":"Es sind 12 Euro."}]});
    write_copy(dir.join("turns.json"), serde_json::to_vec_pretty(&turns)?)?;
    println!(
        "Generated synthetic DOCX (rich + torture), PPTX, XLSX (single + multisheet), VTT, glossary CSV, ICU MF2, and WAV fixtures in {}",
        dir.display()
    );
    Ok(())
}

const VALUE_FLAGS: &[&str] = &[
    "--tolerate",
    "--to",
    "--from",
    "--out",
    "--backend",
    "--asr",
    "--langpack",
    "--glossary",
    "--preset",
    "--formality",
    "--collision",
    "--project",
    "--db",
    "--format",
    "--version",
    "--license",
    "--pairs",
    "--min-ram-gb",
    "--name",
    "--file",
    "--trials",
    "--seeds",
    "--examples",
    "--queries",
    "--answers",
    "--study",
    "--save",
    "--example",
    "--budget",
    "--expected-sha256",
    "--text",
    "--tool-budget",
    "--tool-model",
    "--feedback",
    "--audience",
    "--keep",
    "--previous",
    "--compare",
    "--cesa-out",
    "--revise-from",
    "--out-dir",
    "--input-dir",
    "--limit",
    "--if-current",
    "--seed",
    "--ext",
    "--allow-root",
    "--actions",
    "--objects",
    "--partner",
    "--notes",
    "--signal",
    "--action",
    "--object",
    "--meaning",
    "--kind",
    "--document",
    "--explore",
    "--anchor-id",
    "--line",
    "--event",
    "--block",
    "--occurrence",
    "--frames",
    "--at-ms",
    "--correct-event",
    "--audio-range",
    "--subtitle-mode",
    "--n",
    "--setup",
    "--target-seconds",
    "--gap-ms",
    "--brief",
    "--protected-fact",
    "--pun-source",
    "-p",
    "--session",
    "--allow-online",
    "--avatar",
    "--packs",
    "--alpha",
    "--src",
    "--tgt",
    "--iso",
    "--max-chars",
    "--iters",
    "--export-pack",
    "--export-artifacts",
    "--known",
    "--confirm-token",
    "--max-bytes",
    "--max-malformed",
    "--title",
    "--ipc",
    "--model-file",
    "--receipt-file",
    "--loopback",
    "--token-env",
    "--otel-jsonl",
    "--max-requests",
    "--workers",
    "--max-input-bytes",
    "--manifest",
    "--source",
    "--beat-id",
    "--vtt-out",
    "--baseline",
    "--write-baseline",
    "--context",
];

fn validate_value_flags(args: &[String]) -> UtResult<()> {
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "--" {
            break;
        }
        if VALUE_FLAGS.contains(&a.as_str()) {
            let Some(next) = args.get(i + 1) else {
                return Err(UtError::Usage(format!("Flag '{a}' requires a value")));
            };
            if next.starts_with("--") {
                return Err(UtError::Usage(format!(
                    "Flag '{a}' requires a value (got flag '{next}'; use `{a}=<value>` if literal)"
                )));
            }
            i += 2;
            continue;
        }
        i += 1;
    }
    Ok(())
}

pub(crate) fn flag_value(args: &[String], flag: &str) -> Option<String> {
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "--" {
            break;
        }
        if a == flag {
            return args.get(i + 1).cloned();
        }
        if let Some(rest) = a.strip_prefix(&format!("{flag}=")) {
            return Some(rest.to_string());
        }
        if VALUE_FLAGS.contains(&a.as_str()) {
            i += 2;
            continue;
        }
        i += 1;
    }
    None
}

pub(crate) fn flag_values(args: &[String], flag: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "--" {
            break;
        }
        if a == flag {
            if let Some(v) = args.get(i + 1) {
                values.push(v.clone());
            }
            i += 2;
            continue;
        }
        if let Some(rest) = a.strip_prefix(&format!("{flag}=")) {
            values.push(rest.to_string());
            i += 1;
            continue;
        }
        if VALUE_FLAGS.contains(&a.as_str()) {
            i += 2;
            continue;
        }
        i += 1;
    }
    values
}

pub(crate) fn has_flag(args: &[String], flag: &str) -> bool {
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "--" {
            break;
        }
        if a == flag {
            return true;
        }
        if VALUE_FLAGS.contains(&a.as_str()) {
            i += 2;
            continue;
        }
        i += 1;
    }
    false
}

pub(crate) fn positional(args: &[String], index: usize) -> Option<String> {
    let mut pos = Vec::new();
    let mut i = 0;
    let mut after_terminator = false;
    while i < args.len() {
        let a = &args[i];
        if !after_terminator && a == "--" {
            after_terminator = true;
            i += 1;
            continue;
        }
        if !after_terminator {
            if VALUE_FLAGS.contains(&a.as_str()) {
                i += 2;
                continue;
            }
            if a.starts_with("--") {
                i += 1;
                continue;
            }
        }
        pos.push(a.clone());
        i += 1;
    }
    pos.get(index).cloned()
}

fn print_help() {
    println!(
        "Universal Translator (local-first, minimal-dependency Rust CLI)

USAGE:
  translator doctor [--verify-models] [--json]
  translator inspect <file> [--format json-catalog] [--context <context.json>] [--json]
  translator pdf extract <file.pdf> [--out <ir.json>] [--json]
  translator pdf overlay <file.pdf> --out <overlay.html> [--from auto|<lang>] [--to <lang>] [--backend <spec>] [--collision fail|next-available|overwrite] [--json]
  translator pdf ocr-track <file.pdf> [--out <ocr-track.json>] [--collision fail|next-available|overwrite] [--json]
  translator detect <file|text> [--explore <new-packet.json>] [--from auto|<lang>] [--to <lang>] [--backend pack:<id>] [--conformal] [--alpha <f64>] [--code-switches] [--preview-base64] [--json]
  translator frame analyze (--src <text> | --file <path>) [--tgt <text> --from <lang> --to <lang>] [--clusivity] [--evidential] [--honorific] [--json]
  translator langpack ingest-igt <file.txt> --iso <tag> --name <name> --out <pack.json> [--to <tag>] [--json]
  translator langpack retrieve <pack.json> --text <str> [--max-chars <n>] [--json]
  translator langpack verify <pack.json> --src <str> --tgt <str> [--json]
  translator langpack draft <pack.json> <text> [--to <lang>] [--json]
  translator morphology segment <file.txt> [--iters <n>] [--json]
  translator audio prosody|motifs <file.wav> [--allow-ffmpeg] [--json]
  translator discover text <file> [--json]
  translator discover audio <wav> [--json]
  translator discover visual <png|pgm|json> [--json]
  translator discover bench [--seeds N] [--export-pack <pack.json>] [--export-artifacts <dir>] [--json]
  translator discover stress-bench [--seeds N] [--export-artifacts <dir>] [--json]
  translator decipher cognates <unknown_words.txt> --known <known_lexicon.json> [--export-pack <pack.json>] [--json]
  translator translate <file> --to <lang> [--from auto|<lang>] [--out <path>] [--preset <file.ut-preset.json>]
                       [--format json-catalog] [--context <context.json>]
                       [--langpack <pack.json>] [--revise-from <doc_rev_id>]
                       [--backend fake|fake:expand|index:q4|index:q6|hy-mt3:7b|pack:<id>@<version>|llama-cli:<gguf>|llama-server-gguf:<gguf>|ollama:<model>]
                       [--glossary <csv|tbx>] [--formality default|formal|informal|polite]
                       [--collision fail|next-available|overwrite] [--mirror-vml-fallback] [--translate-comments] [--no-translate-notes] [--translate-master-text]
                       [--subtitle-mode preserve-cues|resegment-turns] [--bilingual] [--receipt] [--project <id>] [--db <path>] [--json]
  translator batch <input_dir> --to <lang> --out-dir <dir> [--from auto|<lang>] [--preset <file>] [--formality <f>] [--recursive] [--resume] [--limit N] [--strict] [--ext docx,pptx,md] [--backend <spec>] [--json]
  translator comedy check <file.txt|.utset> [--keep <phrase>] [--setup <phrase>] [--target-seconds <sec>] [--gap-ms <ms>] [--dialogue] [--brief <brief.json>] [--audience <register>] [--protected-fact <fact>] [--pun-source <phrase>] [--json]
  translator comedy diff <before.txt|.utset> <after.txt|.utset> [--keep <phrase>] [--setup <phrase>] [--target-seconds <sec>] [--gap-ms <ms>] [--dialogue] [--json]
  translator comedy repair <file.utset> --beat-id <id> --text <line> [--out <repaired.utset>] [--vtt-out <captions.vtt>] [--gap-ms <ms>] [--json]
  translator comedy [text | --file <path>] --to <lang> --audience <room-and-style> --backend ollama:<model> [--format angles|adapt|dialogue|minute|set] [--keep exact-phrase] [--out script.txt] [--json]
  translator joke|tutor [text | --file <document|image.png>] --to <lang> --audience <place-and-style> --backend ollama:<model> [--feedback <request>] [--previous <reply>] [--json]
  Tutor options include --tool-budget <0..6> and --tool-model <index:q4|index:q6|hy-mt3:7b|ollama:model>
  translator image <file.png> --to <lang> [--from auto|<lang>] --backend index:q4|index:q6|ollama:<vision-model> [--out <file>] [--json]
  translator text [<string>|-] --to <lang> [--from <lang>] [--preset <file>] [--formality <f>] [--backend <spec>] [--glossary <csv|tbx>] [--out <path>] [--json]
  translator transcribe <audio> --out <file.srt|file.vtt|file.ut-transcript.json> [--from <lang>] [--asr parakeet|fake|whisper-cli:<model.bin>] [--allow-ffmpeg] [--json]
  translator jobs list [--db <path>] [--json]
  translator jobs resume <job_id> [--db <path>] [--json]
  translator jobs purge <project_id> (--preview | --confirm-token <sha256> | --confirm-interactive) [--db <path>] [--json]
  translator jobs retry-save <job_id> [--collision fail|next-available|overwrite] [--db <path>] [--json]
  translator tm import|export|stats [--project <id>] [--from <lang>] [--to <lang>] [--out <file.tmx>] [--db <path>] [--json]
  translator models list|verify [--json]
  translator models import <id> <file> [--version 1.0.0] [--license <SPDX>] [--pairs en-de,en-US:fr-CA] [--min-ram-gb 8] [--backend llama_gguf] [--json]
  translator models remove <id> [--json]   (removes all versions)
  translator glossary convert|import|diff <file> [<file2>] --from <src> --to <tgt> [--format tbx|csv] [--project <id>] [--db <path>]
  translator preset init|show|validate <file.ut-preset.json> [--name <n>] [--project <id>] [--from <l>] [--to <l>] [--formality <f>] [--glossary <g>] [--embed-glossary] [--json]
  translator review check <source.txt> <translation.txt> --from <lang> --to <lang> [--json]
  translator review revisions|list|approve|retry|polish|reject-polish|impact|export-xliff|import-xliff|export-doc|align [--changed-only] [--format json-catalog] [--context <context.json>] [--db <path>] [--json]
  translator eval short-film --file <contrasts.json> [--baseline <file>] [--write-baseline <file>] [--json]
  translator eval index-prompt --file <examples.json> [--json]
  translator eval quick [--trials 1..100] --text <sample> --to <lang> --backend <spec> [--from <lang>] [--glossary <file>] [--json]\n  translator eval run --backend <spec> [--compare <spec_b>] [--cesa-out <file.jsonl>] [--json]
  translator mcp-serve --allow-root <dir> [--backend <spec>]
  translator completions bash|zsh|fish|powershell
  translator --version | -V
  translator replay <track.json> --file <media> --from <lang> --to <lang> --backend <spec> [--glossary <file>] [--block <id> --text <correction> | --occurrence <id> --text <correction>] [--at-ms <ms>] [--out <track.vtt>] [--json]
  translator replay link --frames <frames.json> --file <media> --out <track.json> [--json]
  translator live-captions <passes.json> [--n 1..4 | --sweep | --syntax-compare [--to <lang>] [--n 1..4] | --playback [--n 1..4]] [--json]
  translator explore new|add <packet.json> --file <transcription.txt> [--no-export]
  translator explore patterns (--example 0|1|2 | --study FILE | --examples FILE --queries FILE [--answers FILE]) [--adaptive|--strict] [--save FILE] [--json]
  translator explore lab [--seed N] [--seeds N] [--out-dir <folder>] [--json]
  translator explore batch <packet.json> --input-dir <folder> --out-dir <folder> [--recursive] [--resume] [--limit N] [--json]
  translator explore compare <packet.json> --file <separate-transcription.txt> [--json]
  translator explore segment <packet.json> --document 1 --line 1 --signal <token> [--json]
  translator explore anchor <packet.json> --document 1 --line 1 --signal <token> --meaning <reading> --kind name|parallel|glossary|grammar
  translator explore worksheet <packet.json> --document N --out <worksheet.json>
  translator explore import <packet.json> --file <cited-anchors.json>\n  translator explore undo <packet.json> [--anchor-id N]\n  translator explore report <packet.json> [--out <findings.json>] [--json]
  translator first-contact init|propose|observe|confirm|retract|summary|interpret|compose|export <session.json> [--json]
  translator first-contact contrast [study.json] [--tolerate 0..8 | --bayesian] [--json]
  translator first-contact benchmark|contamination [--seeds N] [--budget N] [--json]
  translator first-contact ccg-bench|rsa-demo|phase2-bench [--json]
  translator first-contact robust-bench [--seeds N] [--json]
  translator first-contact heldout-bench [--seeds N] [--budget N] [--folds N] [--json]
  translator first-contact decipher <corpus.txt> [--shuffle-control] [--json]
  Note: local llama.cpp worker decoding honors UT_LLAMA_GBNF=1, UT_LLAMA_GBNF_ON_RETRY=1, and UT_LLAMA_LOGPROBS=1.
  translator agent [-p <prompt> | --rpc] [--ephemeral] [--session <file.jsonl>] [--project <id>] [--from <lang>] [--to <lang>] [--backend <spec>] [--allow-online offline|ask|allowlist] [--name <name>] [--avatar ink|ocean|amber|jade|custom|off] [--packs <dir>] [--db <path>] [--json]
  translator tui [--ephemeral] [--session <file.jsonl>] [--project <id>] [--backend <spec>] [--allow-online offline|ask|allowlist] [--name <name>] [--db <path>]
  translator conllu inspect <file> [--max-bytes N] [--json]
  translator conllu export <file> --format text|igt|igt-json|conllu [--out <path>] [--max-bytes N] [--json]
  translator tei extract <file.xml> [--out <path>] [--max-bytes N] [--json]
  translator tei export <file.jsonl> --out <file.xml> [--title T] [--max-bytes N] [--json]
  translator jsonl validate <file> [--max-malformed N] [--max-bytes N] [--json]
  translator jsonl convert <file> --to jsonl|tei [--out <path>] [--title T] [--max-bytes N] [--json]
  translator serve (--self-test | --stdio | --ipc <endpoint> | --loopback 127.0.0.1:<port>) [--backend <spec>] [--ephemeral] [--token-env <VAR>] [--otel-jsonl <path>] [--max-requests N] [--workers 1..16] [--max-input-bytes N] [--json]
  translator manifest create <in_file> [--out <out_file>] --manifest <manifest.json> [--model-file <file>] [--langpack <pack>] [--receipt-file <file>] [--seed N] [--json]
  translator manifest verify <manifest.json> [--source <file>] [--out <file>] [--model-file <file>] [--langpack <file>] [--receipt-file <file>] [--check-binary] [--json]
  translator fixtures generate <out_dir>"
    );
}
