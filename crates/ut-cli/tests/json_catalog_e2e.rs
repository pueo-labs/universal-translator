use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

use serde_json::Value;
use ut_core::{JobId, sha256_file};
use ut_formats::{CatalogContextMap, verify_json_catalog_output};

fn translator_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_translator"))
}

fn run_raw(args: &[&str]) -> Output {
    Command::new(translator_bin())
        .args(args)
        .output()
        .expect("run translator")
}

fn run_json(args: &[&str]) -> Value {
    let out = run_raw(args);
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

fn temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ut-json-catalog-{label}-{}", JobId::new()));
    fs::create_dir_all(&dir).expect("mkdir");
    dir
}

#[test]
fn arbitrary_json_is_refused_by_default_and_opt_in_mode_translates_issue_63_catalog() {
    let dir = temp_dir("optin");
    let db = dir.join("catalog.utdb");
    let db_s = db.to_str().expect("db");

    let messages = dir.join("messages.json");
    let raw_source = r#"{"goal.start":"Start goal","save.changed":"Save changed. Review before continuing.","goal.level":"Target level: {level}"}"#;
    fs::write(&messages, raw_source).expect("write messages.json");
    let orig_sha = sha256_file(&messages).expect("sha");

    let ja_out = dir.join("ja.json");
    let msg_s = messages.to_str().expect("msg");
    let out_s = ja_out.to_str().expect("out");

    // 1. Default translate WITHOUT --format json-catalog MUST refuse with UNSUPPORTED_FORMAT.
    let refused_tx = run_raw(&[
        "translate",
        msg_s,
        "--from",
        "en",
        "--to",
        "ja",
        "--backend",
        "fake",
        "--db",
        db_s,
        "--out",
        out_s,
        "--json",
    ]);
    assert_eq!(refused_tx.status.code(), Some(4));
    let stdout_tx = String::from_utf8_lossy(&refused_tx.stdout);
    assert!(
        stdout_tx.contains("UNSUPPORTED_FORMAT"),
        "expected UNSUPPORTED_FORMAT in stdout: {stdout_tx}"
    );
    assert!(!ja_out.exists(), "refused translate must not write output");

    // 2. Default inspect WITHOUT --format json-catalog MUST also refuse with UNSUPPORTED_FORMAT.
    let refused_ins = run_raw(&["inspect", msg_s, "--json"]);
    assert_eq!(refused_ins.status.code(), Some(4));
    assert!(String::from_utf8_lossy(&refused_ins.stdout).contains("UNSUPPORTED_FORMAT"));

    // 3. Explicit --format json-catalog inspect succeeds and reports 3 translatable segments.
    let inspected = run_json(&["inspect", msg_s, "--format", "json-catalog", "--json"]);
    assert_eq!(inspected["format"], "json_catalog");
    assert_eq!(inspected["supported"], true);
    assert_eq!(inspected["translatable_segments"], 3);

    // 4. Explicit --format json-catalog translate succeeds, writes a new file, preserves source bytes.
    let rec = run_json(&[
        "translate",
        msg_s,
        "--format",
        "json-catalog",
        "--from",
        "en",
        "--to",
        "ja",
        "--backend",
        "fake",
        "--db",
        db_s,
        "--out",
        out_s,
        "--json",
    ]);
    assert_eq!(rec["format"], "json_catalog");
    assert_eq!(rec["status"], "completed");
    assert_eq!(rec["coverage"]["total_segments"], 3);
    assert_eq!(rec["coverage"]["translated"], 3);
    assert_eq!(rec["coverage"]["unchanged"], 0);

    let out_text = fs::read_to_string(&ja_out).expect("read ja.json");
    assert!(!out_text.contains("<x1/>"), "must not leak wire tokens");
    verify_json_catalog_output(raw_source, &out_text, None).expect("output verifies cleanly");
    let parsed: Value = serde_json::from_str(&out_text).expect("valid json");
    assert_eq!(parsed["goal.start"], "[ja] Start goal");
    assert_eq!(
        parsed["save.changed"],
        "[ja] Save changed. Review before continuing."
    );
    assert_eq!(parsed["goal.level"], "[ja] Target level: {level}");

    // Source bytes remained 100% untouched.
    assert_eq!(sha256_file(&messages).expect("sha after"), orig_sha);

    // 5. Writing over the original source path is refused.
    let overwrite_src = run_raw(&[
        "translate",
        msg_s,
        "--format",
        "json-catalog",
        "--from",
        "en",
        "--to",
        "ja",
        "--backend",
        "fake",
        "--db",
        db_s,
        "--out",
        msg_s,
        "--collision",
        "overwrite",
    ]);
    assert!(!overwrite_src.status.success());
    assert_eq!(sha256_file(&messages).expect("sha intact"), orig_sha);

    // 6. Unknown --format value is rejected.
    let bad_fmt = run_raw(&["inspect", msg_s, "--format", "not-a-format"]);
    assert_eq!(bad_fmt.status.code(), Some(2));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn per_key_context_ambiguous_save_terminology_character_budget_and_ja_auto_detect() {
    let dir = temp_dir("context");
    let db = dir.join("ctx.utdb");
    let db_s = db.to_str().expect("db");

    let messages = dir.join("messages.json");
    fs::write(
        &messages,
        r#"{
  "goal.start": "Start goal",
  "save.changed": "Save changed. Review before continuing.",
  "goal.level": "Target level: {level}"
}
"#,
    )
    .expect("write messages");

    let context = dir.join("context.json");
    let ctx_raw = r#"{
  "goal.start": {
    "role": "button",
    "note": "Primary action button to start tracking a goal.",
    "max_chars": 12
  },
  "save.changed": {
    "role": "warning",
    "note": "Another client modified the saved data; warn user to review before continuing, not that changes were saved.",
    "max_chars": 40
  },
  "goal.level": {
    "role": "status",
    "max_chars": 24
  }
}
"#;
    fs::write(&context, ctx_raw).expect("write context");

    // Glossary explicitly guards against the misleading "変更が保存されました" rendering.
    let glossary = dir.join("ui-glossary.csv");
    fs::write(
        &glossary,
        "en,ja,forbidden\nSave changed,保存データが変更されました,変更が保存されました\n",
    )
    .expect("write glossary");

    let msg_s = messages.to_str().expect("msg");
    let ctx_s = context.to_str().expect("ctx");
    let gls_s = glossary.to_str().expect("gls");

    // 1. --context without --format json-catalog is refused.
    let ctx_no_fmt = run_raw(&["inspect", msg_s, "--context", ctx_s]);
    assert_eq!(ctx_no_fmt.status.code(), Some(2));

    // 2. fake:expand exceeds the 12-char button budget and emits OVERFLOW_RISK warning.
    let expand_out = dir.join("expand.json");
    let expand_rec = run_json(&[
        "translate",
        msg_s,
        "--format",
        "json-catalog",
        "--context",
        ctx_s,
        "--from",
        "en",
        "--to",
        "ja",
        "--backend",
        "fake:expand",
        "--db",
        db_s,
        "--out",
        expand_out.to_str().expect("expand out"),
        "--json",
    ]);
    let warn_codes: Vec<&str> = expand_rec["warnings"]
        .as_array()
        .expect("warnings")
        .iter()
        .filter_map(|w| w["code"].as_str())
        .collect();
    assert!(
        warn_codes.contains(&"OVERFLOW_RISK"),
        "expected OVERFLOW_RISK budget warning: {expand_rec}"
    );

    // 3. fake:glossary applies the disambiguated save warning terminology cleanly.
    let ja_out = dir.join("ja-glossary.json");
    let rec = run_json(&[
        "translate",
        msg_s,
        "--format",
        "json-catalog",
        "--context",
        ctx_s,
        "--glossary",
        gls_s,
        "--from",
        "en",
        "--to",
        "ja",
        "--backend",
        "fake:glossary",
        "--db",
        db_s,
        "--out",
        ja_out.to_str().expect("ja out"),
        "--json",
    ]);
    let ja_text = fs::read_to_string(&ja_out).expect("read ja");
    let ja_parsed: Value = serde_json::from_str(&ja_text).expect("parse ja");
    let save_ja = ja_parsed["save.changed"].as_str().expect("save.changed");
    assert!(
        save_ja.contains("保存データが変更されました"),
        "expected disambiguated save warning term, got: {save_ja}"
    );
    assert!(
        !save_ja.contains("変更が保存されました"),
        "must not emit misleading 'changes were saved' phrasing: {save_ja}"
    );

    // 4. Review rows expose stable RFC 6901 key paths, UI roles, and character budgets.
    let doc_rev_id = format!("rev:{}", rec["job_id"].as_str().expect("job_id"));
    let rows = run_json(&["review", "list", &doc_rev_id, "--db", db_s, "--json"]);
    let arr = rows.as_array().expect("rows");
    assert_eq!(arr.len(), 3);
    assert_eq!(arr[0]["seg_id"], "/goal.start");
    assert_eq!(
        arr[0]["locator_display"],
        "/goal.start [button, max 12 chars]"
    );
    assert_eq!(arr[1]["seg_id"], "/save.changed");
    assert_eq!(
        arr[1]["locator_display"],
        "/save.changed [warning, max 40 chars]"
    );
    assert_eq!(arr[2]["seg_id"], "/goal.level");
    assert_eq!(
        arr[2]["locator_display"],
        "/goal.level [status, max 24 chars]"
    );
    assert_eq!(arr[2]["source_plain"], "Target level: {level}");
    assert_eq!(arr[2]["target_plain"], "[ja] Target level: {level}");

    // 5. Approve realistic Japanese labels and export a clean catalog with zero warnings.
    run_json(&[
        "review",
        "approve",
        &doc_rev_id,
        "/goal.start",
        "--text",
        "目標を開始",
        "--db",
        db_s,
        "--json",
    ]);
    run_json(&[
        "review",
        "approve",
        &doc_rev_id,
        "/save.changed",
        "--text",
        "保存データが変更されました。続行前に確認してください。",
        "--db",
        db_s,
        "--json",
    ]);
    run_json(&[
        "review",
        "approve",
        &doc_rev_id,
        "/goal.level",
        "--text",
        "目標レベル: {level}",
        "--db",
        db_s,
        "--json",
    ]);
    let reviewed_ja = dir.join("ja-reviewed.json");
    let exp = run_json(&[
        "review",
        "export-doc",
        &doc_rev_id,
        "--out",
        reviewed_ja.to_str().expect("reviewed"),
        "--db",
        db_s,
        "--json",
    ]);
    assert_eq!(exp["status"], "completed");
    assert_eq!(exp["warnings"].as_array().expect("w").len(), 0);

    // 6. Auto-detect Japanese source language from a Japanese catalog with English keys.
    let en_back = dir.join("en-back.json");
    let back_rec = run_json(&[
        "translate",
        reviewed_ja.to_str().expect("reviewed"),
        "--format",
        "json-catalog",
        "--from",
        "auto",
        "--to",
        "en",
        "--backend",
        "fake",
        "--db",
        db_s,
        "--out",
        en_back.to_str().expect("en back"),
        "--json",
    ]);
    assert_eq!(back_rec["source_lang"], "ja");
    let back_parsed: Value =
        serde_json::from_str(&fs::read_to_string(&en_back).expect("read back")).expect("json");
    assert_eq!(back_parsed["goal.level"], "[en] 目標レベル: {level}");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn nested_keys_escapes_unicode_empty_unrelated_and_all_placeholders_roundtrip() {
    let dir = temp_dir("nested");
    let db = dir.join("nested.utdb");
    let db_s = db.to_str().expect("db");

    let catalog = dir.join("nested.json");
    let raw = "{\n  \"goal.start\": \"Flat start\",\n  \"goal\": {\n    \"start\": \"Nested start\",\n    \"rich\": \"Press <b>Start</b> for {{user.name}} (%{count} / %1$s / $1 / $APP$)\\nLine 2\\t\\\"ok\\\"\",\n    \"icu\": \"{count, plural, one {# file in {dir}} other {# files in {dir}}}\"\n  },\n  \"画面\": {\n    \"保存\": \"保存データ \\uD83D\\uDE80\",\n    \"a\\/b\": \"Slash key\"\n  },\n  \"brand\": \"Universal Translator\",\n  \"empty\": \"\",\n  \"spaces\": \"   \",\n  \"schema_version\": 2,\n  \"ratio\": 1.5e-2,\n  \"enabled\": false,\n  \"nothing\": null,\n  \"locales\": [\"en\", \"ja\"]\n}\n";
    fs::write(&catalog, raw).expect("write nested.json");

    let ctx_path = dir.join("nested-ctx.json");
    let ctx_raw = r#"{
  "/brand": { "translatable": false },
  "/goal/start": { "role": "button", "max_chars": 32 },
  "/画面/保存": { "role": "status" }
}"#;
    fs::write(&ctx_path, ctx_raw).expect("write ctx");

    let out_path = dir.join("nested-ja.json");
    let rec = run_json(&[
        "translate",
        catalog.to_str().expect("in"),
        "--format",
        "json-catalog",
        "--context",
        ctx_path.to_str().expect("ctx"),
        "--from",
        "en",
        "--to",
        "ja",
        "--backend",
        "fake",
        "--db",
        db_s,
        "--out",
        out_path.to_str().expect("out"),
        "--json",
    ]);
    assert_eq!(rec["status"], "completed");
    assert_eq!(rec["coverage"]["translated"], 6);
    // 5 unrelated values (schema_version, ratio, enabled, nothing, locales) + 2 empty/ws + 1 non-translatable = 8 skipped
    assert_eq!(rec["coverage"]["skipped"], 8);

    let out_text = fs::read_to_string(&out_path).expect("read out");
    let ctx_map = CatalogContextMap::from_json_str(ctx_raw).expect("ctx map");
    verify_json_catalog_output(raw, &out_text, Some(&ctx_map)).expect("strict verify");

    // Exact source bytes preserved for untouched keys/values/escapes/numbers/arrays.
    assert!(out_text.contains("\"brand\": \"Universal Translator\""));
    assert!(out_text.contains("\"empty\": \"\""));
    assert!(out_text.contains("\"spaces\": \"   \""));
    assert!(out_text.contains("\"schema_version\": 2"));
    assert!(out_text.contains("\"ratio\": 1.5e-2"));
    assert!(out_text.contains("\"enabled\": false"));
    assert!(out_text.contains("\"nothing\": null"));
    assert!(out_text.contains("\"locales\": [\"en\", \"ja\"]"));
    assert!(out_text.contains("\"a\\/b\":"));

    let parsed: Value = serde_json::from_str(&out_text).expect("valid json");
    assert_eq!(parsed["goal.start"], "[ja] Flat start");
    assert_eq!(parsed["goal"]["start"], "[ja] Nested start");
    assert_eq!(
        parsed["goal"]["rich"],
        "[ja] Press <b>Start</b> for {{user.name}} (%{count} / %1$s / $1 / $APP$)\nLine 2\t\"ok\""
    );
    assert_eq!(parsed["画面"]["保存"], "[ja] 保存データ \u{1F680}");
    assert_eq!(parsed["画面"]["a/b"], "[ja] Slash key");
    let icu = parsed["goal"]["icu"].as_str().expect("icu");
    assert!(icu.contains("{count, plural,"));
    assert!(icu.contains("# file in {dir}"));
    assert!(icu.contains("# files in {dir}"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn refuses_duplicate_keys_placeholder_drift_and_invalid_json_while_repairing_on_retry() {
    let dir = temp_dir("refusals");
    let db = dir.join("refusals.utdb");
    let db_s = db.to_str().expect("db");

    // 1. Duplicate keys in catalog -> refused, no output written.
    let dup = dir.join("dup.json");
    let dup_out = dir.join("dup-out.json");
    fs::write(&dup, r#"{"a":"One","a":"Two"}"#).expect("write dup");
    let dup_res = run_raw(&[
        "translate",
        dup.to_str().expect("dup"),
        "--format",
        "json-catalog",
        "--from",
        "en",
        "--to",
        "ja",
        "--backend",
        "fake",
        "--db",
        db_s,
        "--out",
        dup_out.to_str().expect("out"),
    ]);
    assert_eq!(dup_res.status.code(), Some(4));
    assert!(String::from_utf8_lossy(&dup_res.stderr).contains("DUPLICATE_JSON_KEY"));
    assert!(!dup_out.exists());

    // 2. Non-object root JSON -> refused.
    let arr = dir.join("arr.json");
    fs::write(&arr, r#"["Start","Stop"]"#).expect("write arr");
    let arr_res = run_raw(&[
        "inspect",
        arr.to_str().expect("arr"),
        "--format",
        "json-catalog",
    ]);
    assert_eq!(arr_res.status.code(), Some(4));
    assert!(String::from_utf8_lossy(&arr_res.stderr).contains("INVALID_JSON_CATALOG"));

    // 3. Placeholder drift (`fake:polish-drift` mutates `<x1/>` -> `<x9/>`) -> hard refusal, no output!
    let ph = dir.join("ph.json");
    let ph_drift_out = dir.join("ph-drift.json");
    fs::write(&ph, r#"{"goal.level":"Target level: {level}"}"#).expect("write ph");
    let drift_res = run_raw(&[
        "translate",
        ph.to_str().expect("ph"),
        "--format",
        "json-catalog",
        "--from",
        "en",
        "--to",
        "ja",
        "--backend",
        "fake:polish-drift",
        "--db",
        db_s,
        "--out",
        ph_drift_out.to_str().expect("out"),
    ]);
    assert_eq!(
        drift_res.status.code(),
        Some(6),
        "placeholder drift must trip QA gate (exit 6): stderr={}",
        String::from_utf8_lossy(&drift_res.stderr)
    );
    assert!(String::from_utf8_lossy(&drift_res.stderr).contains("PLACEHOLDER_DRIFT"));
    assert!(
        !ph_drift_out.exists(),
        "must not write corrupt catalog on drift"
    );

    // 4. Bounded self-repair (`fake:repair-on-retry`) fixes initial drift and writes clean output.
    let ph_repaired_out = dir.join("ph-repaired.json");
    let repaired_rec = run_json(&[
        "translate",
        ph.to_str().expect("ph"),
        "--format",
        "json-catalog",
        "--from",
        "en",
        "--to",
        "ja",
        "--backend",
        "fake:repair-on-retry",
        "--db",
        db_s,
        "--out",
        ph_repaired_out.to_str().expect("out"),
        "--json",
    ]);
    assert_eq!(repaired_rec["status"], "completed");
    let rep_val: Value =
        serde_json::from_str(&fs::read_to_string(&ph_repaired_out).expect("read")).expect("json");
    assert_eq!(rep_val["goal.level"], "[ja:repaired] Target level: {level}");

    // 5. Review approval dropping or renaming a placeholder is refused.
    let rev_id = format!("rev:{}", repaired_rec["job_id"].as_str().expect("job_id"));
    let bad_approve = run_raw(&[
        "review",
        "approve",
        &rev_id,
        "/goal.level",
        "--text",
        "目標レベル: {lvl}",
        "--db",
        db_s,
    ]);
    assert_eq!(bad_approve.status.code(), Some(2));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn changed_only_review_incremental_revision_and_reviewed_export() {
    let dir = temp_dir("changed-only");
    let db = dir.join("rev.utdb");
    let db_s = db.to_str().expect("db");

    let v1 = dir.join("messages-v1.json");
    let v2 = dir.join("messages-v2.json");
    let ctx = dir.join("context.json");
    fs::write(
        &v1,
        "{\n  \"goal.start\": \"Start goal\",\n  \"save.changed\": \"Save changed. Review before continuing.\",\n  \"goal.level\": \"Target level: {level}\"\n}\n",
    )
    .expect("write v1");
    fs::write(
        &v2,
        "{\n  \"goal.start\": \"Start goal\",\n  \"save.changed\": \"Saved data changed externally. Review before continuing.\",\n  \"goal.level\": \"Target level: {level}\",\n  \"goal.reset\": \"Reset goal\"\n}\n",
    )
    .expect("write v2");
    fs::write(
        &ctx,
        r#"{
  "goal.start": {"role": "button", "max_chars": 16},
  "save.changed": {"role": "warning", "max_chars": 48},
  "goal.level": {"role": "status", "max_chars": 24},
  "goal.reset": {"role": "button", "max_chars": 16}
}"#,
    )
    .expect("write ctx");

    let v1_s = v1.to_str().expect("v1");
    let v2_s = v2.to_str().expect("v2");
    let ctx_s = ctx.to_str().expect("ctx");

    // 1. Translate v1 and approve all 3 entries.
    let ja_v1 = dir.join("ja-v1.json");
    let r1 = run_json(&[
        "translate",
        v1_s,
        "--format",
        "json-catalog",
        "--context",
        ctx_s,
        "--from",
        "en",
        "--to",
        "ja",
        "--backend",
        "fake",
        "--project",
        "ui-app",
        "--db",
        db_s,
        "--out",
        ja_v1.to_str().expect("ja_v1"),
        "--json",
    ]);
    let rev1 = format!("rev:{}", r1["job_id"].as_str().expect("job1"));

    // Before approval, all 3 entries show up under --changed-only.
    let pending_v1 = run_json(&[
        "review",
        "list",
        &rev1,
        "--changed-only",
        "--db",
        db_s,
        "--json",
    ]);
    assert_eq!(pending_v1.as_array().expect("rows").len(), 3);

    for (key, text) in [
        ("/goal.start", "目標を開始"),
        (
            "/save.changed",
            "保存データが変更されました。続行前に確認してください。",
        ),
        ("/goal.level", "目標レベル: {level}"),
    ] {
        run_json(&[
            "review", "approve", &rev1, key, "--text", text, "--db", db_s, "--json",
        ]);
    }
    let after_approve_v1 = run_json(&[
        "review",
        "list",
        &rev1,
        "--changed-only",
        "--db",
        db_s,
        "--json",
    ]);
    assert_eq!(after_approve_v1.as_array().expect("empty").len(), 0);

    // 2. Dry-run `review align` and `review impact` against v2 show 2 locked + 2 reopened.
    let aligned = run_json(&[
        "review",
        "align",
        v1_s,
        v2_s,
        "--format",
        "json-catalog",
        "--context",
        ctx_s,
        "--from",
        "en",
        "--to",
        "ja",
        "--json",
    ]);
    assert_eq!(aligned["locked_reused"], 2);
    assert_eq!(aligned["reopened_count"], 2);

    let impact = run_json(&[
        "review", "impact", &rev1, "--file", v2_s, "--db", db_s, "--json",
    ]);
    assert_eq!(impact["locked_reused"], 2);
    assert_eq!(impact["reopened_count"], 2);

    // 3. Translate v2 with `--revise-from rev1`: unchanged approved keys stay locked!
    let ja_v2 = dir.join("ja-v2.json");
    let r2 = run_json(&[
        "translate",
        v2_s,
        "--format",
        "json-catalog",
        "--context",
        ctx_s,
        "--from",
        "en",
        "--to",
        "ja",
        "--backend",
        "fake",
        "--project",
        "ui-app",
        "--revise-from",
        &rev1,
        "--db",
        db_s,
        "--out",
        ja_v2.to_str().expect("ja_v2"),
        "--json",
    ]);
    assert_eq!(r2["coverage"]["total_segments"], 4);
    assert_eq!(r2["coverage"]["reused_ice"], 2);
    let ja_v2_val: Value =
        serde_json::from_str(&fs::read_to_string(&ja_v2).expect("read v2")).expect("json");
    assert_eq!(ja_v2_val["goal.start"], "目標を開始");
    assert_eq!(ja_v2_val["goal.level"], "目標レベル: {level}");

    // 4. `review list --changed-only` shows ONLY `/save.changed` and `/goal.reset`!
    let rev2 = format!("rev:{}", r2["job_id"].as_str().expect("job2"));
    let changed = run_json(&[
        "review",
        "list",
        &rev2,
        "--changed-only",
        "--db",
        db_s,
        "--json",
    ]);
    let changed_ids: Vec<&str> = changed
        .as_array()
        .expect("changed rows")
        .iter()
        .filter_map(|r| r["seg_id"].as_str())
        .collect();
    assert_eq!(changed_ids, vec!["/save.changed", "/goal.reset"]);

    // 5. Approve ONLY the 2 changed entries and export a brand-new reviewed v2 JSON file.
    run_json(&[
        "review",
        "approve",
        &rev2,
        "/save.changed",
        "--text",
        "外部で保存データが変更されました。続行前に確認してください。",
        "--db",
        db_s,
        "--json",
    ]);
    run_json(&[
        "review",
        "approve",
        &rev2,
        "/goal.reset",
        "--text",
        "目標をリセット",
        "--db",
        db_s,
        "--json",
    ]);
    let remaining = run_json(&[
        "review",
        "list",
        &rev2,
        "--changed-only",
        "--db",
        db_s,
        "--json",
    ]);
    assert_eq!(remaining.as_array().expect("done").len(), 0);

    let ja_v2_final = dir.join("ja-v2-reviewed.json");
    let exp = run_json(&[
        "review",
        "export-doc",
        &rev2,
        "--out",
        ja_v2_final.to_str().expect("final"),
        "--db",
        db_s,
        "--json",
    ]);
    assert_eq!(exp["status"], "completed");
    let final_raw = fs::read_to_string(&ja_v2_final).expect("read final");
    let final_val: Value = serde_json::from_str(&final_raw).expect("parse final");
    assert_eq!(final_val["goal.start"], "目標を開始");
    assert_eq!(
        final_val["save.changed"],
        "外部で保存データが変更されました。続行前に確認してください。"
    );
    assert_eq!(final_val["goal.level"], "目標レベル: {level}");
    assert_eq!(final_val["goal.reset"], "目標をリセット");

    let _ = fs::remove_dir_all(&dir);
}
