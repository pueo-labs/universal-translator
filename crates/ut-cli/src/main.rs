mod mcp;

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode as StdExitCode;

use ut_core::{
    CancelToken, CollisionPolicy, ExitCode, Glossary, StyleProfile, UtError, UtResult,
};
use ut_engine::{
    BatchJobOptions, SubtitleMode, TranslateJobOptions, approve_review_segment, default_db_path,
    detect_file_language, export_review_xliff, export_reviewed_document, import_review_xliff,
    inspect_file, load_review_rows, polish_review_segment, reject_polish_segment, resume_job,
    retry_review_segment, retry_save_job, transcribe_audio_file, translate_batch_directory,
    translate_file, translate_text,
};
use ut_ooxml::{OoxmlPolicy, extract_segments_stream, fixtures};
use ut_registry::ModelRegistry;
use ut_store::{SegmentProvenance, StoredSegment, StoredSegmentRevision, UtStore};

fn main() -> StdExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    // Hidden multi-call isolated worker mode (zero TCP, stdio NDJSON pipes!)
    if args.first().map(String::as_str) == Some("__worker") {
        let backend = flag_value(&args, "--backend").unwrap_or_else(|| "fake".into());
        let expected_sha = flag_value(&args, "--expected-sha256");
        let code = ut_worker::run_worker_stdio_loop(&backend, expected_sha);
        return StdExitCode::from(code as u8);
    }

    let json_mode = has_flag(&args, "--json");
    match run_cli(&args, json_mode) {
        Ok(()) => StdExitCode::from(ExitCode::OK as u8),
        Err(err) => {
            let code = err.exit_code();
            if json_mode {
                let payload = serde_json::json!({
                    "schema_version": ut_core::SCHEMA_VERSION,
                    "ok": false,
                    "exit_code": code,
                    "error": err.to_string(),
                });
                println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
            } else {
                eprintln!("error: {}", ut_core::sanitize_terminal_text(&err.to_string()));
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
    if matches!(cmd, "-h" | "--help" | "help") {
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

    match cmd {
        "inspect" => cmd_inspect(&args[1..], json_mode),
        "detect" => cmd_detect(&args[1..], json_mode),
        "translate" => cmd_translate(&args[1..], json_mode),
        "batch" => cmd_batch(&args[1..], json_mode),
        "text" => cmd_text(&args[1..], json_mode),
        "transcribe" => cmd_transcribe(&args[1..], json_mode),
        "jobs" => cmd_jobs(&args[1..], json_mode),
        "tm" => cmd_tm(&args[1..], json_mode),
        "models" => cmd_models(&args[1..], json_mode),
        "glossary" => cmd_glossary(&args[1..], json_mode),
        "review" => cmd_review(&args[1..], json_mode),
        "eval" => cmd_eval(&args[1..], json_mode),
        "mcp-serve" => cmd_mcp_serve(&args[1..]),
        "first-contact" => cmd_first_contact(&args[1..], json_mode),
        "fixtures" => cmd_fixtures(&args[1..]),
        other => Err(UtError::Usage(format!(
            "unknown subcommand '{other}'. Run `translator --help`."
        ))),
    }
}

fn load_glossary_file(path: &str, src_lang: &str, tgt_lang: &str) -> UtResult<Glossary> {
    let raw = fs::read_to_string(path)?;
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".tbx") || lower.ends_with(".xml") || raw.trim_start().starts_with("<?xml") || raw.contains("<tbx") {
        Ok(Glossary::from_tbx(path, &raw))
    } else {
        Ok(Glossary::from_delimited(path, &raw, src_lang, tgt_lang))
    }
}

fn parse_collision(args: &[String]) -> UtResult<CollisionPolicy> {
    match flag_value(args, "--collision").as_deref() {
        Some("next-available") => Ok(CollisionPolicy::NextAvailable),
        Some("overwrite") => Ok(CollisionPolicy::Overwrite),
        Some("fail") | None => Ok(CollisionPolicy::Fail),
        Some(other) => Err(UtError::Usage(format!(
            "invalid --collision '{other}' (expected fail|next-available|overwrite)"
        ))),
    }
}

fn cmd_inspect(args: &[String], json_mode: bool) -> UtResult<()> {
    let path = positional(args, 0)
        .ok_or_else(|| UtError::Usage("inspect requires an input file path".into()))?;
    let report = inspect_file(Path::new(&path), &OoxmlPolicy::default())?;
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
            message: format!("{} blocking issue(s) prevent safe translation", report.blockers.len()),
        });
    }
    Ok(())
}

