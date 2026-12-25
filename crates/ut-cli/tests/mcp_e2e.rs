use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::{Value, json};
use ut_core::JobId;
use ut_ooxml::fixtures;

fn translator_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_translator"))
}

fn send_rpc(
    stdin: &mut impl Write,
    stdout: &mut BufReader<impl std::io::Read>,
    msg: Value,
) -> Value {
    let line = serde_json::to_string(&msg).expect("ser");
    stdin.write_all(line.as_bytes()).expect("write");
    stdin.write_all(b"\n").expect("nl");
    stdin.flush().expect("flush");
    let mut resp = String::new();
    let n = stdout.read_line(&mut resp).expect("read");
    assert!(n > 0, "MCP server closed stdout unexpectedly");
    serde_json::from_str(&resp).expect("parse rpc response")
}

#[test]
fn mcp_stdio_server_enforces_path_confinement_and_runs_local_tools() {
    let base = std::env::temp_dir().join(format!("ut-mcp-test-{}", JobId::new()));
    let jail = base.join("allowed");
    let outside = base.join("outside-secret.txt");
    fs::create_dir_all(&jail).expect("mkdir jail");
    fs::write(&outside, "TOP_SECRET_OUTSIDE_JAIL").expect("write outside");
    fs::write(jail.join("plan.docx"), fixtures::synthetic_rich_docx()).expect("write docx");

    let mut child = Command::new(translator_bin())
        .arg("mcp-serve")
        .arg("--allow-root")
        .arg(&jail)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn mcp-serve");

    let mut stdin = child.stdin.take().expect("stdin");
    let mut stdout = BufReader::new(child.stdout.take().expect("stdout"));

    // 1. MCP Initialize handshake
    let init = send_rpc(
        &mut stdin,
        &mut stdout,
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
    );
    assert_eq!(
        init["result"]["serverInfo"]["name"],
        "universal-translator-mcp"
    );

    // 2. Tools list
    let list = send_rpc(
        &mut stdin,
        &mut stdout,
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}),
    );
    let tools = list["result"]["tools"].as_array().expect("tools array");
    assert!(tools.iter().any(|t| t["name"] == "ut_inspect_file"));
    assert!(tools.iter().any(|t| t["name"] == "ut_translate_file"));

    // 3. Inspect confined DOCX inside --allow-root -> succeeds
    let inspect = send_rpc(
        &mut stdin,
        &mut stdout,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "ut_inspect_file",
                "arguments": { "path": "plan.docx" }
            }
        }),
    );
    assert_eq!(inspect["result"]["isError"], false);
    let inspect_text = inspect["result"]["content"][0]["text"]
        .as_str()
        .expect("text");
    assert!(inspect_text.contains("\"format\": \"docx\""));

    // 4. Path escape attack (`../outside-secret.txt` AND absolute outside path) -> MUST BE REFUSED!
    let escape_rel = send_rpc(
        &mut stdin,
        &mut stdout,
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "ut_inspect_file",
                "arguments": { "path": "../outside-secret.txt" }
            }
        }),
    );
    assert_eq!(escape_rel["result"]["isError"], true);
    let err_txt = escape_rel["result"]["content"][0]["text"]
        .as_str()
        .expect("err text");
    assert!(
        err_txt.contains("PATH_CONFINEMENT_DENIED"),
        "got: {err_txt}"
    );

    let escape_abs = send_rpc(
        &mut stdin,
        &mut stdout,
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "ut_translate_file",
                "arguments": {
                    "path": "plan.docx",
                    "to": "de",
                    "out_path": outside.display().to_string()
                }
            }
        }),
    );
    assert_eq!(escape_abs["result"]["isError"], true);
    assert!(
        escape_abs["result"]["content"][0]["text"]
            .as_str()
            .expect("txt")
            .contains("PATH_CONFINEMENT_DENIED")
    );

    // 5. Translate confined DOCX inside --allow-root -> succeeds with non-clobbering copy!
    let tx = send_rpc(
        &mut stdin,
        &mut stdout,
        json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": {
                "name": "ut_translate_file",
                "arguments": {
                    "path": "plan.docx",
                    "to": "de",
                    "out_path": "plan.de.docx",
                    "backend": "fake"
                }
            }
        }),
    );
    assert_eq!(tx["result"]["isError"], false, "tx failed: {tx}");
    assert!(jail.join("plan.de.docx").exists());

    // 6. Adversarial security refusals: language path traversal, arbitrary backend exec,
    // slow-DoS backend, Windows UNC SMB leak path, and NTFS ADS stream path!
    let bad_lang = send_rpc(
        &mut stdin,
        &mut stdout,
        json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": {
                "name": "ut_translate_file",
                "arguments": { "path": "plan.docx", "to": "../../evil" }
            }
        }),
    );
    assert_eq!(bad_lang["result"]["isError"], true);

    let bad_exec_backend = send_rpc(
        &mut stdin,
        &mut stdout,
        json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "tools/call",
            "params": {
                "name": "ut_translate_text",
                "arguments": { "text": "hello", "to": "de", "backend": "llama-cli:/etc/passwd" }
            }
        }),
    );
    assert_eq!(bad_exec_backend["result"]["isError"], true);
    assert!(
        bad_exec_backend["result"]["content"][0]["text"]
            .as_str()
            .expect("txt")
            .contains("BACKEND_NOT_ALLOWED")
    );

    let bad_slow_backend = send_rpc(
        &mut stdin,
        &mut stdout,
        json!({
            "jsonrpc": "2.0",
            "id": 9,
            "method": "tools/call",
            "params": {
                "name": "ut_translate_text",
                "arguments": { "text": "hello", "to": "de", "backend": "fake:slow:99999" }
            }
        }),
    );
    assert_eq!(bad_slow_backend["result"]["isError"], true);
    assert!(
        bad_slow_backend["result"]["content"][0]["text"]
            .as_str()
            .expect("txt")
            .contains("BACKEND_NOT_ALLOWED")
    );

    let bad_unc = send_rpc(
        &mut stdin,
        &mut stdout,
        json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": {
                "name": "ut_inspect_file",
                "arguments": { "path": r"\\attacker.example\share\plan.docx" }
            }
        }),
    );
    assert_eq!(bad_unc["result"]["isError"], true);
    assert!(
        bad_unc["result"]["content"][0]["text"]
            .as_str()
            .expect("txt")
            .contains("PATH_CONFINEMENT_DENIED")
    );

    let bad_ads = send_rpc(
        &mut stdin,
        &mut stdout,
        json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": {
                "name": "ut_inspect_file",
                "arguments": { "path": "plan.docx:evilstream" }
            }
        }),
    );
    assert_eq!(bad_ads["result"]["isError"], true);
    assert!(
        bad_ads["result"]["content"][0]["text"]
            .as_str()
            .expect("txt")
            .contains("PATH_CONFINEMENT_DENIED")
    );

    // Mixed-separator UNC prefix bypass attempt (`\/` and `/\`) must be refused before canonicalize!
    let bad_mixed_unc = send_rpc(
        &mut stdin,
        &mut stdout,
        json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "tools/call",
            "params": {
                "name": "ut_inspect_file",
                "arguments": { "path": r"\/attacker.example\share\plan.docx" }
            }
        }),
    );
    assert_eq!(bad_mixed_unc["result"]["isError"], true);
    assert!(
        bad_mixed_unc["result"]["content"][0]["text"]
            .as_str()
            .expect("txt")
            .contains("PATH_CONFINEMENT_DENIED")
    );

    // Omitting optional `out_path` must derive cleanly inside --allow-root on Windows (`\\?\`) too!
    let tx_default_out = send_rpc(
        &mut stdin,
        &mut stdout,
        json!({
            "jsonrpc": "2.0",
            "id": 13,
            "method": "tools/call",
            "params": {
                "name": "ut_translate_file",
                "arguments": {
                    "path": "plan.docx",
                    "to": "fr",
                    "formality": "formal",
                    "backend": "fake"
                }
            }
        }),
    );
    assert_eq!(
        tx_default_out["result"]["isError"], false,
        "default out_path failed: {tx_default_out}"
    );
    assert!(jail.join("plan.fr.docx").exists());

    let mut call = |id: u32, name: &str, args: Value, failed: bool| {
        let msg = send_rpc(
            &mut stdin,
            &mut stdout,
            json!({
                "jsonrpc":"2.0", "id":id,"method":"tools/call",
                "params":{"name":name,"arguments":args}
            }),
        );
        assert_eq!(msg["result"]["isError"], failed, "{msg}");
        let value = msg["result"]["content"][0]["text"].as_str().expect("text");
        if failed {
            return Value::String(value.into());
        }
        serde_json::from_str(value).expect("structured response")
    };
    let short = call(
        14,
        "ut_detect_language",
        json!({"text":"OK","to":"de"}),
        false,
    );
    assert_eq!(short["lang"], "und");
    assert_eq!(short["status"], "insufficient");
    let file = call(
        15,
        "ut_detect_language",
        json!({"path":"plan.docx","to":"de"}),
        false,
    );
    assert_eq!(file["lang"], "en");
    assert_eq!(file["pair_support"], "demo_only");
    let error = call(
        16,
        "ut_translate_text",
        json!({"text":"OK","to":"de"}),
        true,
    );
    assert!(error.as_str().expect("reason").contains("SOURCE_UNCERTAIN"));
    let text = call(
        17,
        "ut_translate_text",
        json!({"text":"OK","from":"en","to":"de"}),
        false,
    );
    assert_eq!(text["translation"], "[de] OK");
    let receipt: Value = serde_json::from_str(
        tx_default_out["result"]["content"][0]["text"]
            .as_str()
            .expect("receipt"),
    )
    .expect("json");
    let rev = format!("rev:{}", receipt["job_id"].as_str().expect("id"));
    let rows = call(
        18,
        "ut_review_list",
        json!({"db_path":".ut-mcp-jobs.utdb","doc_rev_id":rev}),
        false,
    );
    assert!(!rows.as_array().expect("rows").is_empty());
    call(19, "ut_translate_text", json!({"to":"de"}), true);
    call(
        20,
        "ut_translate_text",
        json!({"text":"Read the files","from":"en","to":"de","formality":"unknown"}),
        true,
    );
    call(
        21,
        "ut_detect_language",
        json!({"path":"missing.txt"}),
        true,
    );
    let eval = call(22, "ut_eval_run", json!({}), false);
    assert!(eval.is_object());

    // 7. Directory path `.` / `subdir/.` and oversized text/glossary must be refused cleanly.
    let dir_err = call(23, "ut_inspect_file", json!({"path":"."}), true);
    assert!(
        dir_err
            .as_str()
            .unwrap_or("")
            .contains("PATH_CONFINEMENT_DENIED"),
        "{dir_err}"
    );
    let huge_text = "word ".repeat(14_000); // > 64 KiB
    let text_cap = call(
        24,
        "ut_translate_text",
        json!({"text": huge_text, "from": "en", "to": "de"}),
        true,
    );
    assert!(
        text_cap.as_str().unwrap_or("").contains("TEXT_TOO_LARGE"),
        "{text_cap}"
    );
    let huge_gloss = jail.join("huge.csv");
    fs::write(&huge_gloss, vec![b'a'; 4 * 1024 * 1024 + 32]).expect("huge csv");
    let gloss_cap = call(
        25,
        "ut_translate_file",
        json!({"path": "plan.docx", "to": "de", "glossary_path": "huge.csv"}),
        true,
    );
    assert!(
        gloss_cap
            .as_str()
            .unwrap_or("")
            .contains("INPUT_FILE_TOO_LARGE"),
        "{gloss_cap}"
    );

    drop(stdin);
    let status = child.wait().expect("wait mcp");
    assert!(status.success());
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn mcp_supports_discover_2026_structured_synthetic_warning_and_budgeted_resume() {
    let base = std::env::temp_dir().join(format!("ut-mcp-wave4-{}", JobId::new()));
    let jail = base.join("allowed");
    fs::create_dir_all(&jail).expect("mkdir jail");
    fs::write(jail.join("plan.docx"), fixtures::synthetic_rich_docx()).expect("write docx");

    // 1. Default server (no --backend pinned) -> discover 2026-07-28 + outputSchema + structuredContent + SYNTHETIC_BACKEND
    let mut child = Command::new(translator_bin())
        .arg("mcp-serve")
        .arg("--allow-root")
        .arg(&jail)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn mcp-serve");
    let mut stdin = child.stdin.take().expect("stdin");
    let mut stdout = BufReader::new(child.stdout.take().expect("stdout"));

    let disc = send_rpc(
        &mut stdin,
        &mut stdout,
        json!({"jsonrpc": "2.0", "id": 1, "method": "server/discover", "params": {}}),
    );
    assert_eq!(disc["result"]["protocolVersion"], "2026-07-28");
    assert_eq!(disc["result"]["resultType"], "complete");
    assert!(disc["result"]["ttlMs"].as_u64().unwrap_or(0) > 0);

    let list = send_rpc(
        &mut stdin,
        &mut stdout,
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}),
    );
    assert_eq!(list["result"]["resultType"], "complete");
    let tools = list["result"]["tools"].as_array().expect("tools");
    let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(names, sorted, "tools/list must be deterministically sorted");
    assert!(names.contains(&"ut_resume_job"));
    assert!(names.contains(&"ut_cancel_job"));
    assert!(tools.iter().all(|t| t["outputSchema"].is_object()));

    let txt_call = send_rpc(
        &mut stdin,
        &mut stdout,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "ut_translate_text",
                "arguments": { "text": "Open file", "from": "en", "to": "de" }
            }
        }),
    );
    assert_eq!(txt_call["result"]["isError"], false);
    assert_eq!(txt_call["result"]["resultType"], "complete");
    let sc = &txt_call["result"]["structuredContent"];
    assert_eq!(sc["execution_mode"], "deterministic_fake");
    assert_eq!(sc["backend"], "fake");
    assert!(
        sc["warnings"]
            .as_array()
            .expect("warnings")
            .iter()
            .any(|w| w["code"] == "SYNTHETIC_BACKEND"),
        "missing SYNTHETIC_BACKEND warning: {sc}"
    );

    let file_call = send_rpc(
        &mut stdin,
        &mut stdout,
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "ut_translate_file",
                "arguments": { "path": "plan.docx", "to": "de", "out_path": "syn.de.docx" }
            }
        }),
    );
    assert_eq!(file_call["result"]["isError"], false);
    assert!(
        file_call["result"]["structuredContent"]["warnings"]
            .as_array()
            .expect("warns")
            .iter()
            .any(|w| w["code"] == "SYNTHETIC_BACKEND")
    );
    drop(stdin);
    assert!(child.wait().expect("wait").success());

    // 2. Pinned slow server (`fake:slow:60`) -> budgeted pause -> resume to completion + cancel test
    let mut slow_child = Command::new(translator_bin())
        .arg("mcp-serve")
        .arg("--allow-root")
        .arg(&jail)
        .arg("--backend")
        .arg("fake:slow:60")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn slow mcp");
    let mut s_in = slow_child.stdin.take().expect("stdin");
    let mut s_out = BufReader::new(slow_child.stdout.take().expect("stdout"));

    let paused = send_rpc(
        &mut s_in,
        &mut s_out,
        json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": {
                "name": "ut_translate_file",
                "arguments": {
                    "path": "plan.docx",
                    "to": "fr",
                    "out_path": "resumed.fr.docx",
                    "db_path": "budget.utdb",
                    "time_budget_ms": 140
                }
            }
        }),
    );
    assert_eq!(paused["result"]["isError"], false, "{paused}");
    let p_sc = &paused["result"]["structuredContent"];
    assert_eq!(p_sc["status"], "budget_paused", "{p_sc}");
    assert_eq!(p_sc["resumable"], true);
    let job_id = p_sc["job_id"].as_str().expect("job_id").to_string();
    assert!(!jail.join("resumed.fr.docx").exists());

    // Resume without time limit to finish from SQLite checkpoints
    let resumed = send_rpc(
        &mut s_in,
        &mut s_out,
        json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": {
                "name": "ut_resume_job",
                "arguments": {
                    "job_id": job_id,
                    "db_path": "budget.utdb"
                }
            }
        }),
    );
    assert_eq!(resumed["result"]["isError"], false, "{resumed}");
    let r_sc = &resumed["result"]["structuredContent"];
    assert!(
        matches!(
            r_sc["status"].as_str(),
            Some("completed" | "completed_with_warnings" | "partial")
        ),
        "{r_sc}"
    );
    assert!(jail.join("resumed.fr.docx").exists());

    // Start a second budgeted job and cancel it explicitly via ut_cancel_job
    let paused2 = send_rpc(
        &mut s_in,
        &mut s_out,
        json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "tools/call",
            "params": {
                "name": "ut_translate_file",
                "arguments": {
                    "path": "plan.docx",
                    "to": "es",
                    "out_path": "cancelled.es.docx",
                    "db_path": "budget.utdb",
                    "time_budget_ms": 140
                }
            }
        }),
    );
    let p2_sc = &paused2["result"]["structuredContent"];
    assert_eq!(p2_sc["status"], "budget_paused", "{p2_sc}");
    let job2_id = p2_sc["job_id"].as_str().expect("job2_id").to_string();

    let cancelled = send_rpc(
        &mut s_in,
        &mut s_out,
        json!({
            "jsonrpc": "2.0",
            "id": 13,
            "method": "tools/call",
            "params": {
                "name": "ut_cancel_job",
                "arguments": {
                    "job_id": job2_id,
                    "db_path": "budget.utdb"
                }
            }
        }),
    );
    assert_eq!(cancelled["result"]["isError"], false, "{cancelled}");
    assert_eq!(
        cancelled["result"]["structuredContent"]["status"],
        "cancelled"
    );

    let missing_cancel = send_rpc(
        &mut s_in,
        &mut s_out,
        json!({
            "jsonrpc": "2.0",
            "id": 14,
            "method": "tools/call",
            "params": {
                "name": "ut_cancel_job",
                "arguments": { "job_id": "nonexistent-job", "db_path": "budget.utdb" }
            }
        }),
    );
    assert_eq!(missing_cancel["result"]["isError"], true);

    drop(s_in);
    assert!(slow_child.wait().expect("wait slow").success());
    let _ = fs::remove_dir_all(&base);
}

fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = 0u32.wrapping_sub(crc & 1);
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn build_stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for &(name, data) in entries {
        let offset = out.len() as u32;
        let name_bytes = name.as_bytes();
        let name_len = name_bytes.len() as u16;
        let crc = crc32_ieee(data);
        let size = data.len() as u32;

        // Local file header (STORED = 0)
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        // Central directory header
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&name_len.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }

    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    let count = entries.len() as u16;
    out.extend_from_slice(&central);

    // End of central directory
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

fn build_50_para_docx() -> Vec<u8> {
    let content_types = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
</Types>"#;
    let root_rels = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#;
    let mut doc = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"\n\
                     xmlns:w14=\"http://schemas.microsoft.com/office/word/2010/wordml\">\n\
         <w:body>\n",
    );
    for i in 1..=50u32 {
        doc.push_str(&format!(
            "  <w:p w14:paraId=\"{:08X}\"><w:r><w:t>Clause {i:02}: Review item {} with limit {i}0.</w:t></w:r></w:p>\n",
            0x2000_0000 + i,
            i + 100
        ));
    }
    doc.push_str("</w:body>\n</w:document>\n");

    build_stored_zip(&[
        ("[Content_Types].xml", content_types),
        ("_rels/.rels", root_rels),
        ("word/document.xml", doc.as_bytes()),
    ])
}

