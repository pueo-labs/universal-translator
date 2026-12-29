use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use ut_core::sha256_file;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_translator")
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .to_path_buf()
}

fn run_json(args: &[&str]) -> serde_json::Value {
    let out = Command::new(bin())
        .args(args)
        .output()
        .expect("run translator CLI");
    assert!(
        out.status.success(),
        "translator {:?} failed:\nstdout: {}\nstderr: {}",
        args,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("valid JSON output")
}

#[test]
fn craftsman_short_film_utset_validates_cleanly_and_preserves_office_lights_compat() {
    let root = repo_root();
    let craftsman = root.join("docs/examples/craftsman-year-end.utset");
    let craftsman_str = craftsman.to_str().expect("utf8 path");
    let report = run_json(&["comedy", "check", craftsman_str, "--json"]);

    assert_eq!(report["beats_count"].as_u64(), Some(10));
    assert_eq!(report["brief_guard"]["passed"].as_bool(), Some(true));
    let sb = &report["storyboard_report"];
    assert_eq!(sb["passed"].as_bool(), Some(true), "warnings: {sb}");
    assert_eq!(sb["within_duration_range"].as_bool(), Some(true));
    assert!(
        sb["webvtt"]
            .as_str()
            .is_some_and(|v| v.starts_with("WEBVTT")),
        "missing WebVTT output"
    );
    assert_eq!(
        sb["qualification_boundaries"]["automated_offline_checks_only"].as_bool(),
        Some(true)
    );
    assert_eq!(
        sb["qualification_boundaries"]["native_japanese_reviewer_verified"].as_bool(),
        Some(false)
    );
    assert_eq!(
        sb["qualification_boundaries"]["live_audio_voice_rendered"].as_bool(),
        Some(false)
    );

    // Existing non-storyboard .utset fixture remains backward-compatible without storyboard_report.
    let office = root.join("docs/examples/office-lights.utset");
    let office_report = run_json(&[
        "comedy",
        "check",
        office.to_str().expect("utf8 path"),
        "--json",
    ]);
    assert_eq!(office_report["beats_count"].as_u64(), Some(4));
    assert!(office_report.get("storyboard_report").is_none());
}

#[test]
fn targeted_single_beat_repair_is_nondestructive_and_catches_wholesale_rewrite() {
    let root = repo_root();
    let craftsman = root.join("docs/examples/craftsman-year-end.utset");
    let orig_sha = sha256_file(&craftsman).expect("orig sha");

    let tmp_dir = std::env::temp_dir().join(format!("ut-short-film-e2e-{}", ut_core::JobId::new()));
    fs::create_dir_all(&tmp_dir).expect("mkdir");
    let repaired_utset = tmp_dir.join("craftsman-repaired.utset");
    let repaired_vtt = tmp_dir.join("craftsman-repaired.vtt");

    let repair_json = run_json(&[
        "comedy",
        "repair",
        craftsman.to_str().expect("utf8"),
        "--beat-id",
        "beat-10",
        "--text",
        "[600] おかげさまで、今年も穏やかに過ごせました。皆さん、どうぞよいお年を。",
        "--out",
        repaired_utset.to_str().expect("utf8"),
        "--vtt-out",
        repaired_vtt.to_str().expect("utf8"),
        "--json",
    ]);

    // Original file is never mutated.
    assert_eq!(sha256_file(&craftsman).expect("after sha"), orig_sha);

    let rr = &repair_json["repair_report"];
    assert_eq!(rr["passed"].as_bool(), Some(true), "repair report: {rr}");
    assert_eq!(rr["target_beat_id"].as_str(), Some("beat-10"));
    assert_eq!(rr["untouched_beats_preserved"].as_u64(), Some(9));
    assert_eq!(rr["untouched_digests_identical"].as_bool(), Some(true));
    assert_eq!(rr["earlier_vtt_cues_byte_identical"].as_bool(), Some(true));
    assert_eq!(rr["voice_continuity_preserved"].as_bool(), Some(true));
    assert_eq!(rr["stale_captions_remaining"].as_bool(), Some(false));
    assert_eq!(rr["reusable_audio_beats"].as_u64(), Some(9));
    assert_eq!(rr["rerender_audio_beats"].as_u64(), Some(1));
    assert!(repaired_utset.is_file());
    assert!(repaired_vtt.is_file());

    // `comedy diff` between original and single-beat repaired file confirms continuity.
    let diff_ok = run_json(&[
        "comedy",
        "diff",
        craftsman.to_str().expect("utf8"),
        repaired_utset.to_str().expect("utf8"),
        "--json",
    ]);
    assert_eq!(diff_ok["reusable_audio_beats"].as_u64(), Some(9));
    assert_eq!(diff_ok["rerender_audio_beats"].as_u64(), Some(1));
    assert_eq!(
        diff_ok["storyboard_repair"]["passed"].as_bool(),
        Some(true),
        "diff_ok: {diff_ok}"
    );

    // Negative control: unguarded wholesale rewrite mutating an untouched beat is flagged!
    let mut wholesale: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&repaired_utset).expect("read repaired"))
            .expect("json");
    wholesale["storyboard"]["beats"][0]["target_ja_line"] =
        serde_json::Value::String("今年もまあ普通の年でした。".into());
    let script_lines: Vec<String> = wholesale["storyboard"]["beats"]
        .as_array()
        .expect("beats")
        .iter()
        .map(|b| b["target_ja_line"].as_str().expect("line").to_string())
        .collect();
    wholesale["script"] = serde_json::Value::String(script_lines.join("\n"));
    let wholesale_path = tmp_dir.join("craftsman-wholesale.utset");
    fs::write(
        &wholesale_path,
        serde_json::to_string_pretty(&wholesale).expect("serialize"),
    )
    .expect("write wholesale");

    let diff_bad = run_json(&[
        "comedy",
        "diff",
        craftsman.to_str().expect("utf8"),
        wholesale_path.to_str().expect("utf8"),
        "--json",
    ]);
    assert_eq!(
        diff_bad["storyboard_repair"]["passed"].as_bool(),
        Some(false)
    );
    assert_eq!(
        diff_bad["storyboard_repair"]["untouched_digests_identical"].as_bool(),
        Some(false)
    );
    assert!(
        diff_bad["storyboard_repair"]["warnings"]
            .as_array()
            .expect("warnings")
            .iter()
            .any(|w| w["code"].as_str() == Some("REPAIR_UNTOUCHED_BEAT_MUTATED"))
    );

    let _ = fs::remove_dir_all(&tmp_dir);
}

