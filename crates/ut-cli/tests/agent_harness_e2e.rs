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

    // 2. Scoped TKG remember + query inside project `rail` vs isolation in `other`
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
