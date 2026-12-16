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

fn send_rpc(stdin: &mut impl Write, stdout: &mut BufReader<impl std::io::Read>, msg: Value) -> Value {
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
    assert_eq!(init["result"]["serverInfo"]["name"], "universal-translator-mcp");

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
    let inspect_text = inspect["result"]["content"][0]["text"].as_str().expect("text");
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
    let err_txt = escape_rel["result"]["content"][0]["text"].as_str().expect("err text");
    assert!(err_txt.contains("PATH_CONFINEMENT_DENIED"), "got: {err_txt}");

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
    assert_eq!(tx_default_out["result"]["isError"], false, "default out_path failed: {tx_default_out}");
    assert!(jail.join("plan.fr.docx").exists());

    drop(stdin);
    let status = child.wait().expect("wait mcp");
    assert!(status.success());
    let _ = fs::remove_dir_all(&base);
}
