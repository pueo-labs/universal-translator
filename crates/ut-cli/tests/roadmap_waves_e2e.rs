use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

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

    let _ = fs::remove_dir_all(&dir);
}