#[test]
fn planted_negative_controls_catch_timing_effort_slogan_boast_and_gloss_leaks() {
    let root = repo_root();
    let craftsman = root.join("docs/examples/craftsman-year-end.utset");
    let base: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&craftsman).expect("read")).expect("json");

    let tmp_dir = std::env::temp_dir().join(format!("ut-short-film-neg-{}", ut_core::JobId::new()));
    fs::create_dir_all(&tmp_dir).expect("mkdir");

    type Mutator = fn(&mut serde_json::Value);
    let cases: [(&str, Mutator, &str); 5] = [
        (
            "premature_reveal",
            |v| {
                v["storyboard"]["beats"][2]["cue_window_ms"] = serde_json::json!([11250, 17400]);
            },
            "PREMATURE_PUNCHLINE_REVEAL",
        ),
        (
            "effort_implication",
            |v| {
                v["storyboard"]["beats"][2]["target_ja_line"] =
                    serde_json::json!("[700] 今年はパンをもっと頑張りました。");
            },
            "UNINTENDED_EFFORT_IMPLICATION",
        ),
        (
            "literal_gym_slogan",
            |v| {
                v["storyboard"]["beats"][9]["target_ja_line"] =
                    serde_json::json!("[600] おかげさまで痛みなくして得るものなし。よいお年を。");
            },
            "LITERAL_SLOGAN_MISMATCH",
        ),
        (
            "broken_deadpan_boast",
            |v| {
                v["storyboard"]["beats"][2]["target_ja_line"] =
                    serde_json::json!("[700] 世界一のパンですごいでしょ。");
            },
            "DEADPAN_CONTRAST_BROKEN_BOAST",
        ),
        (
            "offstage_gloss_leak",
            |v| {
                v["storyboard"]["beats"][0]["target_ja_line"] = serde_json::json!(
                    "Looking back, this year was truly an ordinary year. 今年も普通の一年でした。"
                );
            },
            "OFFSTAGE_GLOSS_LEAK",
        ),
    ];

    for (name, mutate, expected_code) in cases {
        let mut mutated = base.clone();
        mutate(&mut mutated);
        let script_lines: Vec<String> = mutated["storyboard"]["beats"]
            .as_array()
            .expect("beats")
            .iter()
            .map(|b| b["target_ja_line"].as_str().expect("line").to_string())
            .collect();
        mutated["script"] = serde_json::Value::String(script_lines.join("\n"));
        let path = tmp_dir.join(format!("{name}.utset"));
        fs::write(
            &path,
            serde_json::to_string_pretty(&mutated).expect("serialize"),
        )
        .expect("write");
        let rep = run_json(&["comedy", "check", path.to_str().expect("utf8"), "--json"]);
        let sb = &rep["storyboard_report"];
        assert_eq!(
            sb["passed"].as_bool(),
            Some(false),
            "case {name} should fail"
        );
        assert!(
            sb["warnings"]
                .as_array()
                .expect("warnings")
                .iter()
                .any(|w| w["code"].as_str() == Some(expected_code)),
            "case {name} missing {expected_code} in {:?}",
            sb["warnings"]
        );
    }

    let _ = fs::remove_dir_all(&tmp_dir);
}