#[test]
fn mcp_50_segment_docx_budgeted_resume_matches_single_call_and_schemas() {
    let base = std::env::temp_dir().join(format!("ut-mcp-50seg-{}", JobId::new()));
    let jail = base.join("allowed");
    fs::create_dir_all(&jail).expect("mkdir jail");
    let docx_path = jail.join("big50.docx");
    fs::write(&docx_path, build_50_para_docx()).expect("write 50-para docx");

    // 1. Baseline 1-call fake server: verify 2024-11-05 + 2026-07-28 handshake parity and full output
    let mut single_child = Command::new(translator_bin())
        .arg("mcp-serve")
        .arg("--allow-root")
        .arg(&jail)
        .arg("--backend")
        .arg("fake")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn single mcp");
    let mut stdin1 = single_child.stdin.take().expect("stdin");
    let mut stdout1 = BufReader::new(single_child.stdout.take().expect("stdout"));

    let init = send_rpc(
        &mut stdin1,
        &mut stdout1,
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
    );
    assert_eq!(init["result"]["protocolVersion"], "2024-11-05", "{init}");

    let disc = send_rpc(
        &mut stdin1,
        &mut stdout1,
        json!({"jsonrpc": "2.0", "id": 2, "method": "server/discover", "params": {}}),
    );
    assert_eq!(disc["result"]["protocolVersion"], "2026-07-28", "{disc}");
    assert_eq!(disc["result"]["resultType"], "complete");

    let list = send_rpc(
        &mut stdin1,
        &mut stdout1,
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list", "params": {}}),
    );
    let tools = list["result"]["tools"].as_array().expect("tools");
    assert!(tools.iter().all(|t| t["outputSchema"].is_object()));

    let single_call = send_rpc(
        &mut stdin1,
        &mut stdout1,
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "ut_translate_file",
                "arguments": {
                    "path": "big50.docx",
                    "from": "en",
                    "to": "de",
                    "out_path": "single.de.docx",
                    "db_path": "single50.utdb"
                }
            }
        }),
    );
    assert_eq!(single_call["result"]["isError"], false, "{single_call}");
    assert_eq!(single_call["result"]["resultType"], "complete");
    let s_sc = &single_call["result"]["structuredContent"];
    assert_eq!(s_sc["coverage"]["translated"], 50, "{s_sc}");
    assert!(
        s_sc["warnings"]
            .as_array()
            .expect("warnings")
            .iter()
            .any(|w| w["code"] == "SYNTHETIC_BACKEND"),
        "{s_sc}"
    );
    drop(stdin1);
    assert!(single_child.wait().expect("wait single").success());

    // 2. Slow server (`fake:slow:30`): budgeted ut_translate_file + ut_resume_job loop to completion
    let mut slow_child = Command::new(translator_bin())
        .arg("mcp-serve")
        .arg("--allow-root")
        .arg(&jail)
        .arg("--backend")
        .arg("fake:slow:30")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn slow mcp");
    let mut stdin2 = slow_child.stdin.take().expect("stdin");
    let mut stdout2 = BufReader::new(slow_child.stdout.take().expect("stdout"));

    let disc2 = send_rpc(
        &mut stdin2,
        &mut stdout2,
        json!({"jsonrpc": "2.0", "id": 10, "method": "server/discover", "params": {}}),
    );
    assert_eq!(disc2["result"]["protocolVersion"], "2026-07-28");

    let mut resp = send_rpc(
        &mut stdin2,
        &mut stdout2,
        json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": {
                "name": "ut_translate_file",
                "arguments": {
                    "path": "big50.docx",
                    "from": "en",
                    "to": "de",
                    "out_path": "resumed.de.docx",
                    "db_path": "resume50.utdb",
                    "time_budget_ms": 500
                }
            }
        }),
    );
    assert_eq!(resp["result"]["isError"], false, "{resp}");
    assert_eq!(resp["result"]["resultType"], "complete");
    assert_eq!(
        resp["result"]["structuredContent"]["status"], "budget_paused",
        "{resp}"
    );
    assert_eq!(resp["result"]["structuredContent"]["resumable"], true);
    assert!(
        matches!(
            resp["result"]["structuredContent"]["total_segments"].as_u64(),
            Some(0 | 50)
        ),
        "{resp}"
    );
    let job_id = resp["result"]["structuredContent"]["job_id"]
        .as_str()
        .expect("job_id")
        .to_string();

    let mut hops = 0u64;
    while resp["result"]["structuredContent"]["status"] == "budget_paused" {
        hops += 1;
        assert!(hops <= 20, "resume loop exceeded cap: {resp}");
        let mut args = json!({
            "job_id": job_id,
            "db_path": "resume50.utdb"
        });
        if hops <= 2 {
            args.as_object_mut()
                .expect("obj")
                .insert("time_budget_ms".into(), json!(500));
        }
        resp = send_rpc(
            &mut stdin2,
            &mut stdout2,
            json!({
                "jsonrpc": "2.0",
                "id": 11 + hops,
                "method": "tools/call",
                "params": {
                    "name": "ut_resume_job",
                    "arguments": args
                }
            }),
        );
        assert_eq!(resp["result"]["isError"], false, "hop {hops}: {resp}");
        assert_eq!(resp["result"]["resultType"], "complete");
        assert!(
            resp["result"]["structuredContent"]["warnings"]
                .as_array()
                .expect("warnings")
                .iter()
                .any(|w| w["code"] == "SYNTHETIC_BACKEND"),
            "hop {hops}: {resp}"
        );
    }
    let final_sc = &resp["result"]["structuredContent"];
    assert!(
        matches!(
            final_sc["status"].as_str(),
            Some("completed" | "completed_with_warnings")
        ),
        "{final_sc}"
    );
    assert_eq!(final_sc["coverage"]["total_segments"], 50, "{final_sc}");
    assert_eq!(final_sc["coverage"]["unchanged"], 0, "{final_sc}");
    drop(stdin2);
    assert!(slow_child.wait().expect("wait slow").success());

    let single_bytes = fs::read(jail.join("single.de.docx")).expect("single out");
    let resumed_bytes = fs::read(jail.join("resumed.de.docx")).expect("resumed out");
    let policy = ut_ooxml::OoxmlPolicy::default();
    let (_, single_segs, _) =
        ut_ooxml::extract_segments_stream(std::io::Cursor::new(&single_bytes), &policy)
            .expect("extract single");
    let (_, resumed_segs, _) =
        ut_ooxml::extract_segments_stream(std::io::Cursor::new(&resumed_bytes), &policy)
            .expect("extract resumed");
    assert_eq!(single_segs.len(), 50);
    assert_eq!(resumed_segs.len(), single_segs.len());
    let single_pairs: Vec<(String, String)> = single_segs
        .into_iter()
        .map(|s| (s.id, s.source_plain))
        .collect();
    let resumed_pairs: Vec<(String, String)> = resumed_segs
        .into_iter()
        .map(|s| (s.id, s.source_plain))
        .collect();
    assert_eq!(resumed_pairs, single_pairs);

    let _ = fs::remove_dir_all(&base);
}
