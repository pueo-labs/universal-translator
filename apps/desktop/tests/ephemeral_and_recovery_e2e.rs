use std::fs;
use std::process::Command;

fn desktop_bin() -> &'static str {
    env!("CARGO_BIN_EXE_ut-desktop")
}

#[test]
fn desktop_ephemeral_flag_writes_zero_bytes_to_data_dir() {
    let root = std::env::temp_dir().join(format!("ut-desktop-bin-eph-{}", ut_core::JobId::new()));
    let empty_data_dir = root.join("isolated-data");
    let shot_dir = root.join("shots");
    fs::create_dir_all(&empty_data_dir).expect("mkdir data");
    fs::create_dir_all(&shot_dir).expect("mkdir shot");

    let shot_path = shot_dir.join("ephemeral-home.png");
    let shot_run_path = shot_dir.join("ephemeral-run.png");
    let db_path = empty_data_dir.join("must-not-create.utdb");
    let model_dir = empty_data_dir.join("models");

    let out = Command::new(desktop_bin())
        .args([
            "--ephemeral",
            "--backend",
            "fake",
            "--render-screenshot",
            shot_path.to_str().expect("shot path"),
        ])
        .env("HOME", &empty_data_dir)
        .env("USERPROFILE", &empty_data_dir)
        .env("LOCALAPPDATA", &empty_data_dir)
        .env("APPDATA", &empty_data_dir)
        .env("XDG_DATA_HOME", &empty_data_dir)
        .env("XDG_CONFIG_HOME", &empty_data_dir)
        .env("UT_DB_PATH", &db_path)
        .env("UT_MODEL_DIR", &model_dir)
        .output()
        .expect("run ut-desktop --ephemeral");

    assert!(
        out.status.success(),
        "ut-desktop --ephemeral failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(shot_path.is_file(), "screenshot should be rendered");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let summary: serde_json::Value = serde_json::from_str(stdout.trim()).expect("parse json");
    assert_eq!(summary["tab"], 9, "Home must be default view: {summary}");

    // Also run an active ephemeral translation turn via worker IPC and confirm 0 disk bytes written
    let run_out = Command::new(desktop_bin())
        .args([
            "--ephemeral",
            "--backend",
            "fake",
            "--from",
            "en",
            "--to",
            "de",
            "--text",
            "Check ephemeral isolation",
            "--run",
            "--render-screenshot",
            shot_run_path.to_str().expect("shot run path"),
        ])
        .env("HOME", &empty_data_dir)
        .env("USERPROFILE", &empty_data_dir)
        .env("LOCALAPPDATA", &empty_data_dir)
        .env("APPDATA", &empty_data_dir)
        .env("XDG_DATA_HOME", &empty_data_dir)
        .env("XDG_CONFIG_HOME", &empty_data_dir)
        .env("UT_DB_PATH", &db_path)
        .env("UT_MODEL_DIR", &model_dir)
        .output()
        .expect("run ut-desktop --ephemeral --run");
    assert!(
        run_out.status.success(),
        "ut-desktop --ephemeral --run failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    let run_summary: serde_json::Value =
        serde_json::from_str(String::from_utf8_lossy(&run_out.stdout).trim()).expect("parse run");
    assert_eq!(run_summary["ok"], true, "{run_summary}");

    let entries: Vec<_> = fs::read_dir(&empty_data_dir)
        .expect("read_dir")
        .collect::<Result<Vec<_>, _>>()
        .expect("collect");
    assert_eq!(
        entries.len(),
        0,
        "desktop --ephemeral must write zero files/dirs to data dir, found: {entries:?}"
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn desktop_worker_roundtrip_renders_translation_end_to_end() {
    let root = std::env::temp_dir().join(format!("ut-desktop-bin-run-{}", ut_core::JobId::new()));
    let data_dir = root.join("data");
    let shot_dir = root.join("shots");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&shot_dir).expect("mkdir shot");

    let shot_path = shot_dir.join("translate-run.png");
    let db_path = data_dir.join("desktop.utdb");
    let model_dir = data_dir.join("models");

    let out = Command::new(desktop_bin())
        .args([
            "--backend",
            "fake",
            "--from",
            "en",
            "--to",
            "de",
            "--text",
            "Our train leaves at 09:30.",
            "--run",
            "--render-screenshot",
            shot_path.to_str().expect("shot path"),
        ])
        .env("HOME", &data_dir)
        .env("USERPROFILE", &data_dir)
        .env("LOCALAPPDATA", &data_dir)
        .env("APPDATA", &data_dir)
        .env("XDG_DATA_HOME", &data_dir)
        .env("XDG_CONFIG_HOME", &data_dir)
        .env("UT_DB_PATH", &db_path)
        .env("UT_MODEL_DIR", &model_dir)
        .output()
        .expect("run ut-desktop --run");

    assert!(
        out.status.success(),
        "ut-desktop --run failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let summary: serde_json::Value = serde_json::from_str(stdout.trim()).expect("parse json");
    assert_eq!(summary["ok"], true, "{summary}");
    assert_eq!(summary["tab"], 3, "{summary}");

    let _ = fs::remove_dir_all(&root);
}
