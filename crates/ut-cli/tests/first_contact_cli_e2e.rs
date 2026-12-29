use std::fs;
use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;
use ut_core::JobId;

fn translator_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_translator"))
}

fn run_cli_json(args: &[&str]) -> Value {
    let out = Command::new(translator_bin())
        .args(args)
        .output()
        .expect("run translator cli");
    assert!(
        out.status.success(),
        "cli {:?} failed:\nstdout={}\nstderr={}",
        args,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("parse cli json")
}

#[test]
fn count_contrast_replays_declines_corrections_and_partner_changes() {
    let demo = run_cli_json(&["first-contact", "contrast", "--json"]);
    let tolerant = run_cli_json(&["first-contact", "contrast", "--tolerate", "1", "--json"]);
    assert_eq!(tolerant["contradictions"].as_array().map(Vec::len), Some(6));
    assert!(tolerant["report"].is_object() && !tolerant["outcome"].is_null());
    let refused = std::process::Command::new(env!("CARGO_BIN_EXE_translator"))
        .args(["first-contact", "contrast", "--tolerate", "many"])
        .output()
        .expect("run translator");
    assert_eq!(refused.status.code(), Some(2));
    let text = std::process::Command::new(env!("CARGO_BIN_EXE_translator"))
        .args(["first-contact", "contrast", "--tolerate", "0"])
        .output()
        .expect("run translator");
    assert!(String::from_utf8_lossy(&text.stdout).contains("Allowing 0 mistaken replies"));
    assert_eq!(demo["next"]["scene"]["objects"], 3);
    assert_eq!(demo["status"], "ambiguous");
    let path = std::env::temp_dir().join(format!("ut-contrast-{}.json", JobId::new()));
    let file = path.to_str().expect("study path");
    let replay = |study: &Value| {
        let saved = serde_json::to_vec(study).expect("json");
        fs::write(&path, &saved).expect("save");
        let r = run_cli_json(&["first-contact", "contrast", file, "--json"]);
        assert_eq!(fs::read(&path).expect("read back"), saved);
        r
    };
    let mut study = serde_json::json!({
        "partner":"A","marker":"-ta",
        "observations":[
            {"partner":"A","scene":{"objects":1,"actors":1,"trips":1},"reply":"plain"},
            {"partner":"A","scene":{"objects":2,"actors":1,"trips":1},"reply":"marked"},
            {"partner":"A","scene":{"objects":3,"actors":1,"trips":1},"reply":"declined"},
            {"partner":"B","scene":{"objects":3,"actors":1,"trips":1},"reply":"plain"}
        ],
        "predict":{"objects":4,"actors":1,"trips":2}
    });
    let skipped = replay(&study);
    assert_eq!(skipped["declined_rows"], serde_json::json!([3]));
    assert!(skipped["predicted_marker"].is_null());
    study["observations"][2]["reply"] = "marked".into();
    assert_eq!(replay(&study)["predicted_marker"], true);
    study["observations"][2]["reply"] = "plain".into();
    assert_eq!(replay(&study)["predicted_marker"], false);
    study["partner"] = "B".into();
    let switched = replay(&study);
    assert_eq!(switched["evidence_rows"], serde_json::json!([4]));
    assert!(switched["predicted_marker"].is_null());
    study["observations"][0]["reply"] = "hidden-private-marker".into();
    fs::write(&path, study.to_string()).expect("invalid input");
    let rejected = Command::new(translator_bin())
        .args(["first-contact", "contrast", file, "--json"])
        .output()
        .expect("reject");
    assert!(!rejected.status.success());
    assert!(!String::from_utf8_lossy(&rejected.stdout).contains("hidden-private-marker"));
    fs::remove_file(path).expect("remove fixture");
}

#[test]
fn first_contact_stateful_cli_session_survives_restart_abstain_recover_and_exports_cldf_elan() {
    let dir = std::env::temp_dir().join(format!("ut-fc-cli-{}", JobId::new()));
    fs::create_dir_all(&dir).expect("mkdir");
    let sess = dir.join("session.json");
    let sess_str = sess.to_string_lossy().to_string();

    // 1. Init portable local session bundle (2 actions x 2 objects for crisp minimal-turn proof)
    run_cli_json(&[
        "first-contact",
        "init",
        &sess_str,
        "--actions",
        "give,take",
        "--objects",
        "water,stone",
        "--partner",
        "field-partner",
        "--json",
    ]);

    // 2. Before sufficient contrast, interpret MUST abstain honestly (zero false confidence!)
    let pre = run_cli_json(&[
        "first-contact",
        "interpret",
        &sess_str,
        "--signal",
        "KA LU",
        "--json",
    ]);
    assert_eq!(pre["outcome"], "abstain");

    // 3. Propose next highest-EIG experiment
    let prop = run_cli_json(&["first-contact", "propose", &sess_str, "--json"]);
    assert!(prop["expected_information_gain"].as_f64().unwrap_or(0.0) > 0.0);

    let before_skip = fs::read(&sess_str).expect("session");
    let skipped = run_cli_json(&[
        "first-contact",
        "observe",
        &sess_str,
        "--feedback",
        "skip",
        "--json",
    ]);
    assert_eq!(skipped["skipped"], true);
    assert_eq!(fs::read(&sess_str).expect("session"), before_skip);

    // 4. Observe grounded examples (true grammar: Action-Object: give=KA, take=MO, water=LU, stone=RI)
    //    Event 1: KA LU -> give:water (with audio range so ELAN export has real TIME_SLOTs!)
    run_cli_json(&[
        "first-contact",
        "observe",
        &sess_str,
        "--signal",
        "KA LU",
        "--action",
        "give",
        "--object",
        "water",
        "--audio-range",
        "1000:1800",
        "--json",
    ]);
    let before = fs::read(&sess).expect("saved observation");
    let ws: Value = serde_json::from_slice(&before).expect("session JSON");
    let anchor = &ws["bundle"]["events"][0]["signal"];
    assert_eq!(anchor["modality"], "audio_range");
    assert!(anchor.get("asset_sha256").is_none());
    for extra in [
        &["--correct-event", "1", "--feedback", "rejected"][..],
        &["--file", &sess_str],
    ] {
        let output = Command::new(translator_bin())
            .args([
                "first-contact",
                "observe",
                &sess_str,
                "--action",
                "give",
                "--object",
                "water",
                "--signal",
                "KA LU",
            ])
            .args(extra)
            .output()
            .expect("observation");
        assert!(!output.status.success());
        assert_eq!(fs::read(&sess).expect("unchanged"), before);
    }
    //    Event 2: KA RI -> give:stone (disambiguates give=KA, water=LU, stone=RI, and order=Action-Object!)
    run_cli_json(&[
        "first-contact",
        "observe",
        &sess_str,
        "--signal",
        "KA RI",
        "--action",
        "give",
        "--object",
        "stone",
        "--audio-range",
        "2400:3200",
        "--json",
    ]);
    //    Event 3: MO LU -> take:water (completes vocabulary: take=MO!)
    run_cli_json(&[
        "first-contact",
        "observe",
        &sess_str,
        "--signal",
        "MO LU",
        "--action",
        "take",
        "--object",
        "water",
        "--audio-range",
        "4000:4800",
        "--json",
    ]);

    // 5. Held-out unseen compositional transfer (MO RI was NEVER observed!) across process restart!
    let held_in = run_cli_json(&[
        "first-contact",
        "interpret",
        &sess_str,
        "--signal",
        "MO RI",
        "--json",
    ]);
    assert_eq!(held_in["outcome"], "confident");
    assert_eq!(held_in["prediction"], "take:stone");

    let held_out = run_cli_json(&[
        "first-contact",
        "compose",
        &sess_str,
        "--action",
        "take",
        "--object",
        "stone",
        "--json",
    ]);
    assert_eq!(held_out["outcome"], "confident");
    assert_eq!(held_out["prediction"], "MO RI");

    // 6. Export CLDF package and ELAN 3.0 XML (.eaf)
    let cldf_dir = dir.join("cldf");
    let elan_file = dir.join("session.eaf");
    let st1 = Command::new(translator_bin())
        .args([
            "first-contact",
            "export",
            &sess_str,
            "--format",
            "cldf",
            "--out",
            &cldf_dir.to_string_lossy(),
        ])
        .status()
        .expect("cldf");
    assert!(st1.success());
    assert!(cldf_dir.join("examples.csv").exists());
    assert!(cldf_dir.join("cldf-metadata.json").exists());

    let st2 = Command::new(translator_bin())
        .args([
            "first-contact",
            "export",
            &sess_str,
            "--format",
            "elan",
            "--out",
            &elan_file.to_string_lossy(),
        ])
        .status()
        .expect("elan");
    assert!(st2.success());
    let eaf = fs::read_to_string(&elan_file).expect("read eaf");
    assert!(eaf.contains("TIME_SLOT_ID=\"ts1\" TIME_VALUE=\"1000\""));
    assert!(eaf.contains("KA LU"));
    assert!(
        eaf.contains(
            r#"xsi:noNamespaceSchemaLocation="https://www.mpi.nl/tools/elan/EAFv3.0.xsd""#
        )
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn contrast_bayesian_reports_eig_detects_outside_rules_and_rejects_tolerate() {
    let dir = std::env::temp_dir().join(format!("ut-fc-bayes-e2e-{}", ut_core::JobId::new()));
    fs::create_dir_all(&dir).expect("mkdir");

    // 1. Built-in example with --bayesian --json
    let out = Command::new(translator_bin())
        .args(["first-contact", "contrast", "--bayesian", "--json"])
        .output()
        .expect("run bayesian example");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).expect("parse json");
    assert_eq!(v["status"], "ambiguous");
    assert!(
        v["outside_rules_prob"].as_f64().expect("outside prob") < 0.5,
        "{v}"
    );
    assert!(v["next"]["eig_bits"].as_f64().expect("eig") > 0.0, "{v}");

    // 2. Outside-known-rules study from file
    let study_path = dir.join("even_study.json");
    let study = serde_json::json!({
        "partner": "A",
        "marker": "-ta",
        "observations": [
            {"partner": "A", "scene": {"objects": 1, "actors": 1, "trips": 1}, "reply": "plain"},
            {"partner": "A", "scene": {"objects": 2, "actors": 1, "trips": 1}, "reply": "marked"},
            {"partner": "A", "scene": {"objects": 3, "actors": 1, "trips": 1}, "reply": "plain"},
            {"partner": "A", "scene": {"objects": 4, "actors": 1, "trips": 1}, "reply": "marked"},
            {"partner": "A", "scene": {"objects": 3, "actors": 2, "trips": 2}, "reply": "plain"},
            {"partner": "A", "scene": {"objects": 4, "actors": 2, "trips": 2}, "reply": "marked"}
        ],
        "predict": {"objects": 2, "actors": 2, "trips": 2}
    });
    fs::write(&study_path, serde_json::to_vec(&study).expect("json")).expect("write");
    let out_file = Command::new(translator_bin())
        .args([
            "first-contact",
            "contrast",
            &study_path.to_string_lossy(),
            "--bayesian",
            "--json",
        ])
        .output()
        .expect("run bayesian file");
    assert!(
        out_file.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out_file.stdout),
        String::from_utf8_lossy(&out_file.stderr)
    );
    let vf: serde_json::Value = serde_json::from_slice(&out_file.stdout).expect("parse file json");
    assert_eq!(vf["outcome"], "outside_known_rules");
    assert!(
        vf["outside_rules_prob"].as_f64().expect("outside prob") >= 0.50,
        "{vf}"
    );

    // 3. Reject --tolerate combined with --bayesian
    let conflict = Command::new(translator_bin())
        .args(["first-contact", "contrast", "--tolerate", "1", "--bayesian"])
        .output()
        .expect("run conflict flags");
    assert!(!conflict.status.success());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn first_contact_heldout_bench_rotates_splits_verifies_controls_and_rejects_bad_flags() {
    let v = run_cli_json(&[
        "first-contact",
        "heldout-bench",
        "--seeds",
        "16",
        "--budget",
        "6",
        "--folds",
        "4",
        "--json",
    ]);
    assert_eq!(v["all_passed"], true, "{v}");
    assert!(
        v["rotated_splits"]["distinct_splits"]
            .as_u64()
            .expect("distinct_splits")
            >= 14
    );
    assert_eq!(
        v["cross_fold"]["fold_partition_disjoint_and_complete"],
        true
    );
    assert_eq!(v["cross_fold"]["total_unique_pairs_covered"], 24);
    assert_eq!(v["cross_fold"]["wrong_confident_count"], 0);
    assert_eq!(
        v["correction_isolation"]["post_correction_wrong_confident"],
        0
    );
    assert_eq!(v["correction_isolation"]["superseded_links_intact"], true);
    assert_eq!(
        v["correction_isolation"]["selective_commitment_retirement_ok"],
        true
    );
    assert_eq!(v["correction_isolation"]["save_reopen_identical"], true);
    assert_eq!(v["negative_controls"]["all_passed"], true);
    assert_eq!(v["negative_controls"]["hidden_object_zero_guesses"], true);
    assert_eq!(v["negative_controls"]["hidden_action_zero_guesses"], true);
    assert_eq!(v["negative_controls"]["planted_corruption_detected"], true);
    assert_eq!(
        v["negative_controls"]["robust_consensus_wrong_confident_under_corruption"],
        0
    );
    assert_eq!(v["negative_controls"]["shuffled_signal_control_safe"], true);
    assert_eq!(
        v["negative_controls"]["leakage_and_unteachable_splits_rejected"],
        true
    );
    assert_eq!(v["negative_controls"]["cross_partner_isolation_ok"], true);

    let text = Command::new(translator_bin())
        .args([
            "first-contact",
            "heldout-bench",
            "--seeds=8",
            "--budget=6",
            "--folds=4",
        ])
        .output()
        .expect("run text heldout-bench");
    assert!(text.status.success());
    let stdout = String::from_utf8_lossy(&text.stdout);
    assert!(stdout.contains("First Contact Held-Out Rotation & Verification"));
    assert!(stdout.contains("all_passed=true"));

    for bad in [
        &["first-contact", "heldout-bench", "--seeds", "0"][..],
        &["first-contact", "heldout-bench", "--budget", "99"][..],
        &["first-contact", "heldout-bench", "--folds", "1"][..],
        &["first-contact", "heldout-bench", "--bogus"][..],
    ] {
        let out = Command::new(translator_bin())
            .args(bad)
            .output()
            .expect("run invalid heldout-bench");
        assert_eq!(
            out.status.code(),
            Some(2),
            "expected usage exit 2 for {bad:?}"
        );
    }
}
