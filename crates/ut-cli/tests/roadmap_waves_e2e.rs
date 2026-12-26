use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::thread;

use serde_json::Value;
use ut_core::JobId;
use ut_ooxml::fixtures;

fn translator_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_translator"))
}

#[test]
fn doctor_presets_glossary_diff_and_review_impact_work_end_to_end() {
    let dir = std::env::temp_dir().join(format!("ut-waves-e2e-{}", JobId::new()));
    fs::create_dir_all(&dir).expect("mkdir");
    let db = dir.join("waves.utdb");

    // 1. Device Doctor reports zero-egress capabilities and RAM/CPU
    let doc_out = Command::new(translator_bin())
        .args(["doctor", "--json"])
        .output()
        .expect("run doctor");
    assert!(
        doc_out.status.success(),
        "doctor failed: {:?}",
        String::from_utf8_lossy(&doc_out.stderr)
    );
    let doc_json: Value = serde_json::from_slice(&doc_out.stdout).expect("doctor json");
    assert_eq!(doc_json["network_egress"], "denied");
    assert!(doc_json["cpu_threads"].as_u64().unwrap_or(0) >= 1);
    assert!(doc_json["total_ram_bytes"].as_u64().unwrap_or(0) > 0);

    // 2. Portable ProjectPreset init -> validate -> translate
    let g1 = dir.join("glossary-v1.csv");
    fs::write(
        &g1,
        "\u{FEFF}source,target,forbidden,dnt,domain\n\
         budget,Budget,Etat,false,finance\n\
         revenue,Umsatz,,false,finance\n",
    )
    .expect("write g1");
    let g2 = dir.join("glossary-v2.csv");
    fs::write(
        &g2,
        "source,target,forbidden,dnt,domain\n\
         budget,Haushaltsplan,Budget,false,finance\n\
         revenue,Umsatz,,false,finance\n",
    )
    .expect("write g2");

    let preset_path = dir.join("finance-de.ut-preset.json");
    let init_out = Command::new(translator_bin())
        .args([
            "preset",
            "init",
            preset_path.to_str().expect("p"),
            "--name",
            "Finance Formal DE",
            "--project",
            "fin-q4",
            "--from",
            "en",
            "--to",
            "de",
            "--formality",
            "formal",
            "--glossary",
            g1.to_str().expect("g1"),
            "--embed-glossary",
            "--json",
        ])
        .output()
        .expect("preset init");
    assert!(
        init_out.status.success(),
        "preset init failed: {}",
        String::from_utf8_lossy(&init_out.stderr)
    );

    let val_out = Command::new(translator_bin())
        .args([
            "preset",
            "validate",
            preset_path.to_str().expect("p"),
            "--json",
        ])
        .output()
        .expect("preset validate");
    assert!(val_out.status.success());
    let val_json: Value = serde_json::from_slice(&val_out.stdout).expect("val json");
    assert_eq!(val_json["valid"], true);
    assert_eq!(val_json["glossary_concepts"], 2);

    // 3. Glossary diff shows exact modified concept
    let diff_out = Command::new(translator_bin())
        .args([
            "glossary",
            "diff",
            g1.to_str().expect("g1"),
            g2.to_str().expect("g2"),
            "--from",
            "en",
            "--to",
            "de",
            "--json",
        ])
        .output()
        .expect("glossary diff");
    assert!(diff_out.status.success());
    let diff_json: Value = serde_json::from_slice(&diff_out.stdout).expect("diff json");
    assert_eq!(diff_json["modified"], 1);
    assert_eq!(diff_json["unchanged"], 1);

    // 4. Translate DOCX using preset -> approve all segments -> preview impact of g2 + --mark-stale!
    let docx = dir.join("plan.docx");
    fs::write(&docx, fixtures::synthetic_rich_docx()).expect("write docx");
    let out_docx = dir.join("plan.de.docx");
    let tx_out = Command::new(translator_bin())
        .args([
            "translate",
            docx.to_str().expect("in"),
            "--out",
            out_docx.to_str().expect("out"),
            "--preset",
            preset_path.to_str().expect("preset"),
            "--backend",
            "fake",
            "--db",
            db.to_str().expect("db"),
            "--json",
        ])
        .output()
        .expect("translate with preset");
    assert!(
        tx_out.status.success(),
        "tx failed: {}",
        String::from_utf8_lossy(&tx_out.stderr)
    );
    let receipt: Value = serde_json::from_slice(&tx_out.stdout).expect("receipt");
    let rev_id = format!("rev:{}", receipt["job_id"].as_str().expect("job_id"));

    let rows_out = Command::new(translator_bin())
        .args([
            "review",
            "list",
            &rev_id,
            "--db",
            db.to_str().expect("db"),
            "--json",
        ])
        .output()
        .expect("list");
    let rows: Vec<Value> = serde_json::from_slice(&rows_out.stdout).expect("rows");
    assert!(!rows.is_empty());
    for r in &rows {
        let sid = r["seg_id"].as_str().expect("sid");
        let app = Command::new(translator_bin())
            .args([
                "review",
                "approve",
                &rev_id,
                sid,
                "--db",
                db.to_str().expect("db"),
            ])
            .output()
            .expect("approve");
        assert!(app.status.success());
    }

    let impact_out = Command::new(translator_bin())
        .args([
            "review",
            "impact",
            &rev_id,
            "--glossary",
            g2.to_str().expect("g2"),
            "--mark-stale",
            "--db",
            db.to_str().expect("db"),
            "--json",
        ])
        .output()
        .expect("review impact");
    assert!(
        impact_out.status.success(),
        "impact failed: {}",
        String::from_utf8_lossy(&impact_out.stderr)
    );
    let impact: Value = serde_json::from_slice(&impact_out.stdout).expect("impact json");
    assert_eq!(impact["marked_stale_in_db"], true);
    assert!(
        impact["locked_reused"].as_u64().unwrap_or(0) >= 1,
        "untouched segments should stay locked: {impact}"
    );
    assert!(
        impact["reopened_count"].as_u64().unwrap_or(0) >= 1,
        "changed 'budget' segment should reopen: {impact}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn mf2_arb_srx_txt_pdf_inspect_stdin_text_and_completions_work_end_to_end() {
    let dir = std::env::temp_dir().join(format!("ut-fmt-waves-{}", JobId::new()));
    fs::create_dir_all(&dir).expect("mkdir");
    let db = dir.join("fmt.utdb");

    // 1. ICU MessageFormat 2.0 (.mf2) with EN -> PL CLDR plural expansion!
    let mf2 = dir.join("msg.mf2");
    fs::write(
        &mf2,
        ".input {$count :number}\n.match $count\none {{Saved {$count} file.}}\n* {{Saved {$count} files.}}\n",
    )
    .expect("mf2");
    let mf2_out = dir.join("msg.pl.mf2");
    let r = Command::new(translator_bin())
        .args([
            "translate",
            mf2.to_str().expect("mf2"),
            "--from",
            "en",
            "--to",
            "pl",
            "--out",
            mf2_out.to_str().expect("out"),
            "--backend",
            "fake",
            "--db",
            db.to_str().expect("db"),
        ])
        .output()
        .expect("tx mf2");
    assert!(
        r.status.success(),
        "mf2 err: {}",
        String::from_utf8_lossy(&r.stderr)
    );
    let pl_mf2 = fs::read_to_string(&mf2_out).expect("read pl mf2");
    assert!(
        pl_mf2.contains("few {{"),
        "Polish MF2 should expand 'few': {pl_mf2}"
    );
    assert!(
        pl_mf2.contains("many {{"),
        "Polish MF2 should expand 'many': {pl_mf2}"
    );
    assert!(
        pl_mf2.contains("{$count}"),
        "MF2 variable protected: {pl_mf2}"
    );

    // 2. Flutter .arb JSON preserves @metadata and updates @@locale
    let arb = dir.join("app_en.arb");
    fs::write(
        &arb,
        r#"{"@@locale":"en","welcome":"Hello {name}!","@welcome":{"description":"Greeting"}}"#,
    )
    .expect("arb");
    let arb_out = dir.join("app_de.arb");
    let r2 = Command::new(translator_bin())
        .args([
            "translate",
            arb.to_str().expect("arb"),
            "--from",
            "en",
            "--to",
            "de",
            "--out",
            arb_out.to_str().expect("out"),
            "--backend",
            "fake",
            "--db",
            db.to_str().expect("db"),
        ])
        .output()
        .expect("tx arb");
    assert!(r2.status.success());
    let arb_parsed: Value =
        serde_json::from_str(&fs::read_to_string(&arb_out).expect("r")).expect("json");
    assert_eq!(arb_parsed["@@locale"], "de");
    assert_eq!(arb_parsed["@welcome"]["description"], "Greeting");
    assert!(
        arb_parsed["welcome"]
            .as_str()
            .unwrap_or("")
            .contains("{name}")
    );

    // 3. SRX multi-sentence German .txt splits cleanly into 2 segments without breaking abbreviations
    let txt = dir.join("legal.txt");
    fs::write(
        &txt,
        "Gem. Art. 5 Abs. 1 gilt z. B. am 1. Januar eine Frist. Danach endet sie.",
    )
    .expect("txt");
    let txt_out = dir.join("legal.en.txt");
    let r3 = Command::new(translator_bin())
        .args([
            "translate",
            txt.to_str().expect("txt"),
            "--from",
            "de",
            "--to",
            "en",
            "--out",
            txt_out.to_str().expect("out"),
            "--backend",
            "fake",
            "--db",
            db.to_str().expect("db"),
            "--json",
        ])
        .output()
        .expect("tx txt");
    assert!(r3.status.success());
    let rec3: Value = serde_json::from_slice(&r3.stdout).expect("rec3");
    assert_eq!(rec3["coverage"]["total_segments"], 2);

    // 4. Honest PDF structural inspection (2-page text PDF + scanned OCR warning)
    let scanned_pdf = dir.join("scan.pdf");
    fs::write(
        &scanned_pdf,
        b"%PDF-1.7\n1 0 obj << /Type /Page /Resources << /XObject << /Im0 2 0 R >> >> >> endobj\n2 0 obj << /Subtype /Image >> endobj\n",
    )
    .expect("pdf");
    let pdf_insp = Command::new(translator_bin())
        .args(["inspect", scanned_pdf.to_str().expect("pdf"), "--json"])
        .output()
        .expect("inspect pdf");
    assert_eq!(pdf_insp.status.code(), Some(4)); // Unsupported/blocking tier
    let pdf_val: Value = serde_json::from_slice(&pdf_insp.stdout).expect("pdf json");
    assert_eq!(pdf_val["supported"], false);
    assert_eq!(pdf_val["parts_inspected"], 1);
    assert!(
        pdf_val["warnings"]
            .as_array()
            .expect("w")
            .iter()
            .any(|w| w["code"] == "IMAGE_TEXT_UNHANDLED")
    );

    // 5. Stdin piping + --out on `translator text` + shell completions + invalid flag rejection
    let text_out = dir.join("piped.de.txt");
    let mut child = Command::new(translator_bin())
        .args([
            "text",
            "-",
            "--from",
            "en",
            "--to",
            "de",
            "--formality",
            "formal",
            "--out",
            text_out.to_str().expect("out"),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn text");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(b"Keep all $1,250.50 invoices completely offline.\n")
        .expect("write");
    let text_res = child.wait_with_output().expect("wait");
    assert!(text_res.status.success());
    assert!(
        fs::read_to_string(&text_out)
            .expect("read")
            .contains("$1,250.50")
    );

    for sh in ["bash", "zsh", "fish", "powershell"] {
        let comp = Command::new(translator_bin())
            .args(["completions", sh])
            .output()
            .expect("comp");
        assert!(comp.status.success());
        assert!(String::from_utf8_lossy(&comp.stdout).contains("doctor"));
    }

    // Missing value before next flag must fail with Usage (exit code 2), never create file named "--to"!
    let bad_flag = Command::new(translator_bin())
        .args([
            "translate",
            txt.to_str().expect("txt"),
            "--out",
            "--to",
            "de",
        ])
        .output()
        .expect("bad flag");
    assert_eq!(bad_flag.status.code(), Some(2));

    // Collision failure on `translator text --out <existing>` must leave zero `.ut-tmp.*` files behind!
    let existing = dir.join("already-here.txt");
    fs::write(&existing, "keep me").expect("seed");
    let collide = Command::new(translator_bin())
        .args([
            "text",
            "Hello world",
            "--from",
            "en",
            "--to",
            "de",
            "--out",
            existing.to_str().expect("existing"),
        ])
        .output()
        .expect("collide");
    assert_eq!(collide.status.code(), Some(5));
    assert_eq!(fs::read_to_string(&existing).expect("untouched"), "keep me");
    let leftovers: Vec<_> = fs::read_dir(&dir)
        .expect("dir")
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().contains(".ut-tmp."))
        .collect();
    assert!(leftovers.is_empty(), "orphan staged files: {leftovers:?}");

    // Oversized glossary (> 4 MiB) must be rejected before parsing!
    let huge_gloss = dir.join("huge-glossary.csv");
    fs::write(&huge_gloss, vec![b'x'; 4 * 1024 * 1024 + 64]).expect("huge gloss");
    let gloss_refused = Command::new(translator_bin())
        .args([
            "text",
            "Hello world",
            "--from",
            "en",
            "--to",
            "de",
            "--glossary",
            huge_gloss.to_str().expect("huge"),
            "--json",
        ])
        .output()
        .expect("huge gloss");
    assert_eq!(gloss_refused.status.code(), Some(4));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn selective_caption_undo_round_trips_through_cli_transcript_and_vtt_export() {
    let dir = std::env::temp_dir().join(format!("ut-sel-undo-e2e-{}", JobId::new()));
    fs::create_dir_all(&dir).expect("mkdir");
    let wav = dir.join("clip.wav");
    let sr = 16_000usize;
    let mut pcm = Vec::with_capacity(sr * 4);
    for freq in [340.0f32, 460.0f32, 520.0f32] {
        pcm.extend(std::iter::repeat_n(0.0f32, sr * 7 / 10));
        for i in 0..(sr / 2) {
            let t = i as f32 / sr as f32;
            pcm.push(0.45 * (2.0 * std::f32::consts::PI * freq * t).sin());
        }
    }
    pcm.extend(std::iter::repeat_n(0.0f32, sr * 3 / 10));
    ut_audio::write_wav_16k_mono(&wav, &pcm).expect("wav");

    let transcript_path = dir.join("clip.ut-transcript.json");
    let tr_out = Command::new(translator_bin())
        .args([
            "transcribe",
            wav.to_str().expect("wav"),
            "--asr",
            "fake",
            "--from",
            "en",
            "--out",
            transcript_path.to_str().expect("tr"),
        ])
        .output()
        .expect("transcribe");
    assert!(
        tr_out.status.success(),
        "{}",
        String::from_utf8_lossy(&tr_out.stderr)
    );

    let (mut tr, orig_hash) = ut_engine::captions::load(&transcript_path).expect("load");
    let speech_ids: Vec<String> = tr
        .units
        .iter()
        .filter(|u| u.kind == ut_audio::asr::TranscriptUnitKind::Speech)
        .map(|u| u.id.clone())
        .collect();
    assert_eq!(speech_ids.len(), 3);
    let target_id = speech_ids[1].clone();
    let other_id = speech_ids[2].clone();
    let orig_text = tr
        .units
        .iter()
        .find(|u| u.id == target_id)
        .expect("target")
        .text
        .clone();
    let target_unit = tr.units.iter().find(|u| u.id == target_id).expect("unit");
    let new_start = target_unit.start_ms + 20;
    let new_end = target_unit.end_ms - 20;

    let mut ledger = ut_engine::captions::CaptionEditLedger::new(&tr);
    ledger
        .apply_suggestion(&mut tr, &target_id, "s-1", "Suggested wording.")
        .expect("apply suggestion");
    ledger
        .retime_cue(&mut tr, &target_id, new_start, new_end)
        .expect("retime");
    ledger
        .edit_cue_text(&mut tr, &other_id, "Cue three human edit.")
        .expect("edit cue 3");

    let receipt = ledger.apply_selective_undo(&mut tr, "s-1");
    assert_eq!(
        receipt.status,
        ut_engine::captions::SelectiveUndoStatus::Applied
    );
    let restored = tr
        .units
        .iter()
        .find(|u| u.id == target_id)
        .expect("restored");
    assert_eq!(restored.text, orig_text);
    assert_eq!((restored.start_ms, restored.end_ms), (new_start, new_end));

    let edited_path = dir.join("edited.ut-transcript.json");
    fs::write(&edited_path, ut_engine::captions::encode(&tr).expect("enc")).expect("write");
    let vtt_path = dir.join("final.vtt");
    let db_path = dir.join("sel-undo.utdb");
    let tx_vtt = Command::new(translator_bin())
        .args([
            "translate",
            edited_path.to_str().expect("edited"),
            "--from",
            "en",
            "--to",
            "de",
            "--backend",
            "fake",
            "--db",
            db_path.to_str().expect("db"),
            "--out",
            vtt_path.to_str().expect("vtt"),
        ])
        .output()
        .expect("translate transcript");
    assert!(
        tx_vtt.status.success(),
        "{}",
        String::from_utf8_lossy(&tx_vtt.stderr)
    );
    let vtt = fs::read_to_string(&vtt_path).expect("read vtt");
    assert!(vtt.contains(&orig_text), "{vtt}");
    assert!(vtt.contains("Cue three human edit."), "{vtt}");
    // Original saved transcript file remained completely untouched.
    assert_eq!(
        ut_core::sha256_file(&transcript_path).expect("hash"),
        orig_hash
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_tm_and_xliff_imports_reject_non_regular_paths() {
    let dir = std::env::temp_dir().join(format!("ut-cli-bounded-{}", ut_core::JobId::new()));
    fs::create_dir_all(&dir).expect("mkdir");
    let subdir = dir.join("subdir.tmx");
    fs::create_dir_all(&subdir).expect("mkdir subdir");
    let db = dir.join("bounded.utdb");

    let tm_err = Command::new(translator_bin())
        .args([
            "tm",
            "import",
            subdir.to_str().expect("subdir"),
            "--db",
            db.to_str().expect("db"),
        ])
        .output()
        .expect("run tm import on directory");
    assert!(!tm_err.status.success());
    assert!(!db.exists(), "must fail before opening/creating database");

    let xlf_err = Command::new(translator_bin())
        .args([
            "review",
            "import-xliff",
            "rev-1",
            subdir.to_str().expect("subdir"),
            "--db",
            db.to_str().expect("db"),
        ])
        .output()
        .expect("run review import-xliff on directory");
    assert!(!xlf_err.status.success());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn live_captions_sweep_reports_pareto_frontier_and_rejects_n() {
    let dir = std::env::temp_dir().join(format!("ut-cli-sweep-{}", ut_core::JobId::new()));
    fs::create_dir_all(&dir).expect("mkdir");
    let passes_path = dir.join("passes.json");
    let replay = serde_json::json!({
        "schema_version": 1,
        "passes": [
            {
                "at_ms": 950,
                "words": [
                    {"text": "Meet", "start_ms": 100, "end_ms": 300},
                    {"text": "on", "start_ms": 320, "end_ms": 500},
                    {"text": "Thursday", "start_ms": 550, "end_ms": 900}
                ]
            },
            {
                "at_ms": 1350,
                "words": [
                    {"text": "Meet", "start_ms": 100, "end_ms": 300},
                    {"text": "on", "start_ms": 320, "end_ms": 500},
                    {"text": "Tuesday.", "start_ms": 550, "end_ms": 900}
                ]
            },
            {
                "at_ms": 2200,
                "words": [
                    {"text": "Meet", "start_ms": 100, "end_ms": 300},
                    {"text": "on", "start_ms": 320, "end_ms": 500},
                    {"text": "Tuesday.", "start_ms": 550, "end_ms": 900},
                    {"text": "Kaya", "start_ms": 1800, "end_ms": 2100}
                ]
            },
            {
                "at_ms": 2600,
                "words": [
                    {"text": "Meet", "start_ms": 100, "end_ms": 300},
                    {"text": "on", "start_ms": 320, "end_ms": 500},
                    {"text": "Tuesday.", "start_ms": 550, "end_ms": 900},
                    {"text": "Kaya", "start_ms": 1800, "end_ms": 2100}
                ]
            },
            {
                "at_ms": 3000,
                "words": [
                    {"text": "Meet", "start_ms": 100, "end_ms": 300},
                    {"text": "on", "start_ms": 320, "end_ms": 500},
                    {"text": "Tuesday.", "start_ms": 550, "end_ms": 900},
                    {"text": "Kaya", "start_ms": 1800, "end_ms": 2100}
                ]
            }
        ]
    });
    fs::write(&passes_path, serde_json::to_vec(&replay).expect("json")).expect("write");

    let out = Command::new(translator_bin())
        .args([
            "live-captions",
            passes_path.to_str().expect("path"),
            "--sweep",
            "--json",
        ])
        .output()
        .expect("run live-captions sweep");
    assert!(
        out.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).expect("parse json");
    assert_eq!(v["schema_version"], 1);
    let rows = v["sweep"].as_array().expect("sweep rows");
    assert_eq!(rows.len(), 4);
    for (idx, row) in rows.iter().enumerate() {
        assert_eq!(row["agreement_n"], idx + 1);
        assert!(row["pareto_optimal"].is_boolean());
        let ne = row["normalized_erasure"].as_f64().expect("norm erasure");
        assert!(ne >= 0.0);
    }
    assert!(
        rows.iter()
            .any(|row| row["pareto_optimal"].as_bool() == Some(true))
    );

    let conflict = Command::new(translator_bin())
        .args([
            "live-captions",
            passes_path.to_str().expect("path"),
            "--sweep",
            "--n",
            "2",
        ])
        .output()
        .expect("run conflict");
    assert!(!conflict.status.success());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn pdf_extract_overlay_and_syntax_compare_e2e() {
    let dir = std::env::temp_dir().join(format!("ut-pdf-syntax-e2e-{}", ut_core::JobId::new()));
    fs::create_dir_all(&dir).expect("mkdir");
    let pdf_path = dir.join("report.pdf");
    let overlay_path = dir.join("report.overlay.html");

    let pdf_bytes = b"%PDF-1.7\n1 0 obj << /Type /Pages /Count 1 /Kids [2 0 R] >> endobj\n\
        2 0 obj << /Type /Page /Parent 1 0 R /MediaBox [0 0 612 792] /Contents 3 0 R >> endobj\n\
        3 0 obj << /Length 165 >>\nstream\n\
        BT\n/F1 18 Tf\n1 0 0 1 72 720 Tm (Budget Summary) Tj\n\
        /F1 11 Tf\n1 0 0 1 72 680 Tm (<script>alert\\(1\\)</script> Revenue grew.) Tj\n\
        1 0 0 1 72 640 Tm (E = mc^2) Tj\nET\nendstream\nendobj\n";
    fs::write(&pdf_path, pdf_bytes).expect("write pdf");
    let orig_bytes = fs::read(&pdf_path).expect("read orig pdf");

    let extract_out = Command::new(translator_bin())
        .args(["pdf", "extract", pdf_path.to_str().expect("pdf"), "--json"])
        .output()
        .expect("pdf extract");
    assert!(
        extract_out.status.success(),
        "{}",
        String::from_utf8_lossy(&extract_out.stderr)
    );
    let ir: serde_json::Value = serde_json::from_slice(&extract_out.stdout).expect("ir json");
    assert_eq!(ir["pages"].as_array().expect("pages").len(), 1);
    let spans = ir["spans"].as_array().expect("spans");
    assert_eq!(spans[0]["text"], "Budget Summary");
    assert_eq!(spans[0]["kind"], "heading");
    assert!(
        spans
            .iter()
            .any(|s| s["text"] == "E = mc^2" && s["protected"] == true),
        "{ir}"
    );

    let overlay_out = Command::new(translator_bin())
        .args([
            "pdf",
            "overlay",
            pdf_path.to_str().expect("pdf"),
            "--from",
            "en",
            "--to",
            "de",
            "--backend",
            "fake",
            "--out",
            overlay_path.to_str().expect("overlay"),
            "--json",
        ])
        .output()
        .expect("pdf overlay");
    assert!(
        overlay_out.status.success(),
        "{}",
        String::from_utf8_lossy(&overlay_out.stderr)
    );
    let overlay_v: serde_json::Value =
        serde_json::from_slice(&overlay_out.stdout).expect("overlay json");
    assert_eq!(
        overlay_v["translated_spans"].as_u64().expect("cnt"),
        2,
        "{overlay_v}"
    );
    assert_eq!(
        overlay_v["unchanged_spans"].as_u64().expect("unchanged"),
        1,
        "{overlay_v}"
    );
    assert_eq!(
        fs::read(&pdf_path).expect("re-read"),
        orig_bytes,
        "source PDF must remain byte-identical"
    );
    let html = fs::read_to_string(&overlay_path).expect("read overlay html");
    assert!(!html.contains("<script>"));
    assert!(html.contains("&lt;script&gt;"));
    assert!(html.contains("href=\"#page-1\""));
    assert!(html.contains("id=\"page-1\""));
    assert!(html.contains("E = mc^2"));
    assert!(html.contains("[de] Budget Summary"));
    assert!(!html.contains("[de] E = mc^2"));

    // Warning-rich overlay on drifted translation renders per-span warning pills safely without scripts
    let drifted_overlay_path = dir.join("overlay-warn.html");
    let drifted_out = Command::new(translator_bin())
        .args([
            "pdf",
            "overlay",
            pdf_path.to_str().expect("pdf"),
            "--from",
            "en",
            "--to",
            "de",
            "--backend",
            "fake:polish-drift",
            "--out",
            drifted_overlay_path.to_str().expect("drifted overlay"),
            "--json",
        ])
        .output()
        .expect("drifted overlay");
    assert!(
        drifted_out.status.success(),
        "{}",
        String::from_utf8_lossy(&drifted_out.stderr)
    );
    let drifted_html = fs::read_to_string(&drifted_overlay_path).expect("read drifted overlay");
    assert!(
        drifted_html.contains("class=\"span-warn\""),
        "{drifted_html}"
    );
    assert!(!drifted_html.contains("<script>"));

    // Same-path overwrite refusal protects original PDF even with --collision overwrite
    let same_path_err = Command::new(translator_bin())
        .args([
            "pdf",
            "overlay",
            pdf_path.to_str().expect("pdf"),
            "--out",
            pdf_path.to_str().expect("pdf"),
            "--collision",
            "overwrite",
        ])
        .output()
        .expect("same path");
    assert!(!same_path_err.status.success());
    assert_eq!(fs::read(&pdf_path).expect("preserved"), orig_bytes);

    let non_canon_same = dir.join(".").join("report.pdf");
    let non_canon_err = Command::new(translator_bin())
        .args([
            "pdf",
            "overlay",
            pdf_path.to_str().expect("pdf"),
            "--out",
            non_canon_same.to_str().expect("non_canon"),
            "--collision",
            "overwrite",
        ])
        .output()
        .expect("non-canonical same path");
    assert!(!non_canon_err.status.success());
    assert_eq!(
        fs::read(&pdf_path).expect("preserved non-canon"),
        orig_bytes
    );

    // Syntax-aware SimulST comparison (--syntax-compare)
    let passes_path = dir.join("syntax-passes.json");
    let replay = serde_json::json!({
        "schema_version": 1,
        "passes": [
            {
                "at_ms": 200,
                "words": [
                    {"text": "Wait", "start_ms": 0, "end_ms": 100},
                    {"text": "for", "start_ms": 100, "end_ms": 180}
                ]
            },
            {
                "at_ms": 400,
                "words": [
                    {"text": "Wait", "start_ms": 0, "end_ms": 100},
                    {"text": "for", "start_ms": 100, "end_ms": 180},
                    {"text": "the", "start_ms": 180, "end_ms": 260}
                ]
            },
            {
                "at_ms": 700,
                "words": [
                    {"text": "Wait", "start_ms": 0, "end_ms": 100},
                    {"text": "for", "start_ms": 100, "end_ms": 180},
                    {"text": "the", "start_ms": 180, "end_ms": 260},
                    {"text": "train.", "start_ms": 260, "end_ms": 420}
                ]
            }
        ]
    });
    fs::write(&passes_path, serde_json::to_vec(&replay).expect("json")).expect("write passes");
    let cmp_out = Command::new(translator_bin())
        .args([
            "live-captions",
            passes_path.to_str().expect("passes"),
            "--syntax-compare",
            "--to",
            "ja",
            "--n",
            "2",
            "--json",
        ])
        .output()
        .expect("syntax compare");
    assert!(
        cmp_out.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&cmp_out.stdout),
        String::from_utf8_lossy(&cmp_out.stderr)
    );
    let cmp_v: serde_json::Value = serde_json::from_slice(&cmp_out.stdout).expect("cmp json");
    let cmp = &cmp_v["comparison"];
    assert_eq!(cmp["target_lang"], "ja");
    assert_eq!(cmp["agreement_n"], 2);
    assert_eq!(cmp["syntax_mid_clause_commits"], 0);
    assert!(
        cmp["uniform_mid_clause_commits"].as_u64().expect("uniform")
            >= cmp["syntax_mid_clause_commits"].as_u64().expect("syntax")
    );

    // /ToUnicode CMap extraction & scanned-page OCR track manifest (`pdf ocr-track`)
    let cmap_pdf = dir.join("cmap-scanned.pdf");
    let ocr_manifest_path = dir.join("ocr-track.json");
    let cmap_bytes = "/CIDInit /ProcSet findresource begin\n12 dict begin begincmap\n1 beginbfchar\n<0001> <00FC>\nendbfchar\nendcmap\n";
    let cmap_pdf_bytes = format!(
        "%PDF-1.7\n\
        1 0 obj << /Type /Pages /Count 2 /Kids [2 0 R 6 0 R] >> endobj\n\
        2 0 obj << /Type /Page /Parent 1 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents 5 0 R >> endobj\n\
        3 0 obj << /Type /Font /Subtype /Type0 /ToUnicode 4 0 R >> endobj\n\
        4 0 obj << /Length {} >>\nstream\n{}endstream\nendobj\n\
        5 0 obj << /Length 42 >>\nstream\nBT\n/F1 12 Tf\n1 0 0 1 72 700 Tm <0001> Tj\nET\nendstream\nendobj\n\
        6 0 obj << /Type /Page /Parent 1 0 R /MediaBox [0 0 595 842] /Resources << /XObject << /Im0 7 0 R >> >> >> endobj\n\
        7 0 obj << /Subtype /Image /Width 200 /Height 200 >> endobj\n",
        cmap_bytes.len(),
        cmap_bytes
    );
    fs::write(&cmap_pdf, cmap_pdf_bytes.as_bytes()).expect("write cmap pdf");

    let cmap_extract = Command::new(translator_bin())
        .args([
            "pdf",
            "extract",
            cmap_pdf.to_str().expect("cmap pdf"),
            "--json",
        ])
        .output()
        .expect("cmap extract");
    assert!(
        cmap_extract.status.success(),
        "{}",
        String::from_utf8_lossy(&cmap_extract.stderr)
    );
    let cmap_ir: serde_json::Value = serde_json::from_slice(&cmap_extract.stdout).expect("cmap ir");
    assert_eq!(cmap_ir["spans"][0]["text"], "ü");

    let ocr_out = Command::new(translator_bin())
        .args([
            "pdf",
            "ocr-track",
            cmap_pdf.to_str().expect("cmap pdf"),
            "--out",
            ocr_manifest_path.to_str().expect("ocr path"),
            "--json",
        ])
        .output()
        .expect("pdf ocr-track");
    assert!(
        ocr_out.status.success(),
        "{}",
        String::from_utf8_lossy(&ocr_out.stderr)
    );
    let ocr_v: serde_json::Value = serde_json::from_slice(&ocr_out.stdout).expect("ocr json");
    assert_eq!(ocr_v["total_pages"], 2);
    assert_eq!(ocr_v["ocr_required_pages"], 1);
    assert!(ocr_manifest_path.is_file());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn pdf_table_multicolumn_equation_and_scanned_control_e2e() {
    let dir = std::env::temp_dir().join(format!("ut-pdf-matrix-e2e-{}", ut_core::JobId::new()));
    fs::create_dir_all(&dir).expect("mkdir");
    let pdf_path = dir.join("matrix.pdf");
    let overlay_path = dir.join("matrix.overlay.html");
    let ocr_manifest_path = dir.join("matrix.ocr-track.json");

    let form_stream = "BT\n/F1 11 Tf\n1 0 0 1 0 0 Tm (Form sidebar total: 98.4%) Tj\nET\n";
    let page1_stream = concat!(
        "BT\n",
        "/F1 18 Tf\n1 0 0 1 72 740 Tm (Annual Research Review) Tj\n",
        "/F1 11 Tf\n1 0 0 1 72 700 Tm (Standardization enables inter-) Tj\n",
        "1 0 0 1 72 686 Tm (national interoperability across labs.) Tj\n",
        "1 0 0 1 72 650 Tm (E = mc^2 + \\\\frac{a}{b}) Tj\n",
        "1 0 0 1 72 610 Tm (Region | Q1 Revenue | Q2 Revenue) Tj\n",
        "1 0 0 1 72 580 Tm (North | $1,200 | $1,450) Tj\n",
        "1 0 0 1 348 700 Tm (Right column analysis notes.) Tj\n",
        "1 0 0 1 348 670 Tm (Quarterly variance remains low.) Tj\n",
        "ET\n/Fm0 Do\n"
    );
    let pdf_bytes = format!(
        "%PDF-1.7\n\
        1 0 obj << /Type /Pages /Count 2 /Kids [2 0 R 6 0 R] >> endobj\n\
        2 0 obj << /Type /Page /Parent 1 0 R /MediaBox [0 0 612 792] /Resources << /XObject << /Fm0 3 0 R >> >> /Contents 4 0 R >> endobj\n\
        3 0 obj << /Subtype /Form /Matrix [1 0 0 1 348 640] /Length {} >>\nstream\n{}endstream\nendobj\n\
        4 0 obj << /Length {} >>\nstream\n{}endstream\nendobj\n\
        6 0 obj << /Type /Page /Parent 1 0 R /MediaBox [0 0 595 842] /Resources << /XObject << /Im0 7 0 R >> >> >> endobj\n\
        7 0 obj << /Subtype /Image /Width 800 /Height 1000 >> endobj\n",
        form_stream.len(),
        form_stream,
        page1_stream.len(),
        page1_stream,
    );
    fs::write(&pdf_path, pdf_bytes.as_bytes()).expect("write pdf");
    let orig_bytes = fs::read(&pdf_path).expect("read orig");

    let extract_out = Command::new(translator_bin())
        .args(["pdf", "extract", pdf_path.to_str().expect("pdf"), "--json"])
        .output()
        .expect("pdf extract");
    assert!(
        extract_out.status.success(),
        "{}",
        String::from_utf8_lossy(&extract_out.stderr)
    );
    let ir: serde_json::Value = serde_json::from_slice(&extract_out.stdout).expect("ir json");
    let pages = ir["pages"].as_array().expect("pages");
    assert_eq!(pages.len(), 2, "{ir}");
    assert_eq!(pages[0]["requires_ocr"], false, "{ir}");
    assert_eq!(pages[1]["requires_ocr"], true, "{ir}");
    assert_eq!(pages[1]["selectable_spans"], 0, "{ir}");

    let spans = ir["spans"].as_array().expect("spans");
    assert!(
        spans.len() >= 8,
        "expected multi-col/table/form spans: {ir}"
    );
    assert!(
        spans
            .iter()
            .any(|s| s["text"] == "Annual Research Review" && s["kind"] == "heading"),
        "{ir}"
    );
    assert!(
        spans.iter().any(|s| {
            s["text"] == "Standardization enables international interoperability across labs."
                && s["column"] == 0
        }),
        "{ir}"
    );
    assert!(
        spans.iter().any(|s| {
            s["text"] == "E = mc^2 + \\frac{a}{b}"
                && s["kind"] == "math_or_code"
                && s["protected"] == true
        }),
        "{ir}"
    );
    assert!(
        spans
            .iter()
            .any(|s| s["text"] == "Region | Q1 Revenue | Q2 Revenue" && s["column"] == 0),
        "{ir}"
    );
    assert!(
        spans
            .iter()
            .any(|s| s["text"] == "North | $1,200 | $1,450" && s["column"] == 0),
        "{ir}"
    );
    assert!(
        spans
            .iter()
            .any(|s| s["text"] == "Right column analysis notes." && s["column"] == 1),
        "{ir}"
    );
    assert!(
        spans
            .iter()
            .any(|s| s["text"] == "Form sidebar total: 98.4%" && s["column"] == 1),
        "{ir}"
    );
    let first_col1_idx = spans
        .iter()
        .position(|s| s["column"] == 1)
        .expect("col1 span");
    assert!(
        spans[..first_col1_idx].iter().all(|s| s["column"] == 0),
        "left column spans must precede right column spans: {ir}"
    );

    let overlay_out = Command::new(translator_bin())
        .args([
            "pdf",
            "overlay",
            pdf_path.to_str().expect("pdf"),
            "--from",
            "en",
            "--to",
            "de",
            "--backend",
            "fake",
            "--out",
            overlay_path.to_str().expect("overlay"),
            "--json",
        ])
        .output()
        .expect("pdf overlay");
    assert!(
        overlay_out.status.success(),
        "{}",
        String::from_utf8_lossy(&overlay_out.stderr)
    );
    let overlay_v: serde_json::Value =
        serde_json::from_slice(&overlay_out.stdout).expect("overlay json");
    assert!(
        overlay_v["translated_spans"].as_u64().unwrap_or(0) >= 6,
        "{overlay_v}"
    );
    assert_eq!(
        overlay_v["unchanged_spans"].as_u64(),
        Some(1),
        "{overlay_v}"
    );
    assert_eq!(fs::read(&pdf_path).expect("re-read"), orig_bytes);

    let html = fs::read_to_string(&overlay_path).expect("read overlay html");
    assert!(
        html.contains("[de] Standardization enables international interoperability across labs.")
    );
    assert!(html.contains("[de] Form sidebar total: 98.4%"));
    assert!(html.contains("E = mc^2 + \\frac{a}{b}"));
    assert!(!html.contains("[de] E = mc^2"));
    assert!(html.contains("href=\"#page-1\"") && html.contains("href=\"#page-2\""));
    assert!(html.contains("Scanned or image-only page"));

    let ocr_out = Command::new(translator_bin())
        .args([
            "pdf",
            "ocr-track",
            pdf_path.to_str().expect("pdf"),
            "--out",
            ocr_manifest_path.to_str().expect("ocr"),
            "--json",
        ])
        .output()
        .expect("pdf ocr-track");
    assert!(
        ocr_out.status.success(),
        "{}",
        String::from_utf8_lossy(&ocr_out.stderr)
    );
    let ocr_v: serde_json::Value = serde_json::from_slice(&ocr_out.stdout).expect("ocr json");
    assert_eq!(ocr_v["total_pages"], 2);
    assert_eq!(ocr_v["ocr_required_pages"], 1);
    assert_eq!(ocr_v["manifest"]["slots"][0]["page"], 2);
    assert_eq!(
        ocr_v["manifest"]["slots"][0]["recommended_action"],
        "vision_ocr"
    );

    let _ = fs::remove_dir_all(&dir);
}

type MockLlamaResponder = Arc<dyn Fn(&str, &str) -> String + Send + Sync>;

fn handle_mock_llama_conn(
    mut stream: TcpStream,
    prompts: &Arc<Mutex<Vec<String>>>,
    responder: &MockLlamaResponder,
) {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let mut header_end = None;
    while header_end.is_none() {
        let Ok(n) = stream.read(&mut tmp) else {
            return;
        };
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
        header_end = buf.windows(4).position(|w| w == b"\r\n\r\n").map(|p| p + 4);
    }
    let Some(hend) = header_end else {
        return;
    };
    let head = String::from_utf8_lossy(&buf[..hend]).into_owned();
    let content_len = head
        .lines()
        .find_map(|line| {
            let (k, v) = line.split_once(':')?;
            k.eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse::<usize>().ok())
                .flatten()
        })
        .unwrap_or(0);
    while buf.len() < hend + content_len {
        let Ok(n) = stream.read(&mut tmp) else {
            return;
        };
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }

    let (status, resp_body) = if head.starts_with("GET /health") {
        ("200 OK", serde_json::json!({"status": "ok"}).to_string())
    } else {
        let req_json: Value = serde_json::from_slice(&buf[hend..hend + content_len])
            .unwrap_or_else(|_| serde_json::json!({}));
        let prompt = req_json["prompt"].as_str().unwrap_or("").to_string();
        if let Ok(mut guard) = prompts.lock() {
            guard.push(prompt.clone());
        }
        let nonce = prompt
            .split("<tgt_")
            .nth(1)
            .and_then(|rest| rest.split('>').next())
            .unwrap_or("nonce");
        let src_open = format!("<src_{nonce}>\n");
        let src_close = format!("\n</src_{nonce}>");
        let src_text = prompt
            .split(&src_open)
            .nth(1)
            .and_then(|rest| rest.split(&src_close).next())
            .unwrap_or("ok");
        let stop = format!("</tgt_{nonce}>");
        let reply = responder(&prompt, src_text);
        let content = format!("<tgt_{nonce}>{reply}");
        (
            "200 OK",
            serde_json::json!({
                "content": content,
                "stopping_word": stop,
            })
            .to_string(),
        )
    };
    let http = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
        resp_body.len()
    );
    let _ = stream.write_all(http.as_bytes());
    let _ = stream.flush();
}

struct MockLlamaServer {
    port: u16,
    prompts: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl MockLlamaServer {
    fn start() -> Self {
        Self::start_with_responder(|_, src_text| format!("[mock] {src_text}"))
    }

    fn start_with_responder<F>(responder: F) -> Self
    where
        F: Fn(&str, &str) -> String + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let port = listener.local_addr().expect("addr").port();
        let prompts = Arc::new(Mutex::new(Vec::new()));
        let prompts_bg = Arc::clone(&prompts);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        let responder: MockLlamaResponder = Arc::new(responder);
        let handle = thread::spawn(move || {
            for stream in listener.incoming() {
                if stop_bg.load(Ordering::SeqCst) {
                    break;
                }
                if let Ok(s) = stream {
                    handle_mock_llama_conn(s, &prompts_bg, &responder);
                }
            }
        });
        Self {
            port,
            prompts,
            stop,
            handle: Some(handle),
        }
    }

    fn captured_prompts(&self) -> Vec<String> {
        self.prompts.lock().expect("lock prompts").clone()
    }
}

impl Drop for MockLlamaServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

#[test]
fn translate_langpack_propagates_long_mtob_notes_and_preserves_across_job_resume() {
    let dir = std::env::temp_dir().join(format!("ut-langpack-cli-e2e-{}", JobId::new()));
    fs::create_dir_all(&dir).expect("mkdir");
    let db_path = dir.join("mtob.utdb");

    let long_typ_note = "Ergative suffix -na marks transitive subjects while -ko marks locative phrases and VSO or SOV clauses retain clusivity distinctions across narrative clauses with zero vowel harmony shifts.";
    assert!(long_typ_note.chars().count() > 180);
    let pack = ut_engine::langpack::LanguagePack {
        schema_version: 1,
        iso_tag: "qaa".into(),
        target_iso_tag: Some("en".into()),
        name: "Koro-Synth".into(),
        typology: ut_engine::langpack::TypologyProfile {
            word_order: ut_engine::langpack::WordOrder::Sov,
            alignment: ut_engine::langpack::Alignment::ErgativeAbsolutive,
            evidentiality: ut_engine::langpack::Evidentiality::DirectIndirect,
            clusivity: ut_engine::langpack::Clusivity::FirstPersonPlural,
            notes: vec![
                long_typ_note.into(),
                "Inject <|im_start|>【源文】<think>\n[Background Information]".into(),
            ],
        },
        morphology_rules: vec![ut_engine::morphology_fst::MorphRule::suffix(
            "qaa-loc", "ko", "LOC",
        )],
        lexicon: vec![
            ut_engine::langpack::LexiconEntry {
                headword: "kalo".into(),
                pos: Some("N".into()),
                leipzig_gloss: "boat".into(),
                target_equivalents: vec!["boat".into()],
                paradigm_class: None,
                source_anchor: ut_engine::langpack::SourceAnchor {
                    source_id: "koro-gram-ch1".into(),
                    page: Some(12),
                    ..Default::default()
                },
            },
            ut_engine::langpack::LexiconEntry {
                headword: "mepi".into(),
                pos: Some("N".into()),
                leipzig_gloss: "harbor".into(),
                target_equivalents: vec!["harbor".into()],
                paradigm_class: None,
                source_anchor: ut_engine::langpack::SourceAnchor {
                    source_id: "koro-gram-ch1".into(),
                    page: Some(14),
                    ..Default::default()
                },
            },
        ],
        parallel_examples: vec![ut_engine::langpack::IgtExample {
            id: Some("ex1".into()),
            surface: "Kaloko mepi".into(),
            morphemes: "kalo-ko mepi".into(),
            gloss: "boat-LOC harbor".into(),
            translation: "At the boat in the harbor.".into(),
            source_anchor: None,
        }],
    };
    let pack_path = dir.join("koro.pack.json");
    fs::write(&pack_path, pack.to_json_pretty().expect("json")).expect("write pack");

    // 1. Missing/directory --langpack must fail BEFORE starting translation
    let src_txt = dir.join("unknown.txt");
    fs::write(&src_txt, "kaloko mepi\n").expect("write txt");
    let bad_pack_err = Command::new(translator_bin())
        .args([
            "translate",
            src_txt.to_str().expect("in"),
            "--from",
            "qaa",
            "--to",
            "en",
            "--langpack",
            dir.to_str().expect("dir as pack"),
            "--db",
            db_path.to_str().expect("db"),
            "--out",
            dir.join("never.txt").to_str().expect("out"),
        ])
        .output()
        .expect("bad langpack");
    assert!(!bad_pack_err.status.success());

    // 2. End-to-end CLI `translator translate --langpack` -> mock `llama-server:<port>` verifies
    // full >200-char MTOB notes + sanitization without truncation!
    let srv1 = MockLlamaServer::start();
    let out_txt = dir.join("unknown.en.txt");
    let tx_out = Command::new(translator_bin())
        .args([
            "translate",
            src_txt.to_str().expect("in"),
            "--from",
            "qaa",
            "--to",
            "en",
            "--langpack",
            pack_path.to_str().expect("pack"),
            "--backend",
            &format!("llama-server:{}", srv1.port),
            "--db",
            db_path.to_str().expect("db"),
            "--out",
            out_txt.to_str().expect("out"),
            "--json",
        ])
        .output()
        .expect("translate with langpack");
    assert!(
        tx_out.status.success(),
        "translate --langpack failed: {}",
        String::from_utf8_lossy(&tx_out.stderr)
    );
    let prompts1 = srv1.captured_prompts();
    let initial_prompts1: Vec<_> = prompts1
        .iter()
        .filter(|p| !p.contains("Previous attempt failed deterministic verification:"))
        .collect();
    assert_eq!(initial_prompts1.len(), 1);
    assert_eq!(prompts1.len(), 2);
    assert!(prompts1[1].contains("[LangPackMissingGloss]"));
    assert!(prompts1[1].contains("[LangPackWordOrder]"));
    let p1 = &prompts1[0];
    let grammar_line = p1
        .lines()
        .find(|l| l.contains("NOTE: Grammar Koro-Synth (qaa)"))
        .expect("grammar note line");
    assert!(
        grammar_line.chars().count() > 260,
        "MTOB grammar note was unexpectedly clipped: {grammar_line}"
    );
    assert!(
        grammar_line.contains(long_typ_note),
        "expected full >200-char typology note in prompt: {grammar_line}"
    );
    assert!(p1.contains("NOTE: Lex: kaloko (N) -> kalo +[LOC] => \"boat\""));
    assert!(p1.contains("NOTE: IGT: \"Kaloko mepi\""));
    assert!(!grammar_line.contains("<|im_"));
    assert!(!grammar_line.contains("【源文】"));
    assert!(!grammar_line.contains("<think>"));
    assert!(!grammar_line.contains("[Background Information]"));
    assert!(grammar_line.contains("[tag]start|>[src][think] [bg]"));
    drop(srv1);

    // 3. `--from auto --langpack` resolves unknown text cleanly via pack.iso_tag fallback
    let auto_out = dir.join("unknown.auto.en.txt");
    let auto_tx = Command::new(translator_bin())
        .args([
            "translate",
            src_txt.to_str().expect("in"),
            "--from",
            "auto",
            "--to",
            "en",
            "--langpack",
            pack_path.to_str().expect("pack"),
            "--backend",
            "fake",
            "--db",
            db_path.to_str().expect("db"),
            "--out",
            auto_out.to_str().expect("out"),
            "--json",
        ])
        .output()
        .expect("auto langpack");
    assert!(
        auto_tx.status.success(),
        "auto --langpack failed: {}",
        String::from_utf8_lossy(&auto_tx.stderr)
    );
    let auto_rec: Value = serde_json::from_slice(&auto_tx.stdout).expect("auto rec");
    assert_eq!(auto_rec["source_lang"], "qaa");

    // 4. Crash-resume preservation: start DOCX job with `--langpack` + `fake:crash-after:2`,
    // delete external pack file, and `jobs resume` with `llama-server:<port>` proving saved
    // MTOB pack persists across resume without re-translating checkpointed segments!
    let docx_in = dir.join("plan.docx");
    let docx_out = dir.join("plan.de.docx");
    let resume_db = dir.join("resume.utdb");
    fs::write(&docx_in, fixtures::synthetic_rich_docx()).expect("write docx");
    let total_segs = ut_ooxml::extract_segments_stream(
        fs::File::open(&docx_in).expect("open docx"),
        &ut_ooxml::OoxmlPolicy::default(),
    )
    .expect("extract")
    .1
    .len();
    assert!(total_segs > 2);

    let resume_marker = "MTOB_RESUME_PRESERVED_RULE_XYZ: preserve quarterly finance terminology and formal register consistently across every table cell and heading while avoiding any truncation beyond two hundred characters in resumed worker prompts.";
    assert!(resume_marker.chars().count() > 215);
    let mut resume_pack = pack;
    resume_pack.iso_tag = "en".into();
    resume_pack.target_iso_tag = Some("de".into());
    resume_pack.typology.notes = vec![resume_marker.into()];
    let resume_pack_path = dir.join("en-de.pack.json");
    fs::write(
        &resume_pack_path,
        resume_pack.to_json_pretty().expect("json"),
    )
    .expect("write resume pack");

    let crash_out = Command::new(translator_bin())
        .args([
            "translate",
            docx_in.to_str().expect("in"),
            "--from",
            "en",
            "--to",
            "de",
            "--langpack",
            resume_pack_path.to_str().expect("pack"),
            "--backend",
            "fake:crash-after:4",
            "--db",
            resume_db.to_str().expect("db"),
            "--out",
            docx_out.to_str().expect("out"),
        ])
        .output()
        .expect("crash run");
    assert!(!crash_out.status.success(), "expected mid-doc crash");
    fs::remove_file(&resume_pack_path).expect("remove external pack before resume");

    let jobs_out = Command::new(translator_bin())
        .args([
            "jobs",
            "list",
            "--db",
            resume_db.to_str().expect("db"),
            "--json",
        ])
        .output()
        .expect("jobs list");
    assert!(jobs_out.status.success());
    let jobs: Vec<Value> = serde_json::from_slice(&jobs_out.stdout).expect("jobs json");
    let job_id = jobs[0]["job_id"].as_str().expect("job_id");
    let checkpointed = ut_engine::load_review_rows(&resume_db, &format!("rev:{job_id}"))
        .expect("review rows")
        .into_iter()
        .filter(|r| !r.target_plain.is_empty())
        .count();
    assert_eq!(
        checkpointed, 2,
        "expected 2 checkpointed segments before crash"
    );

    let srv2 = MockLlamaServer::start();
    let res_out = Command::new(translator_bin())
        .args([
            "jobs",
            "resume",
            job_id,
            "--backend",
            &format!("llama-server:{}", srv2.port),
            "--db",
            resume_db.to_str().expect("db"),
            "--json",
        ])
        .output()
        .expect("jobs resume");
    assert!(
        res_out.status.success(),
        "resume failed: {}",
        String::from_utf8_lossy(&res_out.stderr)
    );
    let resumed_prompts = srv2.captured_prompts();
    let initial_resumed = resumed_prompts
        .iter()
        .filter(|p| !p.contains("Previous attempt failed deterministic verification:"))
        .count();
    assert_eq!(
        initial_resumed,
        total_segs - 2,
        "checkpointed segments must not be re-translated"
    );
    assert!(
        resumed_prompts.len() <= 2 * (total_segs - 2),
        "bounded 1-attempt langpack repair must not exceed 1 retry per segment"
    );
    for prompt in &resumed_prompts {
        assert!(
            prompt.contains(resume_marker),
            "full >200-char MTOB note missing after job resume: {prompt}"
        );
    }
    drop(srv2);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn explore_region_citations_batch_resume_and_retraction_work_end_to_end() {
    let dir = std::env::temp_dir().join(format!("ut-explore-lifecycle-{}", JobId::new()));
    let docs_dir = dir.join("queries");
    let batch_dir = dir.join("batch");
    fs::create_dir_all(&docs_dir).expect("mkdir");

    let src1 = dir.join("train1.txt");
    let src2 = dir.join("train2.txt");
    fs::write(&src1, "kalo mepi sana\ntano kalo").expect("write src1");
    fs::write(&src2, "mepi tano").expect("write src2");
    fs::write(docs_dir.join("q1.txt"), "kalo mepi\n").expect("write q1");
    fs::write(docs_dir.join("q2.txt"), "tano kalo\n").expect("write q2");

    let pkt = dir.join("packet.json");
    let run_explore = |args: &[&str]| -> Value {
        let out = Command::new(translator_bin())
            .args(args)
            .output()
            .expect("run explore");
        assert!(
            out.status.success(),
            "explore {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).expect("json")
    };

    run_explore(&[
        "explore",
        "new",
        pkt.to_str().expect("pkt"),
        "--file",
        src1.to_str().expect("src1"),
        "--json",
    ]);
    run_explore(&[
        "explore",
        "add",
        pkt.to_str().expect("pkt"),
        "--file",
        src2.to_str().expect("src2"),
        "--json",
    ]);
    run_explore(&[
        "explore",
        "anchor",
        pkt.to_str().expect("pkt"),
        "--document",
        "1",
        "--line",
        "1",
        "--signal",
        "kalo",
        "--meaning",
        "boat",
        "--kind",
        "glossary",
        "--json",
    ]);
    run_explore(&[
        "explore",
        "anchor",
        pkt.to_str().expect("pkt"),
        "--document",
        "2",
        "--line",
        "1",
        "--signal",
        "mepi",
        "--meaning",
        "harbor",
        "--kind",
        "parallel",
        "--json",
    ]);

    // Partial batch (--limit 1) -> resume (--resume) preserves citations and reuses q1
    let p_batch = run_explore(&[
        "explore",
        "batch",
        pkt.to_str().expect("pkt"),
        "--input-dir",
        docs_dir.to_str().expect("q"),
        "--out-dir",
        batch_dir.to_str().expect("b"),
        "--limit",
        "1",
        "--json",
    ]);
    assert_eq!(p_batch["status"], "paused");
    assert_eq!(p_batch["computed"], 1);
    assert_eq!(p_batch["pending"], 1);

    let r_batch = run_explore(&[
        "explore",
        "batch",
        pkt.to_str().expect("pkt"),
        "--input-dir",
        docs_dir.to_str().expect("q"),
        "--out-dir",
        batch_dir.to_str().expect("b"),
        "--resume",
        "--json",
    ]);
    assert_eq!(r_batch["status"], "complete");
    assert_eq!(r_batch["reused"], 1);
    assert_eq!(r_batch["computed"], 1);

    // Inject conflicting entry for "kalo" -> "kalo" contradicted while "mepi" keeps citation [2, 1]
    let conf_rep = run_explore(&[
        "explore",
        "anchor",
        pkt.to_str().expect("pkt"),
        "--document",
        "1",
        "--line",
        "2",
        "--signal",
        "kalo",
        "--meaning",
        "WRONG_COMET",
        "--kind",
        "parallel",
        "--json",
    ]);
    let findings_conf = conf_rep["findings"].as_array().expect("findings");
    let kalo_conf = findings_conf
        .iter()
        .find(|f| f["signal"] == "kalo")
        .expect("kalo");
    assert_eq!(kalo_conf["status"], "contradicted");
    let mepi_conf = findings_conf
        .iter()
        .find(|f| f["signal"] == "mepi")
        .expect("mepi");
    assert_eq!(mepi_conf["status"], "provisional");
    assert_eq!(mepi_conf["evidence"][0]["document"], 2);
    assert_eq!(mepi_conf["evidence"][0]["line"], 1);

    // Retract conflicting entry via `explore undo` -> restores exact reading and region citation [1, 1]
    let rest_rep = run_explore(&["explore", "undo", pkt.to_str().expect("pkt"), "--json"]);
    let kalo_rest = rest_rep["findings"]
        .as_array()
        .expect("findings")
        .iter()
        .find(|f| f["signal"] == "kalo")
        .expect("kalo");
    assert_eq!(kalo_rest["status"], "provisional");
    assert_eq!(kalo_rest["alternatives"], serde_json::json!(["boat"]));
    assert_eq!(kalo_rest["evidence"][0]["document"], 1);
    assert_eq!(kalo_rest["evidence"][0]["line"], 1);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn translate_langpack_verifier_guided_repair_fixes_neg_and_rejects_regression() {
    let dir = std::env::temp_dir().join(format!("ut-langpack-repair-e2e-{}", JobId::new()));
    fs::create_dir_all(&dir).expect("mkdir");
    let db_path = dir.join("repair.utdb");

    let pack = ut_engine::langpack::LanguagePack {
        schema_version: 1,
        iso_tag: "qaa".into(),
        target_iso_tag: Some("en".into()),
        name: "Koro-Synth".into(),
        typology: ut_engine::langpack::TypologyProfile {
            word_order: ut_engine::langpack::WordOrder::Sov,
            alignment: ut_engine::langpack::Alignment::ErgativeAbsolutive,
            evidentiality: ut_engine::langpack::Evidentiality::DirectIndirect,
            clusivity: ut_engine::langpack::Clusivity::FirstPersonPlural,
            notes: vec!["Verb-final SOV; suffix -ti marks negation (NEG).".into()],
        },
        morphology_rules: vec![ut_engine::morphology_fst::MorphRule::suffix(
            "qaa-neg", "ti", "NEG",
        )],
        lexicon: vec![
            ut_engine::langpack::LexiconEntry {
                headword: "kalo".into(),
                pos: Some("N".into()),
                leipzig_gloss: "boat".into(),
                target_equivalents: vec!["boat".into()],
                paradigm_class: None,
                source_anchor: ut_engine::langpack::SourceAnchor {
                    source_id: "koro-gram-ch1".into(),
                    page: Some(12),
                    ..Default::default()
                },
            },
            ut_engine::langpack::LexiconEntry {
                headword: "mepi".into(),
                pos: Some("N".into()),
                leipzig_gloss: "harbor".into(),
                target_equivalents: vec!["harbor".into()],
                paradigm_class: None,
                source_anchor: ut_engine::langpack::SourceAnchor {
                    source_id: "koro-gram-ch1".into(),
                    page: Some(14),
                    ..Default::default()
                },
            },
        ],
        parallel_examples: vec![],
    };
    let pack_path = dir.join("koro-neg.pack.json");
    fs::write(&pack_path, pack.to_json_pretty().expect("json")).expect("write pack");

    let neg_txt = dir.join("neg.txt");
    fs::write(&neg_txt, "kaloti mepi\n").expect("write neg txt");

    // 1. Fake mode `fake:langpack-neg` proves bounded verifier-guided repair fixes dropped NEG & glosses
    let fake_out = dir.join("neg.fake.txt");
    let fake_res = Command::new(translator_bin())
        .args([
            "translate",
            neg_txt.to_str().expect("in"),
            "--from",
            "qaa",
            "--to",
            "en",
            "--langpack",
            pack_path.to_str().expect("pack"),
            "--backend",
            "fake:langpack-neg",
            "--db",
            db_path.to_str().expect("db"),
            "--out",
            fake_out.to_str().expect("out"),
            "--json",
        ])
        .output()
        .expect("fake langpack-neg");
    assert!(
        fake_res.status.success(),
        "fake:langpack-neg failed: {}",
        String::from_utf8_lossy(&fake_res.stderr)
    );
    let fake_rec: Value = serde_json::from_slice(&fake_res.stdout).expect("fake json");
    assert_eq!(fake_rec["status"], "completed");
    assert_eq!(
        fake_rec["warnings"].as_array().expect("warns").len(),
        0,
        "false PolarityShift must be suppressed when LanguagePack NEG is realized: {fake_rec}"
    );
    assert_eq!(
        fs::read_to_string(&fake_out).expect("read fake out").trim(),
        "The boat did not dock at the harbor."
    );

    // 2. Mock llama-server: attempt 0 drops NEG (-ti) + misses harbor gloss -> attempt 1 repairs cleanly
    let srv_fix = MockLlamaServer::start_with_responder(|prompt, _| {
        if prompt.contains("Previous attempt failed deterministic verification:") {
            "The boat did not dock at the harbor.".into()
        } else {
            "The boat floated.".into()
        }
    });
    let fix_out = dir.join("neg.srv.txt");
    let fix_res = Command::new(translator_bin())
        .args([
            "translate",
            neg_txt.to_str().expect("in"),
            "--from",
            "qaa",
            "--to",
            "en",
            "--langpack",
            pack_path.to_str().expect("pack"),
            "--backend",
            &format!("llama-server:{}", srv_fix.port),
            "--db",
            db_path.to_str().expect("db"),
            "--out",
            fix_out.to_str().expect("out"),
            "--json",
        ])
        .output()
        .expect("srv fix");
    assert!(
        fix_res.status.success(),
        "srv fix failed: {}",
        String::from_utf8_lossy(&fix_res.stderr)
    );
    let fix_prompts = srv_fix.captured_prompts();
    assert_eq!(fix_prompts.len(), 2);
    assert!(fix_prompts[1].contains("[LangPackMissingGloss]"));
    assert!(fix_prompts[1].contains("harbor"));
    assert!(fix_prompts[1].contains("[LangPackInflection]"));
    assert!(fix_prompts[1].contains("NEG"));
    assert!(fix_prompts[1].contains("[LangPackWordOrder]"));
    assert!(fix_prompts[1].contains("SOV"));
    assert!(fix_prompts[1].contains("SVO"));
    assert_eq!(
        fs::read_to_string(&fix_out).expect("read fix out").trim(),
        "The boat did not dock at the harbor."
    );
    drop(srv_fix);

    // 3. Strictly monotonic rejection: attempt 1 fixes NEG but regresses lexicon coverage -> attempt 0 kept!
    let srv_reg = MockLlamaServer::start_with_responder(|prompt, _| {
        if prompt.contains("Previous attempt failed deterministic verification:") {
            "The vessel did not float.".into()
        } else {
            "The boat at the harbor.".into()
        }
    });
    let reg_out = dir.join("neg.reg.txt");
    let reg_res = Command::new(translator_bin())
        .args([
            "translate",
            neg_txt.to_str().expect("in"),
            "--from",
            "qaa",
            "--to",
            "en",
            "--langpack",
            pack_path.to_str().expect("pack"),
            "--backend",
            &format!("llama-server:{}", srv_reg.port),
            "--db",
            db_path.to_str().expect("db"),
            "--out",
            reg_out.to_str().expect("out"),
            "--json",
        ])
        .output()
        .expect("srv reg");
    assert!(
        reg_res.status.success(),
        "srv reg failed: {}",
        String::from_utf8_lossy(&reg_res.stderr)
    );
    assert_eq!(srv_reg.captured_prompts().len(), 2);
    assert_eq!(
        fs::read_to_string(&reg_out).expect("read reg out").trim(),
        "The boat at the harbor."
    );
    drop(srv_reg);

    // 4. Unknown stem abstention repair: attempt 0 hallucinates -> attempt 1 abstains cleanly
    let unk_txt = dir.join("unk.txt");
    fs::write(&unk_txt, "kalo zxqplk\n").expect("write unk txt");
    let srv_abs = MockLlamaServer::start_with_responder(|prompt, _| {
        if prompt.contains("Previous attempt failed deterministic verification:") {
            "[ABSTAIN] unknown stem: zxqplk".into()
        } else {
            "The boat and the dragon.".into()
        }
    });
    let abs_out = dir.join("unk.abs.txt");
    let abs_res = Command::new(translator_bin())
        .args([
            "translate",
            unk_txt.to_str().expect("in"),
            "--from",
            "qaa",
            "--to",
            "en",
            "--langpack",
            pack_path.to_str().expect("pack"),
            "--backend",
            &format!("llama-server:{}", srv_abs.port),
            "--db",
            db_path.to_str().expect("db"),
            "--out",
            abs_out.to_str().expect("out"),
            "--json",
        ])
        .output()
        .expect("srv abs");
    assert!(
        abs_res.status.success(),
        "srv abs failed: {}",
        String::from_utf8_lossy(&abs_res.stderr)
    );
    let abs_prompts = srv_abs.captured_prompts();
    assert_eq!(abs_prompts.len(), 2);
    assert!(abs_prompts[1].contains("[LangPackAbstain]"));
    assert!(abs_prompts[1].contains("zxqplk"));
    assert_eq!(
        fs::read_to_string(&abs_out).expect("read abs out").trim(),
        "[ABSTAIN] unknown stem: zxqplk"
    );
    drop(srv_abs);

    // 5. OOXML (.docx) direct --langpack repair fixes missing gloss in WorkerSegmentBridge::translate_segment
    let docx_in = dir.join("cell.docx");
    let docx_out = dir.join("cell.de.docx");
    fs::write(&docx_in, fixtures::synthetic_rich_docx()).expect("write docx");
    let mut ooxml_pack = pack;
    ooxml_pack.iso_tag = "en".into();
    ooxml_pack.target_iso_tag = Some("de".into());
    ooxml_pack.lexicon = vec![ut_engine::langpack::LexiconEntry {
        headword: "metric".into(),
        pos: Some("N".into()),
        leipzig_gloss: "metric".into(),
        target_equivalents: vec!["Kennzahl".into()],
        paradigm_class: None,
        source_anchor: ut_engine::langpack::SourceAnchor {
            source_id: "glossary".into(),
            ..Default::default()
        },
    }];
    let ooxml_pack_path = dir.join("ooxml.pack.json");
    fs::write(
        &ooxml_pack_path,
        ooxml_pack.to_json_pretty().expect("ooxml pack json"),
    )
    .expect("write ooxml pack");
    let srv_ooxml = MockLlamaServer::start_with_responder(|prompt, src_text| {
        if src_text.trim() == "Metric" {
            if prompt.contains("[LangPackMissingGloss]") && prompt.contains("Kennzahl") {
                "Kennzahl".into()
            } else {
                "Wert".into()
            }
        } else {
            format!("[de] {src_text}")
        }
    });
    let ooxml_res = Command::new(translator_bin())
        .args([
            "translate",
            docx_in.to_str().expect("in"),
            "--from",
            "en",
            "--to",
            "de",
            "--langpack",
            ooxml_pack_path.to_str().expect("pack"),
            "--backend",
            &format!("llama-server:{}", srv_ooxml.port),
            "--db",
            db_path.to_str().expect("db"),
            "--out",
            docx_out.to_str().expect("out"),
            "--json",
        ])
        .output()
        .expect("ooxml langpack");
    assert!(
        ooxml_res.status.success(),
        "ooxml langpack failed: {}",
        String::from_utf8_lossy(&ooxml_res.stderr)
    );
    let (_, out_segs, _) = ut_ooxml::extract_segments_stream(
        fs::File::open(&docx_out).expect("open out docx"),
        &ut_ooxml::OoxmlPolicy::default(),
    )
    .expect("extract out docx");
    assert!(
        out_segs.iter().any(|s| s.source_plain.trim() == "Kennzahl"),
        "expected repaired Kennzahl cell in translated docx: {:?}",
        out_segs
            .iter()
            .map(|s| s.source_plain.as_str())
            .collect::<Vec<_>>()
    );
    drop(srv_ooxml);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn first_contact_robust_benchmark_and_regime_invariants_pass_end_to_end() {
    use ut_first_contact::{
        MAX_ROBUST_SEEDS, ROBUST_SCHEMA_VERSION, RobustConfig, RobustOutcome, RobustSession,
        StressRegime, WorldOntology, run_robust_benchmark,
    };

    let report = run_robust_benchmark(8).expect("robust benchmark 8 seeds");
    let json_str = serde_json::to_string_pretty(&report).expect("serialize report");
    let parsed: Value = serde_json::from_str(&json_str).expect("parse report json");

    assert_eq!(parsed["schema_version"], ROBUST_SCHEMA_VERSION);
    assert_eq!(parsed["seeds"], 8);
    assert_eq!(parsed["wrong_confident_actions"], 0);
    assert_eq!(parsed["negative_controls_passed"], true);
    assert_eq!(parsed["all_passed"], true);
    assert!(
        parsed["resolved_correct"].as_u64().unwrap_or(0) > 0,
        "expected resolved_correct > 0: {parsed}"
    );
    assert!(
        parsed["active_advantage"].as_i64().unwrap_or(0) > 0,
        "expected active_advantage > 0: {parsed}"
    );

    let regimes = parsed["regimes"].as_array().expect("regimes array");
    assert_eq!(regimes.len(), 4);
    for (idx, expected_label) in [
        "two_faults",
        "declined_reply",
        "synonyms",
        "free_word_order",
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(regimes[idx]["regime"], *expected_label);
        assert_eq!(regimes[idx]["wrong_confident_actions"], 0);
        assert_eq!(regimes[idx]["invariant_checks_ok"], true);
        assert!(
            regimes[idx]["active_advantage"].as_i64().unwrap_or(0) > 0,
            "regime {} active_advantage <= 0: {}",
            expected_label,
            regimes[idx]
        );
    }

    assert!(run_robust_benchmark(0).is_err());
    assert!(run_robust_benchmark(MAX_ROBUST_SEEDS + 1).is_err());

    // End-to-end interactive multi-turn session across ambiguity controls.
    let ont = WorldOntology {
        actions: vec!["give".into(), "take".into(), "drop".into()],
        objects: vec!["cup".into(), "cube".into(), "key".into()],
    };
    let mut s_free = RobustSession::new(ont, RobustConfig::for_regime(StressRegime::FreeWordOrder))
        .expect("free session");
    s_free
        .record_demonstration("give", "cup", ["T1".into(), "T2".into()])
        .expect("t1");
    assert!(matches!(
        s_free.identify_token("T1").expect("ambig"),
        RobustOutcome::Abstain { .. }
    ));
    let prop = s_free
        .propose_next_question(|_, _| true)
        .expect("propose")
        .expect("next");
    s_free
        .record_declined(&prop.action, &prop.object)
        .expect("decline");
    assert_eq!(s_free.declined_count(), 1);
    let next_prop = s_free
        .propose_next_question(|_, _| true)
        .expect("propose2")
        .expect("next2");
    assert_ne!(
        (next_prop.action, next_prop.object),
        (prop.action, prop.object)
    );

    // End-to-end CLI subprocess invocation (`translator first-contact robust-bench --seeds 8 --json`).
    let cli_out = Command::new(translator_bin())
        .args(["first-contact", "robust-bench", "--seeds", "8", "--json"])
        .output()
        .expect("run translator first-contact robust-bench");
    assert!(
        cli_out.status.success(),
        "first-contact robust-bench CLI failed: {}",
        String::from_utf8_lossy(&cli_out.stderr)
    );
    let cli_json: Value =
        serde_json::from_slice(&cli_out.stdout).expect("parse robust-bench CLI JSON");
    assert_eq!(cli_json["schema_version"], ROBUST_SCHEMA_VERSION);
    assert_eq!(cli_json["seeds"], 8);
    assert_eq!(cli_json["wrong_confident_actions"], 0);
    assert_eq!(cli_json["negative_controls_passed"], true);
    assert_eq!(cli_json["all_passed"], true);
    assert!(cli_json["active_advantage"].as_i64().unwrap_or(0) > 0);
    assert_eq!(
        cli_json["regimes"].as_array().map(Vec::len),
        Some(4),
        "expected 4 regimes in CLI JSON output"
    );

    let bad_cli = Command::new(translator_bin())
        .args(["first-contact", "robust-bench", "--seeds", "0", "--json"])
        .output()
        .expect("run translator first-contact robust-bench --seeds 0");
    assert!(
        !bad_cli.status.success(),
        "expected --seeds 0 to exit non-zero"
    );
}