fn cmd_translate(args: &[String], json_mode: bool) -> UtResult<()> {
    let input = positional(args, 0)
        .ok_or_else(|| UtError::Usage("translate requires an input file path".into()))?;
    let target_lang = flag_value(args, "--to")
        .ok_or_else(|| UtError::Usage("translate requires --to <lang>".into()))?;
    let source_lang = flag_value(args, "--from").unwrap_or_else(|| "en".into());
    let output_path = flag_value(args, "--out").map(PathBuf::from);
    let backend_spec = flag_value(args, "--backend").unwrap_or_else(|| "fake".into());
    let asr_spec = flag_value(args, "--asr").unwrap_or_else(|| "fake".into());
    let project_id = flag_value(args, "--project").unwrap_or_else(|| "default".into());
    let db_path = flag_value(args, "--db").map(PathBuf::from);
    let formality = flag_value(args, "--formality").unwrap_or_else(|| "default".into());
    let collision = parse_collision(args)?;

    let glossary = if let Some(gp) = flag_value(args, "--glossary") {
        Some(load_glossary_file(&gp, &source_lang, &target_lang)?)
    } else {
        None
    };

    let mut style = StyleProfile::default_for(&target_lang);
    style.formality = formality;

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

    let subtitle_mode = match flag_value(args, "--subtitle-mode").as_deref() {
        Some("resegment-turns") => SubtitleMode::ResegmentTurns,
        Some("preserve-cues") | None => SubtitleMode::PreserveCues,
        Some(other) => {
            return Err(UtError::Usage(format!(
                "invalid --subtitle-mode '{other}' (expected preserve-cues|resegment-turns)"
            )));
        }
    };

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
    };

    let receipt = translate_file(&opts, &CancelToken::new())?;
    print_receipt(&receipt, json_mode)?;
    Ok(())
}

fn cmd_detect(args: &[String], json_mode: bool) -> UtResult<()> {
    let target = positional(args, 0)
        .ok_or_else(|| UtError::Usage("detect requires a file path or text string".into()))?;
    let p = Path::new(&target);
    let det = if p.is_file() {
        detect_file_language(p)?
    } else {
        ut_core::detect_language(&target)
    };
    if json_mode {
        println!("{}", serde_json::to_string_pretty(&det)?);
    } else {
        println!(
            "lang={} script={} confidence={:.0}% low_confidence={}",
            det.lang,
            det.script,
            det.confidence * 100.0,
            det.low_confidence
        );
    }
    Ok(())
}

