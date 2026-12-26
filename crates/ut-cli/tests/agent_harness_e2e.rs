use std::fs;
use std::io::Write;
use std::process::{Command, Stdio};

fn translator_bin() -> &'static str {
    env!("CARGO_BIN_EXE_translator")
}

#[test]
fn agent_print_checks_bindings_isolates_tkg_scopes_and_locks_ephemeral() {
    let dir = std::env::temp_dir().join(format!("ut-agent-e2e-{}", ut_core::JobId::new()));
    fs::create_dir_all(&dir).expect("mkdir");
    let db = dir.join("workspace.utdb");
    let ephemeral_db = dir.join("must-not-exist.utdb");

    // 1. /check catches Wave 1 propositional binding mismatch
    let chk = Command::new(translator_bin())
        .args([
            "agent",
            "-p",
            "/check Mara paid 50 euros and Nora paid 80 euros. || Mara zahlte 80 Euro und Nora zahlte 50 Euro.",
            "--from",
            "en",
            "--to",
            "de",
            "--db",
            db.to_str().expect("db"),
            "--json",
        ])
        .output()
        .expect("check");
    assert!(
        chk.status.success(),
        "{}",
        String::from_utf8_lossy(&chk.stderr)
    );
    let chk_json: serde_json::Value = serde_json::from_slice(&chk.stdout).expect("parse check");
    assert!(
        chk_json["reply"]
            .as_str()
            .expect("reply")
            .contains("BindingMismatch"),
        "{chk_json}"
    );

    // 2. Scoped TKG remember + query + retract inside project `rail` vs isolation in `other`
    let rem = Command::new(translator_bin())
        .args([
            "agent",
            "-p",
            "/remember Platform | preferred_de | Gleis",
            "--project",
            "rail",
            "--db",
            db.to_str().expect("db"),
            "--json",
        ])
        .output()
        .expect("remember");
    assert!(rem.status.success());
    let rem_v: serde_json::Value = serde_json::from_slice(&rem.stdout).expect("rem json");
    let rail_edge_id = rem_v["receipts"][0]["edge_id"]
        .as_str()
        .expect("rail edge_id")
        .to_string();

    let rail_mem = Command::new(translator_bin())
        .args([
            "agent",
            "-p",
            "/memory Platform",
            "--project",
            "rail",
            "--db",
            db.to_str().expect("db"),
            "--json",
        ])
        .output()
        .expect("rail memory");
    assert!(rail_mem.status.success());
    let rail_v: serde_json::Value = serde_json::from_slice(&rail_mem.stdout).expect("rail json");
    assert!(
        rail_v["reply"].as_str().expect("reply").contains("Gleis"),
        "{rail_v}"
    );

    let other_mem = Command::new(translator_bin())
        .args([
            "agent",
            "-p",
            "/memory Platform",
            "--project",
            "other",
            "--db",
            db.to_str().expect("db"),
            "--json",
        ])
        .output()
        .expect("other memory");
    assert!(other_mem.status.success());
    let other_v: serde_json::Value = serde_json::from_slice(&other_mem.stdout).expect("other json");
    assert!(
        other_v["reply"]
            .as_str()
            .expect("reply")
            .contains("No active TKG edges"),
        "{other_v}"
    );

    let other_rem = Command::new(translator_bin())
        .args([
            "agent",
            "-p",
            "/remember Platform | preferred_de | Bahnsteig",
            "--project",
            "other",
            "--db",
            db.to_str().expect("db"),
            "--json",
        ])
        .output()
        .expect("other remember");
    assert!(other_rem.status.success());

    let rail_retract = Command::new(translator_bin())
        .args([
            "agent",
            "-p",
            &format!("/retract {rail_edge_id}"),
            "--project",
            "rail",
            "--db",
            db.to_str().expect("db"),
            "--json",
        ])
        .output()
        .expect("rail retract");
    assert!(rail_retract.status.success());

    let rail_after = Command::new(translator_bin())
        .args([
            "agent",
            "-p",
            "/memory Platform",
            "--project",
            "rail",
            "--db",
            db.to_str().expect("db"),
            "--json",
        ])
        .output()
        .expect("rail after retract");
    assert!(rail_after.status.success());
    let rail_after_v: serde_json::Value =
        serde_json::from_slice(&rail_after.stdout).expect("rail after json");
    assert!(
        rail_after_v["reply"]
            .as_str()
            .expect("reply")
            .contains("No active TKG edges"),
        "{rail_after_v}"
    );

    let other_after = Command::new(translator_bin())
        .args([
            "agent",
            "-p",
            "/memory Platform",
            "--project",
            "other",
            "--db",
            db.to_str().expect("db"),
            "--json",
        ])
        .output()
        .expect("other after retract");
    assert!(other_after.status.success());
    let other_after_v: serde_json::Value =
        serde_json::from_slice(&other_after.stdout).expect("other after json");
    assert!(
        other_after_v["reply"]
            .as_str()
            .expect("reply")
            .contains("Bahnsteig"),
        "{other_after_v}"
    );

    // 3. Paranoid --ephemeral refuses TKG writes and touches nothing on disk
    let eph = Command::new(translator_bin())
        .args([
            "agent",
            "-p",
            "/remember secret | note | test",
            "--ephemeral",
            "--db",
            ephemeral_db.to_str().expect("eph db"),
            "--json",
        ])
        .output()
        .expect("ephemeral");
    assert!(!eph.status.success());
    assert!(
        !ephemeral_db.exists(),
        "ephemeral mode must never create a database on disk"
    );

    // 4. Online tiers: offline blocks cleanly, ask surfaces AwaitingApproval without hitting network
    let offline_lookup = Command::new(translator_bin())
        .args([
            "agent",
            "-p",
            "/lookup https://en.wiktionary.org/wiki/test",
            "--allow-online",
            "offline",
            "--db",
            db.to_str().expect("db"),
            "--json",
        ])
        .output()
        .expect("offline lookup");
    assert!(!offline_lookup.status.success());

    let ask_lookup = Command::new(translator_bin())
        .args([
            "agent",
            "-p",
            "/lookup https://en.wiktionary.org/wiki/test",
            "--allow-online",
            "ask",
            "--db",
            db.to_str().expect("db"),
            "--json",
        ])
        .output()
        .expect("ask lookup");
    assert!(ask_lookup.status.success());
    let ask_v: serde_json::Value = serde_json::from_slice(&ask_lookup.stdout).expect("ask json");
    assert_eq!(ask_v["visual_state"]["state"], "awaiting_approval");
    assert!(ask_v["pending_approval"]["approval_id"].is_string());

    // 5. /repair command runs verifier_guided_repair over real worker IPC
    let repair_out = Command::new(translator_bin())
        .args([
            "agent",
            "-p",
            "/repair Pay 50 euros by Friday. || Zahlen Sie 99 Euro bis Freitag.",
            "--ephemeral",
            "--from",
            "en",
            "--to",
            "de",
            "--backend",
            "fake",
            "--json",
        ])
        .output()
        .expect("repair");
    assert!(
        repair_out.status.success(),
        "{}",
        String::from_utf8_lossy(&repair_out.stderr)
    );
    let repair_v: serde_json::Value =
        serde_json::from_slice(&repair_out.stdout).expect("repair json");
    assert_eq!(repair_v["receipts"][0]["attempted"], true, "{repair_v}");
    assert_eq!(repair_v["receipts"][0]["accepted"], true, "{repair_v}");
    assert_eq!(repair_v["receipts"][0]["after_warnings"], 0, "{repair_v}");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn agent_rpc_supports_multi_turn_tree_and_fork_and_session_jsonl() {
    let dir = std::env::temp_dir().join(format!("ut-agent-rpc-{}", ut_core::JobId::new()));
    fs::create_dir_all(&dir).expect("mkdir");
    let db = dir.join("rpc.utdb");
    let session = dir.join("session.jsonl");

    let mut child = Command::new(translator_bin())
        .args([
            "agent",
            "--rpc",
            "--backend",
            "fake",
            "--from",
            "en",
            "--to",
            "de",
            "--session",
            session.to_str().expect("sess"),
            "--db",
            db.to_str().expect("db"),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn rpc");

    let input = concat!(
        "{\"method\":\"submit\",\"text\":\"Hello partner\"}\n",
        "{\"method\":\"submit\",\"text\":\"/tree\"}\n",
        "{\"method\":\"submit\",\"text\":\"/fork n-1\"}\n",
        "{\"method\":\"tree\"}\n",
        "{\"method\":\"quit\"}\n"
    );
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(input.as_bytes())
        .expect("write rpc");

    let out = child.wait_with_output().expect("wait rpc");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let lines: Vec<&str> = stdout.lines().filter(|l| !l.trim().is_empty()).collect();
    assert_eq!(lines.len(), 5, "{stdout}");
    for line in &lines {
        let v: serde_json::Value = serde_json::from_str(line).expect("valid rpc json");
        assert_eq!(v["ok"], true, "{line}");
    }
    let tree_resp: serde_json::Value = serde_json::from_str(lines[3]).expect("tree json");
    assert_eq!(tree_resp["active_tip"], "n-1");
    assert!(session.is_file(), "JSONL session persisted");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ephemeral_mode_writes_zero_files_to_disk() {
    let empty_dir =
        std::env::temp_dir().join(format!("ut-ephemeral-zero-{}", ut_core::JobId::new()));
    fs::create_dir_all(&empty_dir).expect("mkdir");
    let db = empty_dir.join("must-not-create.utdb");
    let session = empty_dir.join("must-not-create.jsonl");

    let run = Command::new(translator_bin())
        .args([
            "agent",
            "-p",
            "Hello partner",
            "--ephemeral",
            "--backend",
            "fake",
            "--from",
            "en",
            "--to",
            "de",
            "--db",
            db.to_str().expect("db"),
            "--session",
            session.to_str().expect("session"),
            "--json",
        ])
        .env("HOME", &empty_dir)
        .env("USERPROFILE", &empty_dir)
        .env("LOCALAPPDATA", &empty_dir)
        .env("APPDATA", &empty_dir)
        .env("XDG_DATA_HOME", &empty_dir)
        .output()
        .expect("ephemeral -p");
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&run.stdout).expect("json");
    assert!(v["reply"].as_str().expect("reply").contains("[de]"), "{v}");

    let mut rpc = Command::new(translator_bin())
        .args([
            "agent",
            "--rpc",
            "--ephemeral",
            "--backend",
            "fake",
            "--from",
            "en",
            "--to",
            "de",
        ])
        .env("HOME", &empty_dir)
        .env("USERPROFILE", &empty_dir)
        .env("LOCALAPPDATA", &empty_dir)
        .env("APPDATA", &empty_dir)
        .env("XDG_DATA_HOME", &empty_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("ephemeral rpc");
    rpc.stdin
        .take()
        .expect("stdin")
        .write_all(
            b"{\"method\":\"submit\",\"text\":\"Check ephemeral isolation\"}\n{\"method\":\"submit\",\"text\":\"/memory secret\"}\n{\"method\":\"submit\",\"text\":\"/tree\"}\n{\"method\":\"quit\"}\n",
        )
        .expect("write rpc");
    let rpc_out = rpc.wait_with_output().expect("wait rpc");
    assert!(
        rpc_out.status.success(),
        "{}",
        String::from_utf8_lossy(&rpc_out.stderr)
    );

    let mut tui = Command::new(translator_bin())
        .args([
            "tui",
            "--ephemeral",
            "--backend",
            "fake",
            "--from",
            "en",
            "--to",
            "de",
            "--db",
            db.to_str().expect("db"),
            "--session",
            session.to_str().expect("session"),
        ])
        .env("HOME", &empty_dir)
        .env("USERPROFILE", &empty_dir)
        .env("LOCALAPPDATA", &empty_dir)
        .env("APPDATA", &empty_dir)
        .env("XDG_DATA_HOME", &empty_dir)
        .env("UT_DB_PATH", &db)
        .env("UT_MODEL_DIR", empty_dir.join("models"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("ephemeral tui");
    tui.stdin
        .take()
        .expect("stdin")
        .write_all(b"Hello partner\n/remember secret | note | test\n/retract edge-1\n/tab\n/clear\n/quit\n")
        .expect("write tui");
    let tui_out = tui.wait_with_output().expect("wait tui");
    assert!(
        tui_out.status.success(),
        "{}",
        String::from_utf8_lossy(&tui_out.stderr)
    );
    let tui_stdout = String::from_utf8_lossy(&tui_out.stdout);
    assert!(
        tui_stdout.contains("Paranoid Ephemeral: TKG locked."),
        "{tui_stdout}"
    );

    let entries: Vec<_> = fs::read_dir(&empty_dir)
        .expect("read_dir")
        .collect::<Result<Vec<_>, _>>()
        .expect("collect");
    assert_eq!(
        entries.len(),
        0,
        "ephemeral mode must write zero files to disk, found: {entries:?}"
    );

    let _ = fs::remove_dir_all(&empty_dir);
}

#[test]
fn agent_rpc_isolates_scoped_remember_and_retract_across_projects() {
    let dir = std::env::temp_dir().join(format!("ut-agent-rpc-tkg-{}", ut_core::JobId::new()));
    fs::create_dir_all(&dir).expect("mkdir");
    let db = dir.join("rpc-tkg.utdb");

    let run_rpc = |project: &str, commands: &[&str]| -> Vec<serde_json::Value> {
        let mut child = Command::new(translator_bin())
            .args([
                "agent",
                "--rpc",
                "--project",
                project,
                "--backend",
                "fake",
                "--from",
                "en",
                "--to",
                "de",
                "--db",
                db.to_str().expect("db"),
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("spawn rpc");
        let mut payload = String::new();
        for cmd in commands {
            payload.push_str(&serde_json::json!({"method": "submit", "text": cmd}).to_string());
            payload.push('\n');
        }
        payload.push_str("{\"method\":\"quit\"}\n");
        child
            .stdin
            .take()
            .expect("stdin")
            .write_all(payload.as_bytes())
            .expect("write rpc");
        let out = child.wait_with_output().expect("wait rpc");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).expect("valid json line"))
            .collect()
    };

    // 1. Project `rail` remembers Gleis and sees it
    let rail_1 = run_rpc(
        "rail",
        &[
            "/remember Platform | preferred_de | Gleis",
            "/memory Platform",
        ],
    );
    assert_eq!(rail_1[0]["ok"], true);
    let rail_edge_id = rail_1[0]["result"]["receipts"][0]["edge_id"]
        .as_str()
        .expect("rail edge_id")
        .to_string();
    assert!(
        rail_1[1]["result"]["reply"]
            .as_str()
            .expect("reply")
            .contains("Gleis")
    );

    // 2. Project `other` does NOT see `rail` edge, and remembers its own Bahnsteig
    let other_1 = run_rpc(
        "other",
        &[
            "/memory Platform",
            "/remember Platform | preferred_de | Bahnsteig",
            "/memory Platform",
        ],
    );
    assert!(
        other_1[0]["result"]["reply"]
            .as_str()
            .expect("reply")
            .contains("No active TKG edges")
    );
    let other_reply = other_1[2]["result"]["reply"].as_str().expect("reply");
    assert!(other_reply.contains("Bahnsteig"), "{other_reply}");
    assert!(!other_reply.contains("Gleis"), "{other_reply}");

    // 3. Project `rail` retracts its edge; `rail` sees 0 active edges while `other` keeps Bahnsteig
    let retract_cmd = format!("/retract {rail_edge_id}");
    let rail_2 = run_rpc(
        "rail",
        &[&retract_cmd, "/memory Platform", "/history Platform"],
    );
    assert_eq!(rail_2[0]["ok"], true);
    assert!(
        rail_2[1]["result"]["reply"]
            .as_str()
            .expect("reply")
            .contains("No active TKG edges")
    );
    assert!(
        rail_2[2]["result"]["reply"]
            .as_str()
            .expect("reply")
            .contains("superseded")
    );

    let other_2 = run_rpc("other", &["/memory Platform"]);
    assert!(
        other_2[0]["result"]["reply"]
            .as_str()
            .expect("reply")
            .contains("Bahnsteig")
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn agent_rpc_camel_blocks_allowlisted_lookup_after_pdf_inspection() {
    let dir = std::env::temp_dir().join(format!("ut-agent-camel-{}", ut_core::JobId::new()));
    let home = dir.join("isolated-home");
    fs::create_dir_all(&home).expect("mkdir");
    let db = dir.join("camel.utdb");
    let pdf_path = dir.join("brief.pdf");
    let pdf_bytes = b"%PDF-1.7\n1 0 obj << /Type /Pages /Count 1 /Kids [2 0 R] >> endobj\n\
        2 0 obj << /Type /Page /Parent 1 0 R /MediaBox [0 0 612 792] /Contents 3 0 R >> endobj\n\
        3 0 obj << /Length 48 >>\nstream\nBT\n/F1 12 Tf\n1 0 0 1 72 700 Tm (Sample brief.) Tj\nET\nendstream\nendobj\n";
    fs::write(&pdf_path, pdf_bytes).expect("write pdf");

    let mut child = Command::new(translator_bin())
        .args([
            "agent",
            "--rpc",
            "--allow-online",
            "allowlist",
            "--backend",
            "fake",
            "--from",
            "en",
            "--to",
            "de",
            "--db",
            db.to_str().expect("db"),
        ])
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .env("LOCALAPPDATA", &home)
        .env("APPDATA", &home)
        .env("XDG_DATA_HOME", &home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn camel rpc");

    let reqs = format!(
        "{}\n{}\n{}\n{}\n",
        serde_json::json!({"method": "submit", "text": "/lookup https://en.wiktionary.org/wiki/slang"}),
        serde_json::json!({"method": "submit", "text": format!("/pdf {}", pdf_path.display())}),
        serde_json::json!({"method": "submit", "text": "/lookup https://en.wiktionary.org/wiki/slang"}),
        serde_json::json!({"method": "quit"})
    );
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(reqs.as_bytes())
        .expect("write rpc");

    let out = child.wait_with_output().expect("wait rpc");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8(out.stdout).expect("utf8");
    let lines: Vec<serde_json::Value> = stdout
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).expect("parse rpc json line"))
        .collect();
    assert_eq!(lines.len(), 4, "{stdout}");

    // 1. Clean allowlisted lookup before /pdf runs without PendingApproval.
    assert_eq!(lines[0]["ok"], true, "{}", lines[0]);
    assert!(
        lines[0]["result"]["pending_approval"].is_null(),
        "allowlisted domain before document taint should not require approval: {}",
        lines[0]
    );

    // 2. /pdf inspection succeeds and marks session document_tainted.
    assert_eq!(lines[1]["ok"], true, "{}", lines[1]);

    // 3. Same allowlisted lookup after /pdf must demand explicit confirmation via CaMeL gate.
    assert_eq!(lines[2]["ok"], true, "{}", lines[2]);
    let approval = &lines[2]["result"]["pending_approval"];
    assert!(
        approval.is_object(),
        "CaMeL taint gate must require explicit approval after /pdf: {}",
        lines[2]
    );
    let reason = approval["reason"].as_str().unwrap_or("");
    assert!(
        reason.contains("attached or inspected document")
            && reason.contains("explicit confirmation"),
        "unexpected CaMeL approval reason: {approval}"
    );
    assert_eq!(lines[3]["quit"], true);

    let _ = fs::remove_dir_all(&dir);
}