#[test]
fn eval_short_film_dev_and_heldout_splits_match_frozen_baselines() {
    let root = repo_root();
    for (split, cases_rel, baseline_rel) in [
        (
            "development",
            "docs/eval/short-film-contrasts-dev.json",
            "docs/eval/short-film-contrasts-dev-baseline.json",
        ),
        (
            "heldout",
            "docs/eval/short-film-contrasts-heldout.json",
            "docs/eval/short-film-contrasts-heldout-baseline.json",
        ),
    ] {
        let cases = root.join(cases_rel);
        let baseline = root.join(baseline_rel);
        let payload = run_json(&[
            "eval",
            "short-film",
            "--file",
            cases.to_str().expect("utf8"),
            "--baseline",
            baseline.to_str().expect("utf8"),
            "--json",
        ]);
        let report = &payload["report"];
        assert_eq!(report["split"].as_str(), Some(split));
        assert_eq!(report["total"]["cases"].as_u64(), Some(12));
        assert_eq!(report["total"]["harmful_caught"].as_u64(), Some(12));
        assert_eq!(report["total"]["harmful_missed"].as_u64(), Some(0));
        assert_eq!(report["total"]["good_false_alarms"].as_u64(), Some(0));
        assert_eq!(report["total"]["harmless_false_alarms"].as_u64(), Some(0));
        assert_eq!(
            report["total"]["no_context_caught"].as_u64(),
            report["total"]["no_context_controls"].as_u64()
        );
        assert_eq!(
            report["total"]["swapped_visual_caught"].as_u64(),
            report["total"]["swapped_visual_controls"].as_u64()
        );
        assert_eq!(
            report["total"]["premature_timing_caught"].as_u64(),
            report["total"]["premature_timing_controls"].as_u64()
        );
        assert_eq!(
            payload["baseline_differences"].as_array().map(Vec::len),
            Some(0)
        );
        // Both voiceover and dialogue delivery kinds are evaluated separately.
        assert!(
            report["by_delivery_kind"]["voiceover"]["cases"]
                .as_u64()
                .unwrap_or(0)
                >= 8
        );
        assert!(
            report["by_delivery_kind"]["dialogue"]["cases"]
                .as_u64()
                .unwrap_or(0)
                >= 3
        );
    }
}