fn cmd_batch(args: &[String], json_mode: bool) -> UtResult<()> {
    let input_dir = positional(args, 0)
        .ok_or_else(|| UtError::Usage("batch requires <input_dir> --to <lang> --out-dir <dir>".into()))?;
    let target_lang = flag_value(args, "--to")
        .ok_or_else(|| UtError::Usage("batch requires --to <lang>".into()))?;
    let output_dir = flag_value(args, "--out-dir")
        .ok_or_else(|| UtError::Usage("batch requires --out-dir <dir>".into()))?;
    let source_lang = flag_value(args, "--from").unwrap_or_else(|| "auto".into());
    let backend_spec = flag_value(args, "--backend").unwrap_or_else(|| "fake".into());
    let asr_spec = flag_value(args, "--asr").unwrap_or_else(|| "fake".into());
    let project_id = flag_value(args, "--project").unwrap_or_else(|| "batch".into());
    let db_path = flag_value(args, "--db").map(PathBuf::from);
    let collision = parse_collision(args)?;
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
        None
    };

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
        style: StyleProfile::default_for(&target_lang),
        collision,
        allow_ffmpeg: has_flag(args, "--allow-ffmpeg"),
        write_receipt_files: has_flag(args, "--receipt"),
    };
    let report = translate_batch_directory(&opts, &CancelToken::new())?;
    if json_mode {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!(
            "Batch finished: {}/{} succeeded, {} failed ({} ms) -> {}",
            report.succeeded, report.total_files, report.failed, report.elapsed_ms, report.output_dir
        );
        for f in &report.files {
            println!("  [{}] {}", f.status, f.source_path);
        }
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

fn cmd_text(args: &[String], json_mode: bool) -> UtResult<()> {
    let text = positional(args, 0)
        .ok_or_else(|| UtError::Usage("text requires a text string argument".into()))?;
    let target_lang = flag_value(args, "--to")
        .ok_or_else(|| UtError::Usage("text requires --to <lang>".into()))?;
    let source_lang = flag_value(args, "--from").unwrap_or_else(|| "en".into());
    let backend = flag_value(args, "--backend").unwrap_or_else(|| "fake".into());
    let glossary = if let Some(gp) = flag_value(args, "--glossary") {
        Some(load_glossary_file(&gp, &source_lang, &target_lang)?)
    } else {
        None
    };
    let style = StyleProfile::default_for(&target_lang);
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
    if json_mode {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "schema_version": ut_core::SCHEMA_VERSION,
                "source": text,
                "translation": translated,
                "model": model,
                "warnings": warnings,
            }))?
        );
    } else {
        println!("{}", ut_core::sanitize_terminal_text(&translated));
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
        UtError::Usage("transcribe requires --out <file.srt|file.vtt|file.ut-transcript.json>".into())
    })?;
    let source_lang = flag_value(args, "--from").unwrap_or_else(|| "en".into());
    let asr_spec = flag_value(args, "--asr").unwrap_or_else(|| "fake".into());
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

