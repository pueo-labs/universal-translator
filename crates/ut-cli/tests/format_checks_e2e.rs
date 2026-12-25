use std::fs;
use std::process::Command;

use serde_json::Value;
use ut_core::JobId;
use ut_ooxml::fixtures;

fn translator_bin() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_BIN_EXE_translator"))
}

fn run_json(args: &[&str]) -> Value {
    let out = Command::new(translator_bin())
        .args(args)
        .output()
        .expect("run translator");
    assert!(
        out.status.success(),
        "command {:?} failed ({:?}):\nstdout: {}\nstderr: {}",
        args,
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "invalid json from {:?}: {e}\nstdout: {}",
            args,
            String::from_utf8_lossy(&out.stdout)
        )
    })
}

fn warning_codes(receipt: &Value) -> Vec<String> {
    receipt["warnings"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|w| w["code"].as_str().map(ToString::to_string))
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn all_documented_formats_detect_drift_and_protect_placeholders() {
    let dir = std::env::temp_dir().join(format!("ut-all-formats-qa-{}", JobId::new()));
    fs::create_dir_all(&dir).expect("mkdir");
    let db = dir.join("qa.utdb");
    let db_s = db.to_str().expect("db");

    // Binary Office fixtures
    let docx_in = dir.join("plan.docx");
    let pptx_in = dir.join("deck.pptx");
    let xlsx_in = dir.join("sheet.xlsx");
    fs::write(&docx_in, fixtures::synthetic_rich_docx()).expect("docx");
    fs::write(&pptx_in, fixtures::synthetic_rich_pptx()).expect("pptx");
    fs::write(&xlsx_in, fixtures::synthetic_formula_xlsx()).expect("xlsx");

    // Plain/text/localization/caption fixtures covering all 11+ README formats
    let text_fixtures: [(&str, &str); 11] = [
        (
            "guide.md",
            "# Release 1\n\nDownload 2 builds at [Docs](https://example.org/docs).\n",
        ),
        (
            "page.html",
            "<html><body><h1>Plan 1</h1><p>Check 2 items</p></body></html>",
        ),
        (
            "app.po",
            "msgctxt \"menu\"\n#. Short label\nmsgid \"Open 1 file\"\nmsgstr \"\"\n\nmsgid \"1 item\"\nmsgid_plural \"%d items\"\nmsgstr[0] \"\"\nmsgstr[1] \"\"\n",
        ),
        (
            "Local.xcstrings",
            r#"{"sourceLanguage":"en","version":"1.0","strings":{"k_count":{"comment":"Count label","localizations":{"en":{"stringUnit":{"state":"translated","value":"Open %@ files"}}}},"plain_1":{"localizations":{"en":{"stringUnit":{"state":"translated","value":"See 1 item"}}}}}}"#,
        ),
        (
            "strings.xml",
            r#"<resources><!-- Menu item --><string name="open_n">Open %1$s of 2</string><string name="plain">Step 1</string></resources>"#,
        ),
        (
            "app.ftl",
            "# Header\nwelcome = Hello { $name }, 1 file ready.\n",
        ),
        (
            "messages.mf2",
            ".input {$count :number}\n.match $count\none {{Saved {$count} local file.}}\n* {{Saved {$count} local files.}}\n",
        ),
        (
            "app_en.arb",
            r#"{"@@locale":"en","items":"{count, plural, one {1 item} other {# items}}","@items":{"description":"Item counter"}}"#,
        ),
        (
            "captions.vtt",
            "WEBVTT\n\n00:00:00.000 --> 00:00:02.500\n<v Speaker 1>Platform 1 opens at 2.\n",
        ),
        (
            "captions.srt",
            "1\n00:00:00,000 --> 00:00:02,500\nPlatform 1 opens at 2.\n\n",
        ),
        ("notes.txt", "Platform 1 opens at 2.\n"),
    ];

    // 1. Run `fake:polish-drift` on every Office + text/localization/caption format
    for (name, path) in [
        ("plan.docx", docx_in.as_path()),
        ("deck.pptx", pptx_in.as_path()),
        ("sheet.xlsx", xlsx_in.as_path()),
    ] {
        let out = dir.join(format!("drift-{name}"));
        let rec = run_json(&[
            "translate",
            path.to_str().expect("in"),
            "--from",
            "en",
            "--to",
            "de",
            "--backend",
            "fake:polish-drift",
            "--db",
            db_s,
            "--out",
            out.to_str().expect("out"),
            "--json",
        ]);
        let codes = warning_codes(&rec);
        assert!(
            codes
                .iter()
                .any(|c| c == "NUMBER_MISMATCH" || c == "UNMATCHED_PLACEHOLDER"),
            "{name} should emit QA drift warning under fake:polish-drift: {rec}"
        );
        assert!(
            rec["coverage"]["suspicious"].as_u64().unwrap_or(0) >= 1,
            "{name} should count suspicious segments under fake:polish-drift: {rec}"
        );
        if name == "sheet.xlsx" {
            assert_eq!(
                rec["coverage"]["skipped"].as_u64(),
                Some(2),
                "sheet.xlsx should separate 2 skipped formula cells from translated/suspicious: {rec}"
            );
        }
    }

    for (name, body) in text_fixtures {
        let in_path = dir.join(name);
        fs::write(&in_path, body).expect("write fixture");
        let drift_out = dir.join(format!("drift-{name}"));
        let rec = run_json(&[
            "translate",
            in_path.to_str().expect("in"),
            "--from",
            "en",
            "--to",
            "de",
            "--backend",
            "fake:polish-drift",
            "--db",
            db_s,
            "--out",
            drift_out.to_str().expect("out"),
            "--json",
        ]);
        let codes = warning_codes(&rec);
        assert!(
            codes
                .iter()
                .any(|c| c == "NUMBER_MISMATCH" || c == "UNMATCHED_PLACEHOLDER"),
            "{name} missed QA drift warning under fake:polish-drift: {rec}"
        );

        let rendered = fs::read_to_string(&drift_out).expect("read drift out");
        assert!(
            !rendered.contains("<x9/>"),
            "{name} leaked broken mask token <x9/>:\n{rendered}"
        );

        if name == "app.po" {
            assert!(
                rendered.contains("msgstr[1] \"\""),
                "blocked plural slot in .po must emit empty msgstr[1]:\n{rendered}"
            );
            assert!(rec["coverage"]["unchanged"].as_u64().unwrap_or(0) >= 1);
        } else if name == "Local.xcstrings" {
            let parsed: Value = serde_json::from_str(&rendered).expect("xcstrings json");
            assert_eq!(
                parsed["strings"]["k_count"]["localizations"]["de"]["stringUnit"]["state"],
                "needs_review"
            );
            assert_eq!(
                parsed["strings"]["k_count"]["localizations"]["de"]["stringUnit"]["value"],
                "Open %@ files"
            );
            assert_eq!(
                parsed["strings"]["plain_1"]["localizations"]["de"]["stringUnit"]["state"],
                "needs_review"
            );
        } else if name == "strings.xml" {
            assert!(
                rendered.contains("Open %1$s of 2"),
                "blocked Android string must preserve original %1$s:\n{rendered}"
            );
        } else if name == "app.ftl" {
            assert!(
                rendered.contains("Hello { $name }, 1 file ready."),
                "blocked FTL string must preserve original {{ $name }}:\n{rendered}"
            );
        } else if name == "messages.mf2" {
            assert!(
                rendered.contains("Saved {$count} local files."),
                "blocked MF2 string must preserve original {{$count}}:\n{rendered}"
            );
        } else if name == "app_en.arb" {
            assert!(
                rendered.contains("# items"),
                "blocked ARB plural must preserve # placeholder:\n{rendered}"
            );
        }

        // Clean `fake` run must succeed without blocking warnings and keep exact placeholders
        let clean_out = dir.join(format!("clean-{name}"));
        let clean_rec = run_json(&[
            "translate",
            in_path.to_str().expect("in"),
            "--from",
            "en",
            "--to",
            "de",
            "--backend",
            "fake",
            "--db",
            db_s,
            "--out",
            clean_out.to_str().expect("out"),
            "--json",
        ]);
        assert_eq!(
            clean_rec["coverage"]["unchanged"].as_u64().unwrap_or(99),
            0,
            "{name} should have 0 blocked segments under clean fake: {clean_rec}"
        );
        let clean_text = fs::read_to_string(&clean_out).expect("clean out");
        assert!(
            !clean_text.contains("<x1/>"),
            "{name} left un-restored mask token <x1/>:\n{clean_text}"
        );
    }

    // 2. PDF overlay must also emit per-span QA drift warnings in JSON receipt
    let pdf_path = dir.join("check.pdf");
    let pdf_bytes = b"%PDF-1.7\n1 0 obj << /Type /Pages /Count 1 /Kids [2 0 R] >> endobj\n\
        2 0 obj << /Type /Page /Parent 1 0 R /MediaBox [0 0 612 792] /Contents 3 0 R >> endobj\n\
        3 0 obj << /Length 90 >>\nstream\n\
        BT\n/F1 12 Tf\n1 0 0 1 72 700 Tm (Platform 1 opens at 2.) Tj\nET\nendstream\nendobj\n";
    fs::write(&pdf_path, pdf_bytes).expect("write pdf");
    let overlay_out = dir.join("check.overlay.html");
    let pdf_rec = run_json(&[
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
        overlay_out.to_str().expect("overlay"),
        "--json",
    ]);
    let pdf_codes = warning_codes(&pdf_rec);
    assert!(
        pdf_codes.iter().any(|c| c == "NUMBER_MISMATCH"),
        "pdf overlay must surface per-span NUMBER_MISMATCH warnings: {pdf_rec}"
    );

    // 3. Verifier-guided bounded self-repair (`fake:repair-on-retry`) must fix initial drift cleanly
    // across DOCX, Markdown, .po, .vtt, .txt, and PDF overlay with zero blocking warnings left.
    let guide_in = dir.join("guide.md");
    let po_in = dir.join("app.po");
    let vtt_in = dir.join("captions.vtt");
    let txt_in = dir.join("notes.txt");
    for (name, path) in [
        ("plan.docx", docx_in.as_path()),
        ("guide.md", guide_in.as_path()),
        ("app.po", po_in.as_path()),
        ("captions.vtt", vtt_in.as_path()),
        ("notes.txt", txt_in.as_path()),
    ] {
        let repaired_out = dir.join(format!("repaired-{name}"));
        let rec = run_json(&[
            "translate",
            path.to_str().expect("in"),
            "--from",
            "en",
            "--to",
            "de",
            "--backend",
            "fake:repair-on-retry",
            "--db",
            db_s,
            "--out",
            repaired_out.to_str().expect("out"),
            "--json",
        ]);
        assert_eq!(
            rec["coverage"]["unchanged"].as_u64().unwrap_or(99),
            0,
            "{name} should repair drift monotonically on retry: {rec}"
        );
        assert!(
            rec["coverage"]["translated"].as_u64().unwrap_or(0) >= 1,
            "{name} should record repaired translated segments: {rec}"
        );
        if name != "plan.docx" {
            let body = fs::read_to_string(&repaired_out).expect("read repaired");
            assert!(
                body.contains("[de:repaired]"),
                "{name} missing repaired output marker:\n{body}"
            );
            assert!(
                !body.contains("999999"),
                "{name} leaked un-repaired drift:\n{body}"
            );
        }
    }
    let pdf_repaired_out = dir.join("check.repaired.overlay.html");
    let pdf_repaired = run_json(&[
        "pdf",
        "overlay",
        pdf_path.to_str().expect("pdf"),
        "--from",
        "en",
        "--to",
        "de",
        "--backend",
        "fake:repair-on-retry",
        "--out",
        pdf_repaired_out.to_str().expect("overlay"),
        "--json",
    ]);
    assert_eq!(pdf_repaired["translated_spans"].as_u64(), Some(1));
    assert_eq!(pdf_repaired["unchanged_spans"].as_u64(), Some(0));
    let html_body = fs::read_to_string(&pdf_repaired_out).expect("read repaired html");
    assert!(html_body.contains("[de:repaired]"));

    // 4. Benign clean translations across Office & text/localization/caption formats verify
    // receipt coverage separation and zero blocking warnings.
    let benign_files = [
        "plan.docx",
        "deck.pptx",
        "sheet.xlsx",
        "guide.md",
        "page.html",
        "app.po",
        "Local.xcstrings",
        "strings.xml",
        "app.ftl",
        "messages.mf2",
        "app_en.arb",
        "captions.vtt",
        "captions.srt",
        "notes.txt",
    ];
    for name in benign_files {
        let in_path = dir.join(name);
        let out_path = dir.join(format!("benign-{name}"));
        let rec = run_json(&[
            "translate",
            in_path.to_str().expect("in"),
            "--from",
            "en",
            "--to",
            "de",
            "--backend",
            "fake",
            "--db",
            db_s,
            "--out",
            out_path.to_str().expect("out"),
            "--json",
        ]);
        let blocking: Vec<&Value> = rec["warnings"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|w| w["severity"] == "blocking")
            .collect();
        assert!(
            blocking.is_empty(),
            "{name} emitted blocking warnings on benign translation: {blocking:?}"
        );
        let total = rec["coverage"]["total_segments"].as_u64().unwrap_or(0);
        let translated = rec["coverage"]["translated"].as_u64().unwrap_or(0);
        let unchanged = rec["coverage"]["unchanged"].as_u64().unwrap_or(99);
        let suspicious = rec["coverage"]["suspicious"].as_u64().unwrap_or(99);
        assert!(total >= 1 && translated >= 1, "{name} bad coverage: {rec}");
        assert_eq!(unchanged, 0, "{name} had unchanged segments: {rec}");
        assert_eq!(suspicious, 0, "{name} had suspicious segments: {rec}");
    }

    let _ = fs::remove_dir_all(&dir);
}