fn cmd_jobs(args: &[String], json_mode: bool) -> UtResult<()> {
    let sub = args.first().map(String::as_str).unwrap_or("list");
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
            let path = retry_save_job(&job_id, &db_path, CollisionPolicy::Overwrite)?;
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
        "purge" => {
            let project_id = positional(&args[1..], 0)
                .ok_or_else(|| UtError::Usage("jobs purge requires <project_id>".into()))?;
            let mut store = UtStore::open(&db_path)?;
            store.purge_project(&project_id)?;
            if json_mode {
                println!("{}", serde_json::json!({"ok": true, "purged_project": project_id}));
            } else {
                println!("Purged project '{project_id}' from {}", db_path.display());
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
            let xml = fs::read_to_string(&file)?;
            let mut store = UtStore::open(&db_path)?;
            store.ensure_project(&project_id, &project_id, &src, &tgt, &style)?;
            let n = store.import_tmx_14b(&project_id, &xml, &src, &tgt, &style.hash().0)?;
            if json_mode {
                println!(
                    "{}",
                    serde_json::json!({"ok": true, "project": project_id, "imported_units": n, "provenance": "ImportedExternal"})
                );
            } else {
                println!("Imported {n} TMX unit(s) into project '{project_id}' as ImportedExternal");
            }
            Ok(())
        }
        "export" => {
            let src = flag_value(args, "--from").unwrap_or_else(|| "en".into());
            let tgt = flag_value(args, "--to").unwrap_or_else(|| "de".into());
            let store = UtStore::open(&db_path)?;
            let tmx = store.export_tmx_14b(&project_id, &src, &tgt)?;
            if let Some(out) = flag_value(args, "--out") {
                fs::write(&out, &tmx)?;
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
                println!("No local model packs installed. Use `translator models import <pack_id> <file>` explicitly.");
            } else {
                for p in packs {
                    println!("{} v{} [{}] ({})", p.pack_id, p.version, p.backend, p.license_spdx);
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
            let license = flag_value(args, "--license").unwrap_or_else(|| "Apache-2.0".into());
            let m = reg.import_local_file(
                &pack_id,
                &version,
                "llama_gguf",
                &license,
                vec!["en-de".into(), "en-ja".into()],
                8 * 1024 * 1024 * 1024,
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
            let pack_id = positional(&args[1..], 0)
                .ok_or_else(|| UtError::Usage("models remove requires <pack_id>".into()))?;
            let gced = reg.remove_pack(&pack_id)?;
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
        other => Err(UtError::Usage(format!("unknown models subcommand '{other}'"))),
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
        _ => Err(UtError::Usage(
            "glossary supports: convert <csv|tbx> --format tbx|csv | import <csv|tbx> --project <id>".into(),
        )),
    }
}

fn cmd_review(args: &[String], json_mode: bool) -> UtResult<()> {
    let sub = args.first().map(String::as_str).unwrap_or("");
    let db_path = flag_value(args, "--db")
        .map(PathBuf::from)
        .unwrap_or_else(default_db_path);
    match sub {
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
            let rows = load_review_rows(&db_path, &doc_rev_id)?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&rows)?);
            } else {
                for r in rows {
                    println!(
                        "{}  [{:?}]  {}\n    SRC: {}\n    TGT: {}",
                        ut_core::sanitize_terminal_text(&r.seg_id),
                        r.provenance,
                        ut_core::sanitize_terminal_text(&r.locator_display),
                        ut_core::sanitize_terminal_text(&r.source_wire),
                        ut_core::sanitize_terminal_text(&r.target_wire)
                    );
                }
            }
            Ok(())
        }
        "approve" => {
            let doc_rev_id = positional(&args[1..], 0)
                .ok_or_else(|| UtError::Usage("review approve requires <doc_rev_id> <seg_id>".into()))?;
            let seg_id = positional(&args[1..], 1)
                .ok_or_else(|| UtError::Usage("review approve requires <doc_rev_id> <seg_id>".into()))?;
            let edited = flag_value(args, "--text");
            let commit_tm = !has_flag(args, "--no-tm");
            let (rev_id, tm_id) =
                approve_review_segment(&db_path, &doc_rev_id, &seg_id, edited.as_deref(), commit_tm)?;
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
            let doc_rev_id = positional(&args[1..], 0)
                .ok_or_else(|| UtError::Usage("review retry requires <doc_rev_id> <seg_id>".into()))?;
            let seg_id = positional(&args[1..], 1)
                .ok_or_else(|| UtError::Usage("review retry requires <doc_rev_id> <seg_id>".into()))?;
            let backend = flag_value(args, "--backend").unwrap_or_else(|| "fake".into());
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
            let doc_rev_id = positional(&args[1..], 0)
                .ok_or_else(|| UtError::Usage("review polish requires <doc_rev_id> <seg_id>".into()))?;
            let seg_id = positional(&args[1..], 1)
                .ok_or_else(|| UtError::Usage("review polish requires <doc_rev_id> <seg_id>".into()))?;
            let backend = flag_value(args, "--backend").unwrap_or_else(|| "fake".into());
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
                println!("Polished '{seg_id}' -> {id} (base preserved; use `review approve` or `review reject-polish`)");
            } else {
                println!("Polish rejected by InvariantManifest ({} warning(s))", warns.len());
            }
            Ok(())
        }
        "reject-polish" => {
            let doc_rev_id = positional(&args[1..], 0)
                .ok_or_else(|| UtError::Usage("review reject-polish requires <doc_rev_id> <seg_id>".into()))?;
            let seg_id = positional(&args[1..], 1)
                .ok_or_else(|| UtError::Usage("review reject-polish requires <doc_rev_id> <seg_id>".into()))?;
            reject_polish_segment(&db_path, &doc_rev_id, &seg_id)?;
            if json_mode {
                println!("{}", serde_json::json!({"ok": true, "reverted": seg_id}));
            } else {
                println!("Reverted '{seg_id}' back to base revision");
            }
            Ok(())
        }
        "export-xliff" => {
            let doc_rev_id = positional(&args[1..], 0)
                .ok_or_else(|| UtError::Usage("review export-xliff requires <doc_rev_id>".into()))?;
            let xml = export_review_xliff(&db_path, &doc_rev_id)?;
            if let Some(out) = flag_value(args, "--out") {
                fs::write(&out, &xml)?;
                println!("Exported XLIFF 2.2 -> {out}");
            } else {
                print!("{xml}");
            }
            Ok(())
        }
        "import-xliff" => {
            let doc_rev_id = positional(&args[1..], 0)
                .ok_or_else(|| UtError::Usage("review import-xliff requires <doc_rev_id> <file.xlf>".into()))?;
            let file = positional(&args[1..], 1)
                .ok_or_else(|| UtError::Usage("review import-xliff requires <doc_rev_id> <file.xlf>".into()))?;
            let xml = fs::read_to_string(&file)?;
            let n = import_review_xliff(&db_path, &doc_rev_id, &xml, has_flag(args, "--approve-final"))?;
            if json_mode {
                println!("{}", serde_json::json!({"ok": true, "updated_segments": n}));
            } else {
                println!("Imported {n} reviewed XLIFF 2.2 segment(s) into '{doc_rev_id}'");
            }
            Ok(())
        }
        "export-doc" => {
            let doc_rev_id = positional(&args[1..], 0)
                .ok_or_else(|| UtError::Usage("review export-doc requires <doc_rev_id> --out <path>".into()))?;
            let out = flag_value(args, "--out")
                .ok_or_else(|| UtError::Usage("review export-doc requires --out <path>".into()))?;
            let collision = parse_collision(args)?;
            let written = export_reviewed_document(&db_path, &doc_rev_id, Path::new(&out), collision)?;
            if json_mode {
                println!(
                    "{}",
                    serde_json::json!({"ok": true, "output_path": written.display().to_string()})
                );
            } else {
                println!("Exported reviewed clean copy -> {}", written.display());
            }
            Ok(())
        }
        "align" => {
            let old_path = positional(&args[1..], 0)
                .ok_or_else(|| UtError::Usage("review align requires <old_file> <new_file>".into()))?;
            let new_path = positional(&args[1..], 1)
                .ok_or_else(|| UtError::Usage("review align requires <old_file> <new_file>".into()))?;
            let src_lang = flag_value(args, "--from").unwrap_or_else(|| "en".into());
            let tgt_lang = flag_value(args, "--to").unwrap_or_else(|| "de".into());
            let style = StyleProfile::default_for(&tgt_lang);
            let style_hash = style.hash().0;

            let (_, old_segs, _) =
                extract_segments_stream(fs::File::open(&old_path)?, &OoxmlPolicy::default())?;
            let (_, new_segs, _) =
                extract_segments_stream(fs::File::open(&new_path)?, &OoxmlPolicy::default())?;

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
        other => Err(UtError::Usage(format!(
            "unknown review subcommand '{other}' (expected revisions|list|approve|retry|polish|reject-polish|export-xliff|import-xliff|export-doc|align)"
        ))),
    }
}

fn cmd_eval(args: &[String], json_mode: bool) -> UtResult<()> {
    let sub = args.first().map(String::as_str).unwrap_or("run");
    if sub != "run" {
        return Err(UtError::Usage(
            "eval supports: run --backend <spec> [--compare <spec_b>] [--cesa-out <file.jsonl>] [--json]".into(),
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
            fs::write(&out_path, &jsonl)?;
            let key_path = format!("{out_path}.unblind-key.json");
            fs::write(&key_path, &key_json)?;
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
            "7-Axis Offline Eval Scorecard — {} ({}, network_zero_egress={})",
            card.model_id, card.execution_mode, card.offline_zero_egress_verified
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
            "  Axis 7 · Zero-Egress Offline: {}",
            card.offline_zero_egress_verified
        );
    }
    Ok(())
}

fn cmd_mcp_serve(args: &[String]) -> UtResult<()> {
    let root = flag_value(args, "--allow-root").ok_or_else(|| {
        UtError::Usage(
            "mcp-serve requires explicit --allow-root <dir> (refuses unconfined filesystem access)".into(),
        )
    })?;
    let pinned_backend = flag_value(args, "--backend");
    mcp::run_mcp_stdio_server(Path::new(&root), pinned_backend.as_deref())
}

#[derive(serde::Serialize, serde::Deserialize)]
struct FirstContactSessionFile {
    ontology: ut_first_contact::WorldOntology,
    bundle: ut_first_contact::SessionBundle,
}

fn load_fc_file(path: &str) -> UtResult<FirstContactSessionFile> {
    let raw = fs::read_to_string(path)?;
    Ok(serde_json::from_str(&raw)?)
}

fn save_fc_file(path: &str, data: &FirstContactSessionFile) -> UtResult<()> {
    fs::write(path, serde_json::to_string_pretty(data)?)?;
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
        "init" => {
            let file = positional(&args[1..], 0)
                .ok_or_else(|| UtError::Usage("first-contact init requires <session.json>".into()))?;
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
            let notes = flag_value(args, "--notes")
                .unwrap_or_else(|| "Explicit local-only First Contact session; consent required for export.".into());
            let consent = ConsentManifest {
                participants: vec!["local_user".into(), partner],
                local_only: true,
                allow_export: true,
                notes,
            };
            let ws = FirstContactSessionFile {
                ontology: WorldOntology { actions, objects },
                bundle: SessionBundle::new(format!("fc-{}", ut_core::JobId::new()), consent),
            };
            save_fc_file(&file, &ws)?;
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
        "propose" => {
            let file = positional(&args[1..], 0)
                .ok_or_else(|| UtError::Usage("first-contact propose requires <session.json>".into()))?;
            let mut ws = load_fc_file(&file)?;
            let adapter = ExactBoedAdapter::default();
            let state = adapter.infer(&ws.bundle, &ws.ontology);
            let proposal = adapter.propose_next_experiment(&ws.bundle, &ws.ontology);
            ws.bundle.inference_snapshot = Some(state);
            save_fc_file(&file, &ws)?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&proposal)?);
            } else if let Some(p) = proposal {
                println!(
                    "Next Highest-EIG Experiment: action='{}' object='{}' (EIG={:.3} bits) — {}",
                    p.action, p.object, p.expected_information_gain, p.rationale
                );
            } else {
                println!("No further experiment needed — posterior uniquely resolved.");
            }
            Ok(())
        }
        "observe" => {
            let file = positional(&args[1..], 0)
                .ok_or_else(|| UtError::Usage("first-contact observe requires <session.json>".into()))?;
            let sig_str = flag_value(args, "--signal")
                .ok_or_else(|| UtError::Usage("first-contact observe requires --signal \"tok1 tok2\"".into()))?;
            let action = flag_value(args, "--action")
                .ok_or_else(|| UtError::Usage("first-contact observe requires --action <act>".into()))?;
            let object = flag_value(args, "--object")
                .ok_or_else(|| UtError::Usage("first-contact observe requires --object <obj>".into()))?;
            let tokens: Vec<String> = sig_str.split_whitespace().map(ToString::to_string).collect();
            let mut ws = load_fc_file(&file)?;

            let signal = if let Some(range) = flag_value(args, "--audio-range") {
                let mut parts = range.split(':');
                let start_ms: u64 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                let end_ms: u64 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(start_ms + 500);
                SignalAnchor::AudioRange {
                    asset_sha256: ut_core::sha256_str(&sig_str),
                    start_ms,
                    end_ms,
                    tokens,
                }
            } else {
                SignalAnchor::Glyphs { tokens }
            };

            let feedback = if let Some(corr_id) = flag_value(args, "--correct-event")
                .and_then(|s| s.parse::<u64>().ok())
            {
                Some(PartnerFeedback::Corrected {
                    replaces_event_id: corr_id,
                    corrected_action: action.clone(),
                    corrected_object: object.clone(),
                })
            } else {
                match flag_value(args, "--feedback").as_deref() {
                    Some("rejected") => Some(PartnerFeedback::Rejected),
                    _ => Some(PartnerFeedback::Accepted),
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
            save_fc_file(&file, &ws)?;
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
            let file = positional(&args[1..], 0)
                .ok_or_else(|| UtError::Usage("first-contact interpret requires <session.json>".into()))?;
            let sig_str = flag_value(args, "--signal")
                .ok_or_else(|| UtError::Usage("first-contact interpret requires --signal \"tok1 tok2\"".into()))?;
            let tokens: Vec<String> = sig_str.split_whitespace().map(ToString::to_string).collect();
            let ws = load_fc_file(&file)?;
            let adapter = ExactBoedAdapter::default();
            let outcome = adapter.interpret_inbound(&ws.bundle, &ws.ontology, &tokens);
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&outcome)?);
            } else {
                match outcome {
                    PredictionOutcome::Confident { prediction, posterior } => {
                        println!("CONFIDENT: {prediction} (posterior={:.1}%)", posterior * 100.0);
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
            let file = positional(&args[1..], 0)
                .ok_or_else(|| UtError::Usage("first-contact compose requires <session.json>".into()))?;
            let action = flag_value(args, "--action")
                .ok_or_else(|| UtError::Usage("first-contact compose requires --action <act>".into()))?;
            let object = flag_value(args, "--object")
                .ok_or_else(|| UtError::Usage("first-contact compose requires --object <obj>".into()))?;
            let ws = load_fc_file(&file)?;
            let adapter = ExactBoedAdapter::default();
            let outcome = adapter.compose_outbound(&ws.bundle, &ws.ontology, &action, &object);
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&outcome)?);
            } else {
                match outcome {
                    PredictionOutcome::Confident { prediction, posterior } => {
                        println!("OUTBOUND: {prediction} (posterior={:.1}%)", posterior * 100.0);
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
            let file = positional(&args[1..], 0)
                .ok_or_else(|| UtError::Usage("first-contact export requires <session.json>".into()))?;
            let fmt = flag_value(args, "--format").unwrap_or_else(|| "cldf".into());
            let out = flag_value(args, "--out")
                .ok_or_else(|| UtError::Usage("first-contact export requires --out <path>".into()))?;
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
                    fs::write(dir.join("examples.csv"), csv)?;
                    fs::write(dir.join("cldf-metadata.json"), meta)?;
                    println!("Exported CLDF package (examples.csv + cldf-metadata.json) -> {}", dir.display());
                }
                "elan" => {
                    let eaf = ws.bundle.export_elan_eaf();
                    fs::write(&out, eaf)?;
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
            let seeds: usize = flag_value(args, "--seeds")
                .and_then(|s| s.parse().ok())
                .unwrap_or(50)
                .clamp(1, 5_000);
            let budget: usize = flag_value(args, "--budget")
                .and_then(|s| s.parse().ok())
                .unwrap_or(10)
                .clamp(1, 500);
            let card = ut_first_contact::run_synthetic_benchmark(seeds, budget);
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&card)?);
            } else {
                println!(
                    "First Contact Synthetic Proof ({} seeds, budget={} turns):",
                    card.seeds_evaluated, card.interaction_budget
                );
                for p in &card.policies {
                    println!(
                        "  {:?}: inbound_heldout={:.1}% outbound_heldout={:.1}% wrong_confident={:.2}% iso_abstain={:.0}% corr_ok={}",
                        p.policy,
                        p.inbound_heldout_accuracy * 100.0,
                        p.outbound_heldout_accuracy * 100.0,
                        p.wrong_confident_rate * 100.0,
                        p.isomorphism_abstention_rate * 100.0,
                        p.correction_recovery_ok
                    );
                }
                println!(
                    "  restart+adapter_swap_invariant={}  tone_wav_modality_verified={}",
                    card.restart_and_adapter_swap_invariant, card.tone_modality_verified
                );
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
        other => Err(UtError::Usage(format!(
            "unknown first-contact subcommand '{other}' (expected init|propose|observe|interpret|compose|export|benchmark|contamination)"
        ))),
    }
}

fn cmd_fixtures(args: &[String]) -> UtResult<()> {
    let sub = args.first().map(String::as_str).unwrap_or("");
    if sub != "generate" {
        return Err(UtError::Usage("fixtures supports: generate <out_dir>".into()));
    }
    let dir = PathBuf::from(
        positional(&args[1..], 0).unwrap_or_else(|| "target/fixtures".into()),
    );
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("quarterly-plan.docx"), fixtures::synthetic_rich_docx())?;
    fs::write(dir.join("torture-bookmarks.docx"), fixtures::synthetic_torture_docx(false))?;
    fs::write(dir.join("product-deck.pptx"), fixtures::synthetic_rich_pptx())?;
    fs::write(dir.join("sales-q1.xlsx"), fixtures::synthetic_formula_xlsx())?;
    fs::write(dir.join("summary-multisheet.xlsx"), fixtures::synthetic_multisheet_xlsx())?;
    ut_first_contact::synthesize_tone_tap_wav(
        &dir.join("interview-sample.wav"),
        &[320.0, 440.0, 520.0, 380.0],
        350,
    )?;
    println!("Generated synthetic DOCX (rich + torture), PPTX, XLSX (single + multisheet), and WAV fixtures in {}", dir.display());
    Ok(())
}

fn flag_value(args: &[String], flag: &str) -> Option<String> {
    let mut iter = args.iter();
    while let Some(a) = iter.next() {
        if a == flag {
            return iter.next().cloned();
        }
        if let Some(rest) = a.strip_prefix(&format!("{flag}=")) {
            return Some(rest.to_string());
        }
    }
    None
}

fn has_flag(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}

fn positional(args: &[String], index: usize) -> Option<String> {
    let value_flags = [
        "--to",
        "--from",
        "--out",
        "--backend",
        "--asr",
        "--glossary",
        "--formality",
        "--collision",
        "--project",
        "--db",
        "--format",
        "--version",
        "--license",
        "--seeds",
        "--budget",
        "--expected-sha256",
        "--text",
        "--feedback",
        "--compare",
        "--cesa-out",
        "--revise-from",
        "--out-dir",
        "--ext",
        "--allow-root",
        "--actions",
        "--objects",
        "--partner",
        "--notes",
        "--signal",
        "--action",
        "--object",
        "--correct-event",
        "--audio-range",
        "--subtitle-mode",
    ];
    let mut pos = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if value_flags.contains(&a.as_str()) {
            i += 2;
            continue;
        }
        if a.starts_with("--") {
            i += 1;
            continue;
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
  translator inspect <file> [--json]
  translator detect <file|text> [--json]
  translator translate <file> --to <lang> [--from auto|<lang>] [--out <path>]
                       [--revise-from <doc_rev_id>]
                       [--backend fake|fake:expand|pack:<id>|llama-cli:<gguf>|llama-server-gguf:<gguf>|ollama:<model>]
                       [--glossary <csv|tbx>] [--formality default|formal|informal]
                       [--collision fail|next-available|overwrite] [--mirror-vml-fallback] [--translate-comments] [--no-translate-notes]
                       [--subtitle-mode preserve-cues|resegment-turns] [--bilingual] [--receipt] [--project <id>] [--db <path>] [--json]
  translator batch <input_dir> --to <lang> --out-dir <dir> [--from auto|<lang>] [--recursive] [--ext docx,pptx,md] [--backend <spec>] [--json]
  translator text <string> --to <lang> [--from <lang>] [--backend <spec>] [--glossary <csv|tbx>] [--json]
  translator transcribe <audio> --out <file.srt|file.vtt|file.ut-transcript.json> [--from <lang>] [--asr fake|whisper-cli:<bin>] [--allow-ffmpeg] [--json]
  translator jobs list|resume|retry-save|purge [--db <path>] [--json]
  translator tm import|export|stats [--project <id>] [--from <lang>] [--to <lang>] [--out <file.tmx>] [--db <path>] [--json]
  translator models list|import|verify|remove [--json]
  translator glossary convert|import <csv|tbx> --from <src> --to <tgt> [--format tbx|csv] [--project <id>] [--db <path>]
  translator review revisions|list|approve|retry|polish|reject-polish|export-xliff|import-xliff|export-doc|align [--db <path>] [--json]
  translator eval run --backend <spec> [--compare <spec_b>] [--cesa-out <file.jsonl>] [--json]
  translator mcp-serve --allow-root <dir> [--backend <spec>]
  translator --version | -V
  translator first-contact init|propose|observe|interpret|compose|export <session.json> [--json]
  translator first-contact benchmark|contamination [--seeds N] [--budget N] [--json]
  translator fixtures generate <out_dir>"
    );
}
