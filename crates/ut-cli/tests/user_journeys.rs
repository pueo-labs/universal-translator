use serde_json::Value;
use std::{fs, path::PathBuf, process::Command};
use ut_core::JobId;

struct Profile(PathBuf);

#[test]
fn specialist_language_check_precedes_model_loading() {
    let p = Profile::new();
    for backend in ["index:q4", "index:q6", "hy-mt3:7b"] {
        let sample = "Tämä on tärkeä kysymys. Tänään lähdemme yhdessä kävelylle.";
        let detected = p.json(&["detect", sample, "--to", "en", "--backend", backend]);
        assert_eq!(detected["lang"], "fi");
        assert_eq!(detected["pair_support"], "prompt_configured");
        let unsupported = p.json(&["detect", sample, "--to", "xx", "--backend", backend]);
        assert_eq!(unsupported["pair_support"], "unsupported");
        let ambiguous = p.json(&["detect", "OK", "--to", "en", "--backend", backend]);
        assert_eq!(ambiguous["pair_support"], "unchecked");
        for (from, to) in [("fi", "xx"), ("xx", "en")] {
            if backend == "hy-mt3:7b" && from == "xx" {
                // The Hy instruction specifies only a target.
                continue;
            }
            let err = p.run(
                &[
                    "text",
                    sample,
                    "--from",
                    from,
                    "--to",
                    to,
                    "--backend",
                    backend,
                    "--json",
                ],
                4,
            );
            assert!(err.contains("UNSUPPORTED_MODEL_PAIR"));
        }
    }
}

impl Profile {
    fn new() -> Self {
        let this = Self(std::env::temp_dir().join(format!("ut journeys {}", JobId::new())));
        fs::create_dir_all(&this.0).expect("create profile");
        this.ok(&["fixtures", "generate", "inputs"]);
        this
    }
    fn run(&self, args: &[&str], code: i32) -> String {
        let result = Command::new(env!("CARGO_BIN_EXE_translator"))
            .current_dir(&self.0)
            .env("UT_DB_PATH", self.0.join("jobs.utdb"))
            .env("UT_MODEL_DIR", self.0.join("packs"))
            // A clean test profile must never hash the operator's model collection.
            .env_remove("UT_INDEX_DIR")
            .env_remove("UT_HY_DIR")
            .env_remove("UT_LLAMA_SERVER")
            .env_remove("UT_VOICE_PYTHON")
            .env_remove("UT_VOICE_MODELS")
            .env("UT_OLLAMA_PORT", "0")
            .args(args)
            .output()
            .expect("launch");
        let text = String::from_utf8(result.stdout).expect("utf8");
        assert_eq!(
            result.status.code(),
            Some(code),
            "{args:?} {text} {}",
            String::from_utf8_lossy(&result.stderr)
        );
        text
    }
    fn ok(&self, args: &[&str]) -> String {
        self.run(args, 0)
    }
    fn json(&self, args: &[&str]) -> Value {
        let mut flags = args.to_vec();
        flags.push("--json");
        let text = self.ok(&flags);
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("{args:?}: {e} {text}"))
    }
    fn jobs(&self) -> Value {
        self.json(&["jobs", "list"])
    }
}
impl Drop for Profile {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
const DECK: &str = "inputs/product-deck.pptx";
const WORD: &str = "inputs/quarterly-plan.docx";

#[test]
fn help_and_ambiguous_deletions_leave_projects_and_packs_intact() {
    let p = Profile::new();
    p.ok(&[
        "translate",
        WORD,
        "--project",
        "demo",
        "--to",
        "de",
        "--out",
        "copy.docx",
    ]);
    p.ok(&["models", "import", "demo", "inputs/glossary.csv"]);
    let jobs = p.jobs();
    let packs = p.json(&["models", "verify"]);
    assert_eq!(jobs.as_array().expect("job list").len(), 1);
    assert_eq!(packs[0]["verified"], true);
    for (group, action) in [("jobs", "purge"), ("models", "remove")] {
        for help in ["-h", "--help"] {
            assert!(p.ok(&[group, action, "demo", help]).contains("USAGE:"));
        }
        p.run(&[group, action, "demo", "--dry-run"], 2);
        p.run(&[group, action, "demo", "extra"], 2);
    }
    p.run(&["models", "remove", "demo", "--version", "1.0.0"], 2);
    p.run(
        &["jobs", "purge", "demo", "--db", "jobs.utdb", "--db=other"],
        2,
    );
    assert!(
        p.ok(&["eval", "quick", "--help"])
            .contains("translator eval quick")
    );
    assert!(
        p.ok(&["text", "--to", "de", "--from", "en", "--", "--help"])
            .contains("--help")
    );
    assert_eq!(p.jobs(), jobs);
    assert_eq!(p.json(&["models", "verify"]), packs);
    // Bare `jobs purge` refuses cleanly (exit 2) without modifying the database.
    p.run(&["jobs", "purge", "--db=jobs.utdb", "demo"], 2);
    p.run(
        &[
            "jobs",
            "purge",
            "--db=jobs.utdb",
            "demo",
            "--preview",
            "--confirm-token",
            "deadbeef",
        ],
        2,
    );
    p.run(
        &["jobs", "purge", "--db=jobs.utdb", "demo", "--confirm-token"],
        2,
    );
    assert_eq!(p.jobs(), jobs);
    let preview = p.json(&["jobs", "purge", "--db=jobs.utdb", "demo", "--preview"]);
    let token = preview["confirm_token"]
        .as_str()
        .expect("confirm_token")
        .to_string();
    p.ok(&[
        "jobs",
        "purge",
        "--db=jobs.utdb",
        "demo",
        "--confirm-token",
        &token,
    ]);
    p.ok(&["models", "remove", "--", "demo"]);
    assert_eq!(p.jobs(), serde_json::json!([]));
    assert_eq!(p.json(&["models", "list"]), serde_json::json!([]));
}

#[test]
fn collision_retries_the_same_bytes_and_retains_the_partial_receipt() {
    let p = Profile::new();
    let src = fs::read(p.0.join(DECK)).expect("deck");
    p.run(
        &[
            "translate",
            DECK,
            "--to",
            "de",
            "--out",
            DECK,
            "--collision",
            "overwrite",
        ],
        2,
    );
    fs::write(p.0.join("copy.pptx"), b"existing document").expect("occupied");
    p.run(
        &[
            "translate",
            DECK,
            "--to",
            "de",
            "--backend",
            "fake:expand",
            "--out",
            "copy.pptx",
            "--receipt",
        ],
        5,
    );
    let jobs = p.jobs();
    let job = &jobs[0];
    let id = job["job_id"].as_str().expect("id");
    assert_eq!(job["state"], "awaiting_output_commit");
    let staged = PathBuf::from(job["staged_path"].as_str().expect("staged"));
    let bytes = fs::read(&staged).expect("pending");
    p.run(&["jobs", "resume", id], 2);
    p.run(&["jobs", "retry-save", id], 5);
    fs::write(&staged, b"incomplete").expect("simulate changed copy");
    assert!(
        p.run(&["jobs", "retry-save", id, "--json"], 4)
            .contains("STAGED_OUTPUT_CHANGED")
    );
    fs::write(&staged, &bytes).expect("restore");
    let result = p.json(&["jobs", "retry-save", id, "--collision", "next-available"]);
    let dest = result["output_path"].as_str().expect("saved path");
    assert_eq!(fs::read(dest).expect("saved"), bytes);
    assert_eq!(
        fs::read(p.0.join("copy.pptx")).expect("other output"),
        b"existing document"
    );
    assert_eq!(fs::read(p.0.join(DECK)).expect("original"), src);
    let receipt: Value =
        serde_json::from_slice(&fs::read(format!("{dest}.ut-receipt.json")).expect("receipt"))
            .expect("json");
    assert_eq!(receipt["job_id"], id);
    assert_eq!(receipt["output_path"], dest);
    assert!(
        receipt["warnings"]
            .as_array()
            .expect("warnings")
            .iter()
            .any(|w| w["code"] == "OVERFLOW_RISK" && w["locator"].is_object())
    );
    assert_eq!(receipt["status"], "partial");
    assert!(p.jobs()[0]["staged_path"].is_null());
    p.run(&["jobs", "retry-save", id], 2);
}

#[test]
fn resume_review_and_export_keep_original_scope_after_another_job() {
    let p = Profile::new();
    p.run(
        &[
            "translate",
            WORD,
            "--to",
            "de",
            "--formality",
            "formal",
            "--backend",
            "fake:crash-after:2",
            "--out",
            "de.docx",
            "--receipt",
        ],
        1,
    );
    let jobs = p.jobs();
    let id = jobs[0]["job_id"].as_str().expect("id");
    let rev = format!("rev:{id}");
    p.ok(&["translate", WORD, "--to", "fr", "--out", "fr.docx"]);
    let source = p.0.join(WORD);
    let original = fs::read(&source).expect("read");
    fs::write(&source, b"edited").expect("edit");
    assert!(
        p.run(&["jobs", "resume", id, "--json"], 4)
            .contains("SOURCE_CHANGED")
    );
    fs::write(&source, &original).expect("restore");
    let receipt = p.json(&["jobs", "resume", id, "--backend", "fake"]);
    assert_eq!(receipt["target_lang"], "de");
    assert!(
        p.jobs()
            .as_array()
            .expect("jobs")
            .iter()
            .any(|j| j["job_id"] == id && j["model_id"] == "fake")
    );
    assert!(p.0.join("de.docx.ut-receipt.json").is_file());
    p.run(&["jobs", "resume", id], 2);
    assert!(p.ok(&["review", "revisions"]).contains(&rev));
    for (project, lang) in [("other", "de"), ("default", "fr")] {
        let err = p.run(
            &[
                "translate",
                WORD,
                "--project",
                project,
                "--to",
                lang,
                "--revise-from",
                &rev,
                "--out",
                "wrong.docx",
                "--json",
            ],
            2,
        );
        assert!(err.contains("same project and language pair"));
    }
    assert!(!p.0.join("wrong.docx").exists());
    let rows = p.json(&["review", "list", &rev]);
    let row = rows
        .as_array()
        .expect("rows")
        .iter()
        .find(|r| r["source_plain"] == r["source_wire"])
        .expect("plain row");
    let seg = row["seg_id"].as_str().expect("segment");
    p.json(&[
        "review",
        "retry",
        &rev,
        seg,
        "--feedback",
        "Use the approved term",
    ]);
    let fresh = p.json(&["review", "list", &rev]);
    let current = fresh
        .as_array()
        .expect("rows")
        .iter()
        .find(|r| r["seg_id"] == seg)
        .expect("journey fixture")["active_rev_id"]
        .as_str()
        .expect("journey fixture");
    p.json(&[
        "review",
        "approve",
        &rev,
        seg,
        "--text",
        "Budgetprüfung",
        "--if-current",
        current,
    ]);
    p.run(
        &[
            "review",
            "approve",
            &rev,
            seg,
            "--text",
            "Old window",
            "--if-current",
            current,
        ],
        2,
    );
    p.run(&["review", "reject-polish", &rev, seg], 2);
    p.run(&["review", "approve", &rev, seg, "--text", "  "], 2);
    p.ok(&["review", "list", &rev]);
    p.ok(&["review", "export-xliff", &rev, "--out", "review.xlf"]);
    let xml = fs::read_to_string(p.0.join("review.xlf")).expect("xliff");
    assert!(xml.contains("Budgetprüfung") && xml.contains("trgLang=\"de\""));
    p.json(&["review", "import-xliff", &rev, "review.xlf"]);
    p.json(&["review", "align", WORD, WORD]);
    p.json(&[
        "review",
        "impact",
        &rev,
        "--file",
        WORD,
        "--glossary",
        "inputs/glossary.csv",
        "--formality",
        "informal",
        "--mark-stale",
    ]);
    p.run(&["review", "export-doc", &rev, "--out", "wrong.pptx"], 2);
    let export = p.json(&["review", "export-doc", &rev, "--out", "edited.docx"]);
    assert!(export["warnings"].is_array(), "{export}");
    assert!(
        p.json(&["inspect", "edited.docx"])["supported"]
            .as_bool()
            .expect("inspect")
    );
    p.run(
        &[
            "review",
            "export-doc",
            &rev,
            "--out",
            WORD,
            "--collision",
            "overwrite",
        ],
        2,
    );
    assert_eq!(fs::read(&source).expect("original"), original);
    fs::write(&source, b"edit").expect("change");
    p.run(&["review", "export-doc", &rev, "--out", "new.docx"], 4);
    assert!(!p.0.join("new.docx").exists());
    p.ok(&["tm", "export", "--out", "review.tmx"]);
    p.json(&["tm", "import", "review.tmx", "--project", "second"]);
    p.json(&["tm", "stats", "--project", "second"]);
    p.run(&["jobs", "purge", "second"], 2);
    let preview = p.json(&["jobs", "purge", "second", "--preview"]);
    let token = preview["confirm_token"]
        .as_str()
        .expect("confirm_token")
        .to_string();
    p.json(&["jobs", "purge", "second", "--confirm-token", &token]);
    assert_eq!(p.jobs().as_array().expect("jobs").len(), 2);
}

#[test]
fn clean_profile_and_offline_controls() {
    let p = Profile::new();
    for command in ["inspect", "translate"] {
        assert!(
            p.ok(&[command, "--help"])
                .contains(&format!("translator {command} <file>"))
        );
    }
    let cases = p.json(&[
        "eval",
        "index-prompt",
        "--file",
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/index-examples.json"
        ),
    ]);
    assert_eq!(cases["cases"].as_array().expect("cases").len(), 7);
    assert_eq!(cases["temperature"], 0);
    assert_eq!(cases["cases"][0]["messages"][0]["role"], "user");
    p.ok(&["--help"]);
    p.json(&["--version"]);
    p.ok(&["doctor", "--verify-models"]);
    p.ok(&["inspect", WORD]);
    p.ok(&["detect", DECK]);
    p.ok(&["detect", "Review the files without uploading them."]);
    p.ok(&["models", "list"]);
    p.run(
        &[
            "text",
            "Read the files",
            "--to",
            "de",
            "--backend",
            "pack:absent",
        ],
        3,
    );
    p.json(&[
        "models",
        "import",
        "demo",
        "inputs/glossary.csv",
        "--pairs",
        "en-de",
        "--min-ram-gb",
        "1",
    ]);
    assert_eq!(p.json(&["models", "verify"])[0]["verified"], true);
    p.ok(&["models", "list"]);
    p.json(&["models", "remove", "demo"]);
    p.ok(&[
        "glossary",
        "convert",
        "inputs/glossary.csv",
        "--format",
        "tbx",
    ]);
    p.json(&["glossary", "import", "inputs/glossary.csv"]);
    p.ok(&[
        "glossary",
        "diff",
        "inputs/glossary.csv",
        "inputs/glossary.csv",
    ]);
    p.ok(&[
        "preset",
        "init",
        "local.json",
        "--glossary",
        "inputs/glossary.csv",
        "--to",
        "de",
    ]);
    p.ok(&["preset", "show", "local.json"]);
    p.ok(&["preset", "validate", "local.json"]);
    let nested = p.json(&[
        "preset",
        "init",
        "./inputs/example.json",
        "--glossary",
        "./inputs/glossary.csv",
    ]);
    assert_eq!(nested["glossary_path"], "glossary.csv");
    assert_eq!(
        p.json(&["preset", "validate", "inputs/example.json"])["glossary_concepts"],
        2
    );
    p.run(
        &["preset", "init", "absent.json", "--glossary", "missing.csv"],
        2,
    );
    assert!(!p.0.join("absent.json").exists());
    p.ok(&[
        "text",
        "Review the budget",
        "--preset",
        "local.json",
        "--out",
        "text.txt",
    ]);
    p.run(&["text", "Other", "--to", "de", "--out", "text.txt"], 5);
    p.ok(&[
        "transcribe",
        "inputs/interview-sample.wav",
        "--asr",
        "fake",
        "--out",
        "clip.ut-transcript.json",
    ]);
    p.json(&[
        "transcribe",
        "inputs/interview-sample.wav",
        "--asr",
        "fake",
        "--out",
        "clip.srt",
    ]);
    p.ok(&[
        "translate",
        "clip.ut-transcript.json",
        "--to",
        "ja",
        "--bilingual",
        "--out",
        "ja.vtt",
    ]);
    p.json(&[
        "batch",
        "inputs",
        "--out-dir",
        "translated",
        "--to",
        "de",
        "--ext",
        "pptx,docx,xlsx",
        "--preset",
        "local.json",
    ]);
    p.ok(&["jobs", "list"]);
    p.ok(&["eval", "run", "--backend", "fake:glossary"]);
    let cmp = p.json(&[
        "eval",
        "run",
        "--backend",
        "fake:glossary",
        "--compare",
        "fake",
        "--cesa-out",
        "blind.jsonl",
    ]);
    assert!(
        cmp["scorecard_a"]["cases_evaluated"]
            .as_u64()
            .expect("case count")
            >= 14
    );
    assert!(p.0.join("blind.jsonl.unblind-key.json").is_file());
}

#[test]
fn identification_and_model_readiness_do_not_guess() {
    let p = Profile::new();
    assert_eq!(p.json(&["detect", "OK"])["lang"], "und");
    assert_eq!(
        p.json(&["detect", "SGVsbG8=", "--preview-base64"])["preview"],
        "Hello"
    );
    fs::write(p.0.join("opaque.bin"), [0xff, 0, 1, 7]).expect("binary");
    assert_eq!(p.json(&["detect", "opaque.bin"])["format"], "opaque_bytes");
    assert_eq!(
        p.json(&["detect", "Read the files. اقرأ الملفات"])["status"],
        "mixed"
    );
    assert!(
        p.run(
            &[
                "text",
                "OK",
                "--from",
                "auto",
                "--to",
                "de",
                "--out",
                "ambiguous.txt",
                "--json"
            ],
            4
        )
        .contains("SOURCE_UNCERTAIN")
    );
    assert!(!p.0.join("ambiguous.txt").exists());
    let pack = p.json(&[
        "models",
        "import",
        "one",
        "inputs/glossary.csv",
        "--pairs",
        "en-de",
    ]);
    assert_eq!(pack["license_spdx"], "NOASSERTION");
    for (to, expected) in [("de", "declared"), ("fr", "unsupported")] {
        let r = p.json(&[
            "detect",
            "OK",
            "--from",
            "en",
            "--to",
            to,
            "--backend",
            "pack:one",
        ]);
        assert_eq!(r["pair_support"], expected);
        assert_eq!(r["target"], to);
        assert_eq!(r["lang"], "en");
    }
    assert!(
        p.run(
            &[
                "text",
                "OK",
                "--from",
                "en",
                "--to",
                "fr",
                "--backend",
                "pack:one",
                "--json"
            ],
            4
        )
        .contains("UNSUPPORTED_MODEL_PAIR")
    );
    p.run(
        &[
            "models",
            "import",
            "other",
            "inputs/glossary.csv",
            "--pairs",
            "not-a-language",
        ],
        2,
    );
    p.json(&[
        "models",
        "import",
        "one",
        "inputs/glossary.csv",
        "--version",
        "2.0.0",
        "--pairs",
        "en-US:fr-CA",
    ]);
    p.run(
        &[
            "detect",
            "OK",
            "--from",
            "en",
            "--to",
            "de",
            "--backend",
            "pack:one",
        ],
        2,
    );
    let pinned = p.json(&[
        "detect",
        "OK",
        "--from",
        "en-US",
        "--to",
        "fr-CA",
        "--backend",
        "pack:one@2.0.0",
    ]);
    assert_eq!(pinned["pair_support"], "declared");
    let result = p.json(&[
        "eval",
        "quick",
        "--text",
        "Review the budget",
        "--to",
        "de",
        "--backend",
        "fake:glossary",
        "--glossary",
        "inputs/glossary.csv",
    ]);
    let runs = &result["samples"];
    assert_eq!(runs[0]["timing"]["reused"], false);
    assert_eq!(runs[1]["timing"]["reused"], true);
    assert_eq!(runs[2]["timing"]["reused"], false);
    assert_eq!(runs[2]["matches_first"], true);
    assert!(!result.to_string().contains("Review the budget"));
}

#[test]
fn quick_preserves_line_boundaries_and_counts_repeated_trials() {
    let p = Profile::new();
    let input = "  Review 125 euros.\r\n\r\n\tTake train 4.  \n";
    p.ok(&[
        "text",
        input,
        "--from",
        "en",
        "--to",
        "de",
        "--backend",
        "fake",
        "--out",
        "sample.txt",
    ]);
    let output = fs::read_to_string(p.0.join("sample.txt")).expect("quick output");
    assert!(
        output.starts_with("  ") && output.contains("\r\n\r\n\t") && output.ends_with("  \n"),
        "{output:?}"
    );
    assert!(output.contains("125") && output.contains("4"));
    let run = |n: &str, exit| {
        p.run(
            &[
                "eval",
                "quick",
                "--trials",
                n,
                "--from",
                "en",
                "--to",
                "de",
                "--backend",
                "fake",
                "--text",
                "Please read the sign.",
                "--json",
            ],
            exit,
        )
    };
    let results: Value = serde_json::from_str(&run("2", 0)).expect("trials");
    assert_eq!(results["latency"]["first"]["runs"], 2);
    assert_eq!(results["samples"].as_array().expect("samples").len(), 6);
    assert_eq!(results["samples"][3]["timing"]["reused"], false);
    assert_eq!(results["samples"][4]["timing"]["reused"], true);
    assert_eq!(results["samples"][4]["matches_first"], true);
    assert!(results["latency"]["reuse"]["p95_ms"].is_u64());
    run("0", 2);
    run("101", 2);
}

#[test]
fn quick_refuses_changed_inline_tags_before_publishing() {
    let p = Profile::new();
    let s = "<g1>Gate 7</g1> closes at <g2>16:30</g2>.";
    p.run(
        &[
            "text",
            s,
            "--from",
            "en",
            "--to",
            "de",
            "--backend",
            "fake:polish-drift",
            "--out",
            "lost.txt",
        ],
        6,
    );
    assert!(!p.0.join("lost.txt").exists());
    let good = p.json(&[
        "text",
        s,
        "--from",
        "en",
        "--to",
        "de",
        "--backend",
        "fake:echo",
    ]);
    assert_eq!(good["translation"], s);
    assert_eq!(good["warnings"], serde_json::json!([]));
}

#[test]
fn a_warm_worker_survives_the_thread_that_handled_the_first_caption() {
    fn translate(session: &mut ut_engine::QuickSession, text: &str) -> ut_engine::QuickResult {
        session
            .translate(
                "recording",
                text,
                "en",
                "de",
                "fake:stateful-canary",
                std::path::Path::new(env!("CARGO_BIN_EXE_translator")),
                None,
                &ut_core::StyleProfile::default_for("de"),
                &ut_core::CancelToken::new(),
            )
            .expect("caption")
    }
    let mut session = std::thread::spawn(|| {
        let mut session = ut_engine::QuickSession::default();
        assert!(!translate(&mut session, "CANARY_9F3A").timing.reused);
        session
    })
    .join()
    .expect("first caption task");
    // Mirror the gap between a completed GUI action and a later correction.
    std::thread::sleep(std::time::Duration::from_millis(80));
    let corrected = translate(&mut session, "The bank closes at noon.");
    assert!(corrected.timing.reused);
    assert!(!corrected.translation.contains("CANARY_9F3A"));
    session.clear();
    assert!(!translate(&mut session, "New review").timing.reused);
}

#[test]
fn quick_worker_flushes_and_never_reuses_failed_or_canceled_streams() {
    use ut_core::{CancelToken, StyleProfile, UtError};
    use ut_engine::QuickSession;
    let mut session = QuickSession::default();
    let run =
        |s: &mut QuickSession, project: &str, text: &str, backend: &str, token: &CancelToken| {
            s.translate(
                project,
                text,
                "en",
                "de",
                backend,
                std::path::Path::new(env!("CARGO_BIN_EXE_translator")),
                None,
                &StyleProfile::default_for("de"),
                token,
            )
        };
    let token = CancelToken::new();
    let backend = "fake:stateful-canary";
    assert!(
        !run(&mut session, "A", "CANARY_9F3A", backend, &token)
            .expect("cold")
            .timing
            .reused
    );
    let b = run(&mut session, "A", "Review the files", backend, &token).expect("warm");
    assert!(b.timing.reused && !b.translation.contains("CANARY_9F3A"));
    assert!(
        !run(&mut session, "B", "Second project", backend, &token)
            .expect("isolated")
            .timing
            .reused
    );
    let crash = "fake:crash-after:1";
    run(&mut session, "B", "before", crash, &token).expect("good");
    assert!(run(&mut session, "B", "lost", crash, &token).is_err());
    assert!(
        !run(&mut session, "B", "after", crash, &token)
            .expect("recovered")
            .timing
            .reused
    );
    let stop = CancelToken::new();
    let other = stop.clone();
    let t = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(100));
        other.cancel();
    });
    assert!(matches!(
        run(&mut session, "B", "stale", "fake:slow:4000", &stop),
        Err(UtError::Cancelled)
    ));
    t.join().expect("stop");
    let fresh = run(&mut session, "B", "new", backend, &token).expect("post cancel");
    assert!(!fresh.timing.reused && !fresh.translation.contains("stale"));
}

#[test]
fn native_binding_and_cli_share_one_job() {
    use std::ffi::{CStr, CString, c_char};
    use std::ptr::null;
    use ut_ffi::*;
    let p = Profile::new();
    let cpath = |name: &str| CString::new(p.0.join(name).to_str().expect("path")).expect("string");
    let db = cpath("jobs.utdb");
    let worker = CString::new(env!("CARGO_BIN_EXE_translator")).expect("worker path");
    // SAFETY: all arguments live through the calls. Each library result is freed exactly once.
    unsafe {
        let read = |ptr: *mut c_char| {
            assert!(!ptr.is_null());
            let json: Value =
                serde_json::from_slice(CStr::from_ptr(ptr).to_bytes()).expect("JSON result");
            ut_free_string(ptr);
            json
        };
        assert!(read(ut_configure_worker_exe(null()))["error"].is_object());
        assert_eq!(read(ut_configure_worker_exe(worker.as_ptr()))["ok"], true);
        assert_eq!(read(ut_configure_worker_exe(worker.as_ptr()))["ok"], true);
        assert_eq!(
            read(ut_configure_worker_exe(cpath(WORD).as_ptr()))["error"]["code"],
            "ALREADY_CONFIGURED"
        );
        assert!(read(ut_doctor_json(0))["cpu_threads"].is_number());
        assert_eq!(
            read(ut_detect_language_json(c"OK".as_ptr()))["status"],
            "insufficient"
        );
        assert!(read(ut_first_contact_benchmark_json(1, 2)).is_object());
        assert_eq!(
            read(ut_inspect_file_json(cpath(WORD).as_ptr()))["supported"],
            true
        );
        assert!(read(ut_translate_text_json(null(), null(), null(), null()))["error"].is_object());
        assert!(
            read(ut_translate_text_json(
                c"Hello".as_ptr(),
                c"en".as_ptr(),
                c"de".as_ptr(),
                c"fake".as_ptr()
            ))["translation"]
                .is_string()
        );
        let base = serde_json::json!({"input_path":p.0.join(WORD),"output_path":p.0.join("native.docx"),
            "target_lang":"de","formality":"formal","db_path":p.0.join("jobs.utdb"),
            "glossary_path":p.0.join("inputs/glossary.csv")});
        let submit = |req: &Value| {
            let raw = CString::new(req.to_string()).expect("request");
            read(ut_translate_file_json(raw.as_ptr(), null()))
        };
        for (key, value) in [
            ("formality", "bad"),
            ("collision", "bad"),
            ("target_lang", "?"),
            ("source_lang", "!"),
            ("subtitle_mode", "bad"),
        ] {
            let mut bad = base.clone();
            bad[key] = value.into();
            assert_eq!(submit(&bad)["error"]["code"], "USAGE", "{key}");
        }
        let mut bad = base.clone();
        bad["worker_exe"] = p.0.join(WORD).display().to_string().into();
        assert_eq!(submit(&bad)["error"]["code"], "WORKER_OVERRIDE_DENIED");
        let receipt = submit(&base);
        let id = receipt["job_id"]
            .as_str()
            .unwrap_or_else(|| panic!("{receipt}"));
        assert_eq!(p.jobs()[0]["job_id"], id);
        assert_eq!(read(ut_list_jobs_json(db.as_ptr(), 1))[0]["job_id"], id);
        let rev = CString::new(format!("rev:{id}")).expect("rev");
        let rows = read(ut_load_review_rows_json(db.as_ptr(), rev.as_ptr()));
        let seg = CString::new(rows[0]["seg_id"].as_str().expect("id")).expect("seg");
        assert_eq!(
            read(ut_approve_segment_json(
                db.as_ptr(),
                rev.as_ptr(),
                seg.as_ptr(),
                null(),
                1
            ))["ok"],
            true
        );
        assert_eq!(
            read(ut_export_reviewed_doc_json(
                db.as_ptr(),
                rev.as_ptr(),
                cpath("revised.docx").as_ptr()
            ))["ok"],
            true
        );
        assert_eq!(p.json(&["inspect", "revised.docx"])["supported"], true);
    }
}

#[test]
fn archival_evidence_is_source_bound_and_reversible() {
    let p = Profile::new();
    let source = "ŋa ku\r\nŋa ku □\r\n";
    fs::write(p.0.join("a.txt"), source).expect("text");
    fs::write(p.0.join("copy.txt"), source).expect("copy");
    fs::write(p.0.join("b.txt"), "ma ku\n").expect("contrast");
    let file = "findings.json";
    let first = p.json(&["explore", "new", file, "--file", "a.txt"]);
    assert_eq!(first["documents"][0]["text"], source);
    assert_eq!(
        first["repeated_sequences"][0]["tokens"],
        serde_json::json!(["ŋa", "ku"])
    );
    assert_eq!(
        p.json(&["explore", "add", file, "--file", "copy.txt"]),
        first
    );
    p.json(&["explore", "add", file, "--file", "b.txt"]);
    let anchor = |doc: &str, signal: &str, reading: &str, kind: &str| {
        p.json(&[
            "explore",
            "anchor",
            file,
            "--document",
            doc,
            "--line",
            "1",
            "--signal",
            signal,
            "--meaning",
            reading,
            "--kind",
            kind,
        ])
    };
    let grammar = anchor("1", "ŋa", "possible prefix", "grammar");
    assert_eq!(grammar["findings"][0]["status"], "unexamined");
    let agreed = anchor("1", "ku", "cup", "parallel");
    assert_eq!(agreed["findings"][0]["status"], "provisional");
    let disputed = anchor("2", "ku", "tray", "name");
    assert_eq!(disputed["findings"][0]["status"], "contradicted");
    assert_eq!(disputed["findings"][1], agreed["findings"][1]);
    let after = p.json(&["explore", "undo", file]);
    assert_eq!(after["findings"], agreed["findings"]);
    assert_eq!(after["history"][2]["active"], false);
    fs::rename(p.0.join(file), p.0.join("moved.json")).expect("move packet");
    assert_eq!(
        p.json(&["explore", "report", "moved.json", "--out", "report.json"]),
        after
    );
    fs::rename(p.0.join("report.json"), p.0.join("reopened.json")).expect("move report");
    assert_eq!(p.json(&["explore", "report", "reopened.json"]), after);
    let retracted = p.json(&["explore", "undo", "reopened.json"]);
    assert_eq!(retracted["findings"][0]["status"], "unexamined");
    assert_eq!(p.json(&["explore", "report", "moved.json"]), after);
    p.ok(&["explore", "new", file, "--file", "a.txt", "--no-export"]);
    p.run(&["explore", "report", file, "--out", "blocked.json"], 4);
    assert!(!p.0.join("blocked.json").exists());
}

#[test]
fn encounter_agreements_do_not_transfer_to_another_partner() {
    let p = Profile::new();
    for (name, object) in [("A", "cup"), ("B", "lamp")] {
        p.json(&[
            "first-contact",
            "init",
            name,
            "--partner",
            name,
            "--objects",
            "cup,lamp,tray",
            "--no-export",
        ]);
        p.json(&[
            "first-contact",
            "observe",
            name,
            "--signal",
            "ka lu",
            "--action",
            "give",
            "--object",
            object,
        ]);
        let result = p.json(&[
            "first-contact",
            "confirm",
            name,
            "--event",
            "1",
            "--signal",
            "lu",
            "--meaning",
            object,
        ]);
        assert_eq!(result["agreements"][0]["meaning"], object);
        p.run(
            &[
                "first-contact",
                "export",
                name,
                "--format",
                "elan",
                "--out",
                "not-allowed.eaf",
            ],
            4,
        );
    }
    p.json(&[
        "first-contact",
        "observe",
        "A",
        "--signal",
        "ka lu",
        "--action",
        "give",
        "--object",
        "tray",
        "--correct-event",
        "1",
    ]);
    let corrected = p.json(&["first-contact", "summary", "A"]);
    assert_eq!(corrected["agreements"], serde_json::json!([]));
    assert_eq!(corrected["observations"][0]["superseded_by"], 2);
    assert_eq!(
        p.json(&[
            "first-contact",
            "confirm",
            "A",
            "--event",
            "2",
            "--signal",
            "lu",
            "--meaning",
            "tray"
        ])["agreements"][0]["meaning"],
        "tray"
    );
    assert_eq!(
        p.json(&["first-contact", "summary", "B"])["agreements"][0]["meaning"],
        "lamp"
    );
    p.run(
        &[
            "first-contact",
            "confirm",
            "A",
            "--event",
            "1",
            "--signal",
            "lu",
            "--meaning",
            "cup",
        ],
        2,
    );
    let a = ut_first_contact::load_fc_file(p.0.join("A")).expect("session");
    let display = a.describe();
    assert!(display.contains("corrected by 2") && display.contains("lu means tray"));
    let mut forged = a.clone();
    forged.bundle.commitments.last_mut().expect("claim").meaning = "lamp".into();
    assert!(forged.validate().is_err());
    let mut duplicate = a.clone();
    duplicate
        .bundle
        .commitments
        .push(a.bundle.commitments.last().expect("claim").clone());
    assert!(duplicate.validate().is_err());
    let args = ["first-contact", "retract", "A", "--signal", "lu"];
    assert_eq!(p.json(&args)["agreements"], serde_json::json!([]));
    p.run(&args, 2);
    let reopened = ut_first_contact::load_fc_file(p.0.join("A")).expect("retracted");
    assert!(reopened.describe().contains("No agreements"));
    assert_eq!(reopened.bundle.events.len(), 2);
    assert_eq!(
        p.json(&["first-contact", "summary", "B"])["agreements"][0]["meaning"],
        "lamp"
    );
    p.run(&["first-contact", "init", "A"], 5);
}

#[test]
fn no_capture_replay_keeps_visual_and_speech_separate() {
    let p = Profile::new();
    let wav = "inputs/interview-sample.wav";
    let calls = [
        "replay",
        "inputs/turns.json",
        "--file",
        wav,
        "--from",
        "en",
        "--to",
        "de",
        "--backend",
        "fake",
    ];
    let turns = p.json(&calls);
    assert_eq!(turns["blocks"][0]["to"], "de");
    assert_eq!(turns["blocks"][1]["to"], "en");
    assert_eq!(turns["blocks"][2]["status"], "inaudible");
    assert!(turns["blocks"][2]["translation"].is_null());
    assert!(!p.0.join("jobs.utdb").exists());
    let mut edit = calls.to_vec();
    edit.extend(["--block", "one", "--text", "Maria pays 12 euros."]);
    let edited = p.json(&edit);
    assert_eq!(edited["blocks"].as_array().expect("blocks").len(), 1);
    assert_eq!(
        edited["blocks"][0]["original"]["text"],
        "Mara pays 12 euros."
    );
    assert_eq!(
        edited["blocks"][0]["translation"],
        "[de] Maria pays 12 euros."
    );
    assert_eq!(
        p.json(&calls)["blocks"][0]["original"]["text"],
        "Mara pays 12 euros."
    );

    // A synthetic annotation source. Repeated words survive separate panels and a cut.
    let bytes = b"manual annotation fixture 01";
    fs::write(p.0.join("frames"), bytes).expect("source");
    let mut packet = serde_json::json!({"schema_version":1,"recognizer":"manual","mode":"clip",
    "width":800,"height":600,"source_sha256":ut_core::sha256_bytes(bytes),
    "blocks":[
        {"id":"left","rect":[0,0,120,40],"text":"Gate 7","start_ms":0,"end_ms":500},
        {"id":"right","rect":[600,0,120,40],"text":"Gate 7","start_ms":0,"end_ms":500},
        {"id":"moved","rect":[100,0,120,40],"text":"Gate 7","start_ms":800,"end_ms":1200},
        {"id":"after-cut","rect":[100,0,120,40],"text":"Gate 8","start_ms":1200,"end_ms":2000}
    ]});
    let save = |v: &Value| fs::write(p.0.join("track.json"), v.to_string()).expect("track");
    save(&packet);
    let base = [
        "replay",
        "track.json",
        "--file",
        "frames",
        "--from",
        "en",
        "--to",
        "de",
        "--backend",
        "fake",
    ];
    let seek = |t: &str| p.json(&[base.as_slice(), &["--at-ms", t]].concat());
    assert_eq!(seek("500")["blocks"], serde_json::json!([]));
    assert_eq!(seek("1200")["blocks"][0]["original"]["id"], "after-cut");
    let export = [base.as_slice(), &["--out", "visual.vtt"]].concat();
    p.ok(&export);
    let text = fs::read_to_string(p.0.join("visual.vtt")).expect("vtt");
    assert!(text.contains("after-cut\n00:00:01.200") && !text.contains("12 euros"));
    assert_eq!(ut_audio::parse_webvtt(&text).len(), 4);
    p.run(&export, 5);
    packet["mode"] = "still".into();
    for b in packet["blocks"].as_array_mut().expect("array") {
        b["start_ms"] = Value::Null;
        b["end_ms"] = Value::Null;
    }
    packet["blocks"][2]["text"] = Value::Null;
    save(&packet);
    let still = p.json(&base);
    assert_eq!(still["blocks"][2]["status"], "unreadable");
    let change = [base.as_slice(), &["--block", "right", "--text", "Gate 9"]].concat();
    let right = p.json(&change);
    assert_eq!(
        right["blocks"][0]["original"]["rect"],
        serde_json::json!([600, 0, 120, 40])
    );
    assert_eq!(right["blocks"][0]["translation"], "[de] Gate 9");
    p.ok(&[base.as_slice(), &["--out", "still.txt"]].concat());
    let still = fs::read_to_string(p.0.join("still.txt")).expect("reading");
    assert!(still.contains("right\tGate 7\t[de] Gate 7"));
    assert!(still.contains("moved\t\t[unreadable]"));
    assert!(!still.contains("Gate 9"));
    packet["blocks"][0]["rect"][0] = u32::MAX.into();
    save(&packet);
    p.run(&base, 2);
    packet["blocks"][0]["rect"][0] = 0.into();
    save(&packet);
    fs::write(p.0.join("frames"), b"unrelated").expect("different file");
    p.run(&base, 4);
}

#[test]
fn linked_frames_follow_one_sign_and_correct_it_by_occurrence() {
    let p = Profile::new();
    let bytes = b"synthetic frame source 02";
    fs::write(p.0.join("clip.bin"), bytes).expect("source");
    // Two panning "Gate 7" signs. The lower one is covered for 20 frames. A cut follows.
    let frames: Vec<Value> = (0..80u32)
        .map(|i| {
            let mut boxes = vec![serde_json::json!({"text":"Exit 2","rect":[500,10,100,30]})];
            if i < 60 {
                boxes.push(serde_json::json!({"text":"Gate 7","rect":[40 + i,50,120,40]}));
                if !(20..40).contains(&i) {
                    boxes.insert(
                        0,
                        serde_json::json!({"text":"Gate 7","rect":[300 + i,150,120,40]}),
                    );
                }
            } else {
                boxes.push(serde_json::json!({"text":"Gate 7","rect":[99,50,120,40]}));
            }
            serde_json::json!({"at_ms": i * 40, "cut": i == 60, "boxes": boxes})
        })
        .collect();
    let mut packet = serde_json::json!({"schema_version":1,"recognizer":"synthetic reader",
        "width":640,"height":240,"source_sha256":ut_core::sha256_bytes(bytes),
        "frames":frames,"end_ms":3200});
    let save = |v: &Value| fs::write(p.0.join("frames.json"), v.to_string()).expect("frames");
    save(&packet);
    let link = [
        "replay",
        "link",
        "--frames",
        "frames.json",
        "--file",
        "clip.bin",
        "--out",
    ];
    let to = |out: &'static str| [link.as_slice(), &[out]].concat();
    let report = p.json(&to("track.json"));
    assert_eq!(report["output"], "track.json");
    assert_eq!(
        [
            &report["frames"],
            &report["shots"],
            &report["occurrences"],
            &report["blocks"]
        ],
        [80, 2, 4, 7]
    );
    assert_eq!(report["ambiguous_position_refused"], 0);
    assert_eq!(report["ambiguous_cut_refused"], 1);
    assert_eq!(report["signs"][0]["text"], "Exit 2");
    assert_eq!(report["signs"][0]["cut_link"], "text");
    assert_eq!(report["signs"][2]["occurrence"], "o3");
    assert!(report["signs"][2]["cut_link"].is_null());
    // The same frames give the same bytes, and an existing track is never replaced.
    let plain = p.ok(&to("again.json"));
    assert!(plain.contains("Linked 80 frames in 2 shots into 7 blocks for 4 signs."));
    assert!(plain.contains("o1 [0 to 3200 ms, 2 blocks, same text after a cut] Exit 2"));
    assert!(plain.contains("1 ambiguous matches started new signs"));
    let written = fs::read(p.0.join("track.json")).expect("track");
    assert_eq!(written, fs::read(p.0.join("again.json")).expect("again"));
    p.run(&to("track.json"), 5);
    assert_eq!(written, fs::read(p.0.join("track.json")).expect("kept"));

    let base = [
        "replay",
        "track.json",
        "--file",
        "clip.bin",
        "--from",
        "en",
        "--to",
        "de",
        "--backend",
        "fake",
    ];
    let signs = |v: &Value| -> Vec<(String, String)> {
        let blocks = v["blocks"].as_array().expect("blocks").iter();
        blocks
            .map(|b| {
                let text = |v: &Value| v.as_str().expect("text").to_string();
                (text(&b["original"]["occurrence"]), text(&b["translation"]))
            })
            .collect()
    };
    let fix = ["--occurrence", "o3", "--text", "Boarding gate 7"];
    // Seek forward, then backward. The hidden sign and the old shot leave no overlay.
    for at in [
        0, 760, 800, 1000, 1560, 1600, 2360, 2400, 3160, 2400, 1600, 1000, 0,
    ] {
        let time = at.to_string();
        let seen = signs(&p.json(&[base.as_slice(), &["--at-ms", &time]].concat()));
        let ids: Vec<_> = seen.iter().map(|s| s.0.as_str()).collect();
        let expected: &[&str] = match at {
            0..800 | 1600..2400 => &["o1", "o2", "o3"],
            800..1600 => &["o1", "o2"],
            _ => &["o1", "o4"],
        };
        assert_eq!(ids, expected, "at {at}");
        let fixed = signs(&p.json(&[base.as_slice(), &fix, &["--at-ms", &time]].concat()));
        assert_eq!(fixed.len(), seen.len());
        for (sign, translation) in fixed {
            let corrected = translation == "[de] Boarding gate 7";
            assert_eq!(corrected, sign == "o3", "{sign} at {at}");
        }
    }
    let all = p.json(&[base.as_slice(), &fix].concat());
    let corrected: Vec<_> = all["blocks"]
        .as_array()
        .expect("blocks")
        .iter()
        .filter(|b| b["correction"] == "Boarding gate 7")
        .map(|b| b["original"]["id"].as_str().expect("id"))
        .collect();
    assert_eq!(corrected, ["o3-1", "o3-2"]);
    assert_eq!(all["blocks"][1]["original"]["text"], "Gate 7");
    assert_eq!(all["blocks"][1]["translation"], "[de] Gate 7");
    p.ok(&[base.as_slice(), &fix, &["--out", "fixed.vtt"]].concat());
    let vtt = fs::read_to_string(p.0.join("fixed.vtt")).expect("vtt");
    assert_eq!(vtt.matches("[de] Boarding gate 7").count(), 2);
    assert_eq!(vtt.matches("[de] Gate 7").count(), 3);
    // One block can still be corrected alone.
    let one = p.json(&[base.as_slice(), &["--block", "o3-2", "--text", "Gate 9"]].concat());
    assert_eq!(signs(&one), [("o3".to_string(), "[de] Gate 9".to_string())]);
    for wrong in [
        &["--occurrence", "o3-1", "--text", "Gate 9"][..],
        &["--occurrence", "o9", "--text", "Gate 9"],
        &["--occurrence", "o3"],
        &["--occurrence", "o3", "--block", "o3-1", "--text", "Gate 9"],
        &["--block", "o3", "--text", "Gate 9"],
    ] {
        p.run(&[base.as_slice(), wrong].concat(), 2);
    }
    assert!(
        p.ok(&["replay", "link", "--help"])
            .contains("translator replay link --frames <frames.json> --file <media> --out")
    );

    // A hand-written occurrence follows the same character rules as an ID.
    let mut track: Value = serde_json::from_slice(&written).expect("json");
    track["blocks"][0]["occurrence"] = "not valid".into();
    fs::write(p.0.join("edited.json"), track.to_string()).expect("edited");
    let edited = [&["replay", "edited.json"], &base[2..]].concat();
    p.run(&edited, 2);
    track["blocks"][0]["occurrence"] = Value::Null;
    fs::write(p.0.join("edited.json"), track.to_string()).expect("edited");
    assert!(
        p.json(&edited)["blocks"][0]["original"]
            .get("occurrence")
            .is_none()
    );

    for missing in ["--frames", "--file", "--out"] {
        let at = link.iter().position(|a| *a == missing).expect("flag");
        let mut args = to("new.json");
        args.drain(at..at + 2);
        p.run(&args, 2);
    }
    packet["frames"][5]["at_ms"] = 160.into();
    save(&packet);
    p.run(&to("new.json"), 2);
    packet["frames"][5]["at_ms"] = 200.into();
    packet["frames"][0]["boxes"][0]["rect"] = serde_json::json!([600, 10, 100, 30]);
    save(&packet);
    p.run(&to("new.json"), 2);
    packet["frames"][0]["boxes"] = (0..65)
        .map(|x| serde_json::json!({"text":"A","rect":[x,0,9,9]}))
        .collect();
    save(&packet);
    p.run(&to("new.json"), 2);
    packet["frames"][0]["boxes"] = serde_json::json!([]);
    packet["fps"] = 25.into();
    save(&packet);
    p.run(&to("new.json"), 1);
    packet.as_object_mut().expect("packet").remove("fps");
    save(&packet);
    fs::write(p.0.join("clip.bin"), b"another clip").expect("different file");
    p.run(&to("new.json"), 4);
    assert!(!p.0.join("new.json").exists());
}

#[test]
fn cancelling_quick_does_not_disturb_a_batch() {
    use std::time::{Duration, Instant};
    use ut_core::{CancelToken, StyleProfile, UtError};
    let p = Profile::new();
    let executable = std::path::Path::new(env!("CARGO_BIN_EXE_translator"));
    fs::create_dir(p.0.join("batch")).expect("directory");
    for name in ["one", "two", "three"] {
        fs::write(
            p.0.join(format!("batch/{name}.txt")),
            format!("Review the files in group {name}."),
        )
        .expect("source");
    }
    let mut child = Command::new(executable)
        .current_dir(&p.0)
        .env("UT_DB_PATH", p.0.join("jobs.utdb"))
        .env("UT_MODEL_DIR", p.0.join("packs"))
        .args([
            "batch",
            "batch",
            "--ext",
            "txt",
            "--out-dir",
            "outputs",
            "--from",
            "en",
            "--to",
            "de",
            "--backend",
            "fake:slow:450",
            "--json",
        ])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("batch");
    let begin = Instant::now();
    while !p.0.join("outputs/one.de.txt").is_file() && begin.elapsed() < Duration::from_secs(20) {
        if child.try_wait().expect("poll").is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(p.0.join("outputs/one.de.txt").is_file());
    assert!(child.try_wait().expect("in flight").is_none());
    let stop = CancelToken::new();
    let token = stop.clone();
    let canceller = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(75));
        token.cancel();
    });
    let start = Instant::now();
    let mut session = ut_engine::QuickSession::default();
    let run = session.translate(
        "separate",
        "Review the list.",
        "en",
        "de",
        "fake:slow:4000",
        executable,
        None,
        &StyleProfile::default_for("de"),
        &stop,
    );
    let elapsed = start.elapsed();
    canceller.join().expect("cancel");
    let output = child.wait_with_output().expect("batch complete");
    assert!(matches!(run, Err(UtError::Cancelled)));
    assert!(
        elapsed < Duration::from_secs(4),
        "cancellation took {elapsed:?}"
    );
    assert!(output.status.success());
    let report: Value = serde_json::from_slice(&output.stdout).expect("report");
    assert_eq!(report["succeeded"], 3);
    assert_eq!(report["failed"], 0);
    assert_eq!(p.jobs().as_array().expect("jobs").len(), 3);
    eprintln!(
        "Independent Quick Text cancelled after {elapsed:?}, batch completed in {} ms",
        report["elapsed_ms"]
    );
}

#[test]
fn localized_copies_preserve_structure_and_non_translatable_content() {
    let p = Profile::new();
    let sources = [
        (
            "README.md",
            "# Review the files\n\n[Open the report](https://example.org/guide)",
            "https://example.org/guide",
        ),
        (
            "home.html",
            "<html><body><p>Check the files</p><script>let x = 10;</script></body></html>",
            "<script>let x = 10;</script>",
        ),
        (
            "app.po",
            "msgid \"Open the files\"\nmsgstr \"\"\n",
            "msgid \"Open the files\"",
        ),
        (
            "Local.xcstrings",
            r#"{"sourceLanguage":"en","version":"1.0","strings":{"Read the report":{},"Acme":{"shouldTranslate":false}}}"#,
            "Acme",
        ),
        (
            "strings.xml",
            r#"<resources><string name="title">Check the files</string><string name="brand" translatable="false">Acme</string></resources>"#,
            "Acme",
        ),
        (
            "clip.srt",
            "1\n00:00:00,000 --> 00:00:04,000\nOpen the files\n\n",
            "00:00:04,000",
        ),
    ];
    for (name, source, protected) in sources {
        fs::write(p.0.join(name), source).expect("create sample");
        let copy = format!("copy-{name}");
        assert_eq!(p.json(&["inspect", name])["supported"], true);
        let receipt = p.json(&[
            "translate",
            name,
            "--from",
            "en",
            "--to",
            "de",
            "--backend",
            "fake",
            "--out",
            &copy,
        ]);
        let result = fs::read_to_string(p.0.join(&copy)).expect("read copy");
        assert!(
            result.contains(protected) && result.contains("[de]"),
            "{name} {result}"
        );
        assert_eq!(
            fs::read_to_string(p.0.join(name)).expect("original"),
            source
        );
        assert!(
            receipt["coverage"]["translated"].as_u64().unwrap_or(0) > 0,
            "{name}: {receipt}"
        );
        if name.ends_with("xcstrings") {
            let doc: Value = serde_json::from_str(&result).expect("apple catalog");
            assert_eq!(
                doc["strings"]["Acme"],
                serde_json::json!({"shouldTranslate":false})
            );
        }
    }
    let audio = "inputs/interview-sample.wav";
    let receipt = p.json(&[
        "translate",
        audio,
        "--from",
        "en",
        "--to",
        "de",
        "--backend",
        "fake",
        "--asr",
        "fake",
        "--out",
        "clip.vtt",
        "--bilingual",
    ]);
    assert!(
        receipt["output_path"]
            .as_str()
            .expect("out")
            .ends_with("clip.vtt")
    );
    assert!(
        !ut_audio::parse_webvtt(&fs::read_to_string(p.0.join("clip.vtt")).expect("vtt")).is_empty()
    );
}

#[test]
fn distinguish_container_markers_from_language_evidence() {
    let p = Profile::new();
    let mixed=p.json(&["detect","Please check the budget for the new office. Bitte lesen Sie die neue Liste und prüfen Sie den Betrag.","--to","fr"]);
    assert_eq!(mixed["status"], "mixed");
    assert_eq!(mixed["spans"][0]["candidate"], "en");
    assert_eq!(mixed["spans"][1]["candidate"], "de");
    assert_eq!(mixed["target"], "fr");
    for text in [
        "کتاب فارسی برای کودکان",
        "Ово је моја књига",
        "Հայկական գիրք",
        "SGVsbG8=",
        "OK",
    ] {
        assert_eq!(p.json(&["detect", text])["lang"], "und");
    }
    let missing = p.json(&[
        "detect",
        "Welcome to the office.",
        "--to",
        "fr",
        "--backend",
        "pack:missing",
    ]);
    assert_eq!(missing["pair_support"], "missing_pack");
    assert_eq!(missing["lang"], "en");
    let mut ole = vec![0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1];
    ole.extend(
        "EncryptionInfo\0EncryptedPackage"
            .encode_utf16()
            .flat_map(u16::to_le_bytes),
    );
    fs::write(p.0.join("wrapped.docx"), ole).expect("synthetic header");
    let r = p.json(&[
        "detect",
        "wrapped.docx",
        "--from",
        "en",
        "--to",
        "de",
        "--backend",
        "fake",
    ]);
    assert_eq!(r["operation"], "inspect_only");
    assert_eq!(r["lang"], "und");
    assert_eq!(r["container_evidence"][0], "encrypted_package_marker");
    for (marker, flag) in [
        ("/Sig", "signature_marker"),
        ("/Encrypt", "encryption_marker"),
    ] {
        fs::write(
            p.0.join("sample.pdf"),
            format!("%PDF-1.4\n<< /Type {marker} >>\n%%EOF"),
        )
        .expect("synthetic PDF marker");
        let r = p.json(&["detect", "sample.pdf", "--to", "it"]);
        assert_eq!(r["pair_support"], "not_applicable");
        assert_eq!(r["container_evidence"], serde_json::json!([flag]));
        p.run(&["detect", "sample.pdf", "--explore", "packet.json"], 2);
    }
}

#[test]
fn held_out_evidence_is_portable_selective_and_reversible() {
    let p = Profile::new();
    for (n, (a, b, c)) in [("ka", "lu", "na"), ("ཀ", "ཁ", "ག")]
        .into_iter()
        .enumerate()
    {
        let packet = format!("trial-{n}.json");
        let train = format!("{a} {b}\r\n{a} {c}\r\n? □ …\r\n");
        let test = format!("{c} {b}\n{b} {c}?\n");
        fs::write(p.0.join("study.txt"), &train).expect("train");
        let original = p.json(&["detect", "study.txt", "--to", "ja", "--explore", &packet]);
        let start = p.json(&["explore", "report", &packet]);
        let first = &start["documents"][0];
        assert_eq!(first["text"], train);
        assert_eq!(first["prior"]["target"], "ja");
        assert_eq!(first["prior"]["evidence"], original["evidence"]);
        assert_eq!(start["possible_slots"][0]["after"], a);
        assert_eq!(start["documents"].as_array().expect("documents").len(), 1);
        let apply = |rows: Value, code| {
            fs::write(p.0.join("examples.json"), rows.to_string()).expect("resources");
            p.run(
                &[
                    "explore",
                    "import",
                    &packet,
                    "--file",
                    "examples.json",
                    "--json",
                ],
                code,
            )
        };
        let row = |signal: &str, line: usize, meaning: &str, kind: &str| {
            serde_json::json!({
                "document":1,"sha256":first["sha256"],"line":line,"signal":signal,"meaning":meaning,"kind":kind
            })
        };
        let glossary = row(b, 1, "cup", "glossary");
        let mut mismatch = row(c, 2, "lamp", "parallel");
        mismatch["sha256"] = serde_json::json!("wrong");
        apply(serde_json::json!([glossary, mismatch]), 2);
        assert_eq!(p.json(&["explore", "report", &packet]), start);
        apply(
            serde_json::json!([glossary, row(a, 1, "possible prefix", "grammar")]),
            0,
        );
        let words = p.json(&["explore", "report", &packet]);
        apply(serde_json::json!([row(c, 2, "lamp", "parallel")]), 0);
        let learned = p.json(&["explore", "report", &packet]);
        let read = |r: &Value, token: &str| {
            r["findings"]
                .as_array()
                .expect("rows")
                .iter()
                .find(|v| v["signal"] == token && v["status"] == "provisional")
                .and_then(|v| v["alternatives"][0].as_str())
                .map(String::from)
        };
        let predict = |report: &Value| {
            test.split_whitespace()
                .map(|t| read(report, t))
                .collect::<Vec<_>>()
        };
        assert_eq!(predict(&start), vec![None; 4]);
        assert_eq!(
            predict(&words),
            vec![None, Some("cup".into()), Some("cup".into()), None]
        );
        assert_eq!(
            predict(&learned),
            vec![
                Some("lamp".into()),
                Some("cup".into()),
                Some("cup".into()),
                None
            ]
        );
        apply(
            serde_json::json!([row(c, 2, "cup", "parallel"), row(a, 2, "give", "name")]),
            0,
        );
        let disputed = p.json(&["explore", "report", &packet]);
        assert_eq!(read(&disputed, c), None);
        assert_eq!(read(&disputed, b), Some("cup".into()));
        let repaired = p.json(&["explore", "undo", &packet, "--anchor-id", "4"]);
        let view = ut_engine::discovery::Packet::open(&p.0.join(&packet))
            .expect("packet")
            .display();
        for section in [
            "Document 1",
            "Initial assessment",
            "Readings by source",
            "Evidence history",
            "retracted",
        ] {
            assert!(view.contains(section));
        }
        assert_eq!(predict(&repaired), predict(&learned));
        assert_eq!(read(&repaired, a), Some("give".into()));
    }
    let long = format!(
        "{}\nOriginal after the sample boundary.\r\n",
        "☵ ".repeat(2300)
    );
    fs::write(p.0.join("long.txt"), &long).expect("long");
    let r = p.json(&[
        "detect",
        "long.txt",
        "--explore",
        "long.json",
        "--no-export",
    ]);
    assert_eq!(r["truncated"], true);
    assert_eq!(
        p.json(&["explore", "report", "long.json"])["documents"][0]["text"],
        long
    );
    p.run(&["explore", "report", "long.json", "--out", "leak.json"], 4);
}

#[test]
fn long_translations_stay_with_their_speaker_and_inaudible_gaps() {
    let p = Profile::new();
    let long = "Please wait for the next train at the platform and carry the red suitcase.";
    let units = [
        (0, "speech", "A", long),
        (4500, "silence", "", ""),
        (5000, "inaudible", "B", ""),
        (6000, "speech", "B", "Understood."),
    ];
    let rows: Vec<_> = units
        .iter()
        .enumerate()
        .map(|(i, (start, kind, speaker, text))| {
            serde_json::json!({
                "id":i.to_string(),"start_ms":start,"end_ms":([4500,5000,5500,7000][i]),"kind":kind,
                "text":text,"speaker":speaker,"has_overlap":false,"confidence":1.0,"words":[]
            })
        })
        .collect();
    let data =
        serde_json::json!({"source_lang":"en","duration_ms":7000,"warnings":[],"units":rows});
    fs::write(p.0.join("trip.ut-transcript.json"), data.to_string()).expect("write transcript");
    let vtt = format!(
        "WEBVTT\n\n00:00:00.000 --> 00:00:04.500\n{long}\n\n00:00:05.000 --> 00:00:05.500\n[inaudible]\n\n00:00:06.000 --> 00:00:07.000\nUnderstood.\n\n"
    );
    fs::write(p.0.join("trip.vtt"), vtt).expect("write WebVTT");
    for (idx, source) in ["trip.ut-transcript.json", "trip.vtt"]
        .into_iter()
        .enumerate()
    {
        for mode in ["preserve-cues", "resegment-turns"] {
            let path = format!("{idx}-{mode}.vtt");
            p.ok(&[
                "translate",
                source,
                "--from",
                "en",
                "--to",
                "de",
                "--backend",
                "fake:expand",
                "--bilingual",
                "--subtitle-mode",
                mode,
                "--out",
                &path,
            ]);
            let output = fs::read_to_string(p.0.join(path)).expect("read exported captions");
            let cues = ut_audio::parse_webvtt(&output);
            assert_eq!(cues.len(), 3, "{output}");
            assert_eq!((cues[0].start_ms, cues[0].end_ms), (0, 4500));
            assert_eq!(cues[1].start_ms, 5000);
            assert_eq!(cues[1].lines.join(" ").matches("[inaudible]").count(), 2);
            assert_eq!((cues[2].start_ms, cues[2].end_ms), (6000, 7000));
            assert!(cues[2].lines.join(" ").contains("Understood"), "{output}");
            assert!(!cues[2].lines.join(" ").contains("suitcase"));
            if idx == 0 {
                assert_eq!(cues[2].speaker.as_deref(), Some("B"));
            }
        }
    }
    for (mode, preserve) in [("preserve-cues", true), ("resegment-turns", false)] {
        let path = format!("single-{mode}.srt");
        p.ok(&[
            "translate",
            "trip.ut-transcript.json",
            "--from",
            "en",
            "--to",
            "de",
            "--backend",
            "fake:expand",
            "--subtitle-mode",
            mode,
            "--out",
            &path,
        ]);
        let output = fs::read_to_string(p.0.join(path)).expect("read exported captions");
        let cues = ut_audio::parse_srt(&output);
        assert_eq!(cues.len() == 3, preserve, "{output}");
        assert_eq!(cues.last().expect("reply").start_ms, 6000);
    }
}

#[test]
fn reject_demo_captions_with_real_backends_and_untrusted_tutor_specs() {
    let p = Profile::new();
    let input = "inputs/interview-sample.wav";
    let out = p.run(
        &[
            "translate",
            input,
            "--to",
            "de",
            "--asr",
            "fake",
            "--backend",
            "index:q4",
            "--out",
            "test.vtt",
            "--json",
        ],
        2,
    );
    assert!(out.contains("Demo captions"));
    assert!(!p.0.join("test.vtt").exists());
    for (flag, value) in [
        ("--tool-budget", "7"),
        ("--tool-budget", "-1"),
        ("--tool-model", "fake"),
        ("--tool-model", "llama-cli:sample.gguf"),
    ] {
        p.run(
            &[
                "tutor",
                "hello",
                "--to",
                "de",
                "--backend",
                "ollama:sample",
                flag,
                value,
            ],
            2,
        );
    }
    p.run(
        &[
            "tutor",
            "hello",
            "--to",
            "de",
            "--backend",
            "ollama:sample",
            "--tool-budget",
        ],
        2,
    );
    let fail = Command::new(env!("CARGO_BIN_EXE_translator"))
        .current_dir(&p.0)
        .env_remove("UT_VOICE_PYTHON")
        .env_remove("UT_VOICE_MODELS")
        .args(["transcribe", input, "--out", "default.vtt", "--json"])
        .output()
        .expect("run");
    assert!(!fail.status.success());
    assert!(String::from_utf8_lossy(&fail.stdout).contains("Parakeet"));
    assert!(!p.0.join("default.vtt").exists());
}

#[test]
fn frozen_studies_resume_repair_and_rank_unique_evidence() {
    let p = Profile::new();
    let put = |name: &str, s: &str| fs::write(p.0.join(name), s).expect("journey fixture");
    fs::create_dir_all(p.0.join("incoming/sub")).expect("journey fixture");
    put("training.txt", "ki no ra");
    put("incoming/a.txt", "\u{feff}ki ra ?? mi");
    put("incoming/b.txt", "ki  ra \n?? mi");
    put("incoming/sub/c.TXT", "ki mi no");
    fs::write(p.0.join("incoming/bad.txt"), [0xff]).expect("journey fixture");
    #[cfg(unix)]
    std::os::unix::fs::symlink(p.0.join("training.txt"), p.0.join("incoming/link.txt"))
        .expect("journey fixture");
    let packet = "p.json";
    p.json(&["explore", "new", packet, "--file", "training.txt"]);
    let anchor = |signal: &str, meaning: &str| {
        p.json(&[
            "explore",
            "anchor",
            packet,
            "--document",
            "1",
            "--line",
            "1",
            "--kind",
            "glossary",
            "--signal",
            signal,
            "--meaning",
            meaning,
        ]);
    };
    anchor("ki", "cloud");
    anchor("ki", "ash");
    anchor("ra", "blue");
    let frozen = fs::read(p.0.join(packet)).expect("journey fixture");
    let run = |extra: &[&str], code| -> Value {
        let args = [
            &[
                "explore",
                "batch",
                packet,
                "--input-dir",
                "incoming",
                "--out-dir",
                "work",
                "--recursive",
                "--json",
            ][..],
            extra,
        ]
        .concat();
        serde_json::from_str(&p.run(&args, code)).expect("journey fixture")
    };
    let first = run(&["--limit", "1"], 4);
    assert_eq!(first["computed"], 1);
    assert_eq!(first["pending"], 2);
    assert_eq!(first["failed"], 1);
    let batch = run(&["--resume"], 4);
    assert_eq!(batch["reused"], 1);
    assert_eq!(batch["duplicates"], 1);
    assert_eq!(batch["damaged"], 1);
    assert_eq!(batch["next_evidence"][0]["status"], "conflict");
    assert_eq!(batch["next_evidence"][0]["documents"], 2);
    assert_eq!(batch["next_evidence"][1]["signal"], "mi");
    let result = p.0.join("work").join(
        first["files"][0]["result"]
            .as_str()
            .expect("journey fixture"),
    );
    fs::write(result, b"partial write").expect("journey fixture");
    put("incoming/bad.txt", "ra no");
    let fixed = run(&["--resume"], 0);
    assert_eq!(fixed["computed"], 2);
    assert_eq!(fixed["reused"], 2);
    assert_eq!(fs::read(p.0.join(packet)).expect("journey fixture"), frozen);
    anchor("no", "on");
    assert_eq!(run(&["--resume"], 0)["reused"], 0);
    p.ok(&[
        "explore",
        "new",
        "restricted.json",
        "--file",
        "training.txt",
        "--no-export",
    ]);
    p.run(
        &[
            "explore",
            "batch",
            "restricted.json",
            "--input-dir",
            "incoming",
            "--out-dir",
            "leak",
        ],
        4,
    );
    assert!(!p.0.join("leak").exists());
    p.run(
        &[
            "explore",
            "batch",
            packet,
            "--input-dir",
            "incoming",
            "--out-dir",
            "work",
        ],
        2,
    );
}

#[test]
fn batch_resume_binds_settings_and_both_hashes_and_survives_bad_first_file() {
    let p = Profile::new();
    fs::create_dir(p.0.join("files")).expect("journey fixture");
    fs::write(p.0.join("files/0.docx"), "bad zip").expect("journey fixture");
    for f in ["a", "b"] {
        fs::write(
            p.0.join(format!("files/{f}.txt")),
            format!("Read this sentence {f}."),
        )
        .expect("journey fixture");
    }
    let batch = |lang: &str, code| -> Value {
        serde_json::from_str(&p.run(
            &[
                "batch",
                "files",
                "--out-dir",
                "results",
                "--backend",
                "fake:glossary",
                "--from",
                "en",
                "--to",
                lang,
                "--limit",
                "1",
                "--resume",
                "--json",
            ],
            code,
        ))
        .expect("journey fixture")
    };
    let first = batch("de", 4);
    assert_eq!(first["failed"], 1, "{first}");
    assert_eq!(first["pending"], 1);
    let next = batch("de", 4);
    assert_eq!(next["reused"], 1);
    assert_eq!(next["pending"], 0);
    fs::remove_file(p.0.join("files/0.docx")).expect("journey fixture");
    let cached = batch("de", 0);
    assert_eq!(cached["reused"], 2);
    let summary: Value = serde_json::from_slice(
        &fs::read(p.0.join("results/.ut-resume/summary.json")).expect("summary"),
    )
    .expect("JSON");
    assert_eq!(summary, cached);
    assert_eq!(cached["files"][0]["job_id"], first["files"][1]["job_id"]);
    fs::write(
        p.0.join(
            cached["files"][0]["output_path"]
                .as_str()
                .expect("journey fixture"),
        ),
        "manual edit",
    )
    .expect("journey fixture");
    assert_eq!(batch("de", 0)["reused"], 1);
    fs::write(p.0.join("files/b.txt"), "Source changed").expect("journey fixture");
    assert_eq!(batch("de", 0)["reused"], 1);
    assert_eq!(batch("es", 0)["reused"], 0);
}

#[test]
fn pattern_studies_round_trip_across_files_and_examples() {
    let p = Profile::new();
    let initial = p.json(&["explore", "patterns", "--example=0", "--save", "start.json"]);
    assert_eq!(initial["wrong"], 2);
    assert!(
        p.ok(&["explore", "patterns", "--example", "1"])
            .contains("3 withheld")
    );
    let split = p.json(&["explore", "patterns", "--example", "2"]);
    assert_eq!(split["matched"], 3);
    assert_eq!(
        p.json(&["explore", "patterns", "--study", "start.json"]),
        initial
    );
    p.run(&["explore", "patterns", "--example", "4"], 2);
    p.run(
        &[
            "explore",
            "patterns",
            "--example",
            "0",
            "--answers",
            "missing",
        ],
        2,
    );
    p.run(&["explore", "patterns", "--example", "0", "--save"], 2);
    p.run(
        &[
            "explore",
            "patterns",
            "--study",
            "start.json",
            "--save",
            "start.json",
        ],
        5,
    );
    assert_eq!(
        p.json(&["explore", "patterns", "--study", "start.json"]),
        initial
    );
    for (name, data) in [
        ("pairs", "\u{feff}a az\nb bz"),
        ("tests", "c\nc\n?"),
        ("key", "c cz"),
    ] {
        fs::write(p.0.join(name), data).expect("write pattern fixture");
    }
    let result = p.json(&[
        "explore",
        "patterns",
        "--examples",
        "pairs",
        "--queries",
        "tests",
        "--answers",
        "key",
    ]);
    assert_eq!(result["matched"], 1);
    assert_eq!(
        result["predictions"].as_array().expect("predictions").len(),
        2
    );
    assert_eq!(result["predictions"][1]["status"], "unreadable");
}

#[test]
fn optional_pattern_mode_persists_and_strict_comparison_remains_available() {
    let p = Profile::new();
    let check = p.json(&[
        "explore",
        "patterns",
        "--example",
        "0",
        "--adaptive",
        "--save",
        "trial.json",
    ]);
    assert_eq!(check["abstained"], 4);
    assert_eq!(
        check,
        p.json(&["explore", "patterns", "--study", "trial.json"])
    );
    assert_eq!(
        p.json(&["explore", "patterns", "--study", "trial.json", "--strict"])["wrong"],
        2
    );
    p.run(
        &[
            "explore",
            "patterns",
            "--example",
            "1",
            "--strict",
            "--adaptive",
        ],
        2,
    );
}

#[test]
fn text_file_checks_include_line_and_keep_whitespace() {
    let p = Profile::new();
    let original = "\u{feff}  The ticket costs 12 euros.  \r\n\t \r\nThe train leaves at 08:21.\n";
    fs::write(p.0.join("source.txt"), original).expect("source");
    let job = p.json(&[
        "translate",
        "source.txt",
        "--out",
        "copy.txt",
        "--from",
        "en",
        "--to",
        "de",
        "--backend",
        "fake:polish-drift",
    ]);
    assert_eq!(job["status"], "completed_with_warnings", "{job}");
    let lines: Vec<_> = job["warnings"]
        .as_array()
        .expect("warnings")
        .iter()
        .filter(|w| w["code"] == "NUMBER_MISMATCH")
        .map(|w| w["locator"]["line_number"].as_u64().expect("line"))
        .collect();
    assert_eq!(lines, [1, 3]);
    assert!(
        job["warnings"]
            .as_array()
            .expect("warnings")
            .iter()
            .all(|w| w.get("detail").is_none())
    );
    let copy = fs::read_to_string(p.0.join("copy.txt")).expect("copy");
    assert!(
        copy.starts_with("\u{feff}  ") && copy.contains("  \r\n\t \r\n") && copy.ends_with('\n')
    );
    assert_eq!(
        fs::read_to_string(p.0.join("source.txt")).expect("intact source"),
        original
    );
}

#[test]
fn compare_existing_files_without_model_or_revealing_contents() {
    let p = Profile::new();
    let a = p.0.join("original.txt");
    let b = p.0.join("translation.txt");
    let args = [
        "review",
        "check",
        "original.txt",
        "translation.txt",
        "--from",
        "en",
        "--to",
        "fi",
    ];
    let src = b"Private ref 87361. Departure at 09:30.";
    fs::write(&a, src).expect("fixture");
    fs::write(&b, "\u{feff}Viite 87361. Lähtö kello 9.30.").expect("translation");
    let equal = p.json(&args);
    assert_eq!(equal["warnings"], serde_json::json!([]));
    fs::write(&b, "Viite 87361. Lähtö kello 9.31.").expect("changed");
    let changed = p.json(&args);
    assert!(!changed.to_string().contains("87361"));
    assert!(
        changed["warnings"]
            .as_array()
            .expect("warnings")
            .iter()
            .any(|w| w["code"] == "NUMBER_MISMATCH")
    );
    assert_eq!(fs::read(&a).expect("read"), src);
    for bad in [vec![0xff], vec![b'Z'; 65537], Vec::new(), vec![0, 0, 0]] {
        fs::write(&b, bad).expect("bad");
        let r = Command::new(env!("CARGO_BIN_EXE_translator"))
            .args(args)
            .arg("--json")
            .current_dir(&p.0)
            .output()
            .expect("run");
        assert!(!r.status.success());
        assert!(!String::from_utf8_lossy(&r.stdout).contains("87361"));
    }
}

#[test]
fn live_captions_replay_commits_only_agreed_words() {
    let p = Profile::new();
    let word = |text: &str, start_ms: u64, end_ms: u64| serde_json::json!({"text":text,"start_ms":start_ms,"end_ms":end_ms});
    let said = [
        word("Take", 100, 350),
        word("the", 350, 500),
        word("bag", 500, 850),
        word("to", 900, 1100),
        word("the", 1150, 1300),
        word("bank.", 1350, 1800),
    ];
    // The first pass hears "bank" where the speaker said "bag".
    let misheard = [said[0].clone(), said[1].clone(), word("bank", 500, 900)];
    let passes = serde_json::json!({"schema_version":1,"passes":[
        {"at_ms":1000,"words":misheard},
        {"at_ms":1500,"words":&said[..4]},
        {"at_ms":2000,"words":said},
        {"at_ms":2500,"words":said}]});
    let save = |name: &str, value: &Value| {
        fs::write(p.0.join(name), value.to_string()).expect("write passes");
    };
    save("passes.json", &passes);
    let two = p.json(&["live-captions", "passes.json"]);
    assert_eq!(two["cues"][0]["text"], "Take the bag to the bank.");
    assert_eq!(two["cues"][0]["revision"], 1);
    assert_eq!(two["cues"][0]["alternatives"][0]["text"], "bank");
    assert_eq!(two["cues"][0]["alternatives"][0]["source"], "earlier pass");
    assert_eq!(two["committed"][2]["committed_at_ms"], 2000);
    let m = &two["metrics"];
    assert_eq!(m["commit_delay_median_ms"], 1075);
    assert_eq!(m["commit_delay_max_ms"], 1200);
    assert_eq!(m["pending_erased"], 1);
    assert_eq!(m["committed_erasure"], 0);
    let one = p.json(&["live-captions", "passes.json", "--n", "1"]);
    assert_eq!(one["cues"][0]["text"], "Take the bank to the bank.");
    assert_eq!(one["metrics"]["late_disagreements"], 3);
    assert_eq!(one["metrics"]["commit_delay_median_ms"], 450);
    let text = p.ok(&["live-captions", "passes.json"]);
    assert!(text.contains("c-0001 r1 [100 to 1800 ms] Take the bag to the bank."));
    assert!(text.contains("also heard: bank (earlier pass)"));
    assert!(text.contains("Commit delay median 1075 ms, max 1200 ms."));
    let help = p.ok(&["--help"]);
    assert!(
        help.contains(
            "translator live-captions <passes.json> [--n 1..4 | --sweep | --syntax-compare"
        )
    );
    assert!(help.contains("translator pdf extract"));

    p.run(&["live-captions"], 2);
    p.run(&["live-captions", "passes.json", "--n", "5"], 2);
    p.run(&["live-captions", "passes.json", "--n", "two"], 2);
    let mut bad = passes.clone();
    bad["passes"][1]["at_ms"] = 1000.into();
    save("same-time.json", &bad);
    bad = passes.clone();
    bad["passes"][0]["speaker"] = "A".into();
    save("unknown-field.json", &bad);
    bad = passes.clone();
    bad["passes"][0]["words"][0]["end_ms"] = 50.into();
    save("backwards-word.json", &bad);
    fs::write(p.0.join("large.json"), vec![b' '; 4 * 1024 * 1024 + 1]).expect("large");
    for (file, reason) in [
        ("same-time.json", "later at_ms"),
        ("unknown-field.json", "unknown field"),
        ("backwards-word.json", "start_ms before end_ms"),
        ("large.json", "under 4 MiB"),
    ] {
        let refused = p.run(&["live-captions", file, "--json"], 4);
        assert!(refused.contains("INVALID_PASSES"), "{file}: {refused}");
        assert!(refused.contains(reason), "{file}: {refused}");
    }
}

#[test]
fn purge_preview_recovers_jobs_separately_and_enforces_all_negative_controls() {
    let p = Profile::new();
    let doc_a = p.0.join("alpha.txt");
    let doc_a2 = p.0.join("alpha2.txt");
    let doc_b = p.0.join("beta.txt");
    let doc_a_bytes = b"First sentence for alpha.\nSecond sentence for alpha.\n";
    let doc_a2_bytes = b"Follow-up synthetic text for alpha.\n";
    let doc_b_bytes = b"Independent synthetic text for beta.\n";
    fs::write(&doc_a, doc_a_bytes).expect("write alpha");
    fs::write(&doc_a2, doc_a2_bytes).expect("write alpha2");
    fs::write(&doc_b, doc_b_bytes).expect("write beta");

    // 1. Two disposable synthetic jobs: alpha fails mid-way, beta succeeds.
    p.run(
        &[
            "translate",
            "alpha.txt",
            "--project",
            "alpha",
            "--from",
            "en",
            "--to",
            "de",
            "--backend",
            "fake:crash-after:1",
            "--out",
            "alpha.de.txt",
            "--json",
        ],
        1,
    );
    p.json(&[
        "translate",
        "beta.txt",
        "--project",
        "beta",
        "--from",
        "en",
        "--to",
        "de",
        "--backend",
        "fake",
        "--out",
        "beta.de.txt",
    ]);

    let jobs_before_resume = p.jobs();
    let jobs_arr = jobs_before_resume.as_array().expect("jobs list");
    assert_eq!(jobs_arr.len(), 2);
    let alpha_job_id = jobs_arr
        .iter()
        .find(|j| j["project_id"] == "alpha")
        .expect("alpha job")["job_id"]
        .as_str()
        .expect("alpha job id")
        .to_string();
    let beta_job_id = jobs_arr
        .iter()
        .find(|j| j["project_id"] == "beta")
        .expect("beta job")["job_id"]
        .as_str()
        .expect("beta job id")
        .to_string();

    // 2. Recover failed job via `jobs resume` without losing either job or original documents.
    let resumed = p.json(&["jobs", "resume", &alpha_job_id, "--backend", "fake"]);
    assert_eq!(resumed["job_id"], alpha_job_id);
    assert!(p.0.join("alpha.de.txt").is_file());
    assert!(p.0.join("beta.de.txt").is_file());
    assert_eq!(p.jobs().as_array().expect("jobs after resume").len(), 2);
    let out_a_bytes = fs::read(p.0.join("alpha.de.txt")).expect("out alpha");
    let out_b_bytes = fs::read(p.0.join("beta.de.txt")).expect("out beta");
    assert_eq!(fs::read(&doc_a).expect("doc_a intact"), doc_a_bytes);
    assert_eq!(fs::read(&doc_b).expect("doc_b intact"), doc_b_bytes);

    // 3. Negative controls: unrequested bare purge, conflicting flags, duplicate flags, non-TTY interactive.
    for invalid in [
        vec!["jobs", "purge", "alpha"],
        vec!["jobs", "purge", "alpha", "--json"],
        vec!["jobs", "purge", "alpha", "--confirm-interactive", "--json"],
        vec![
            "jobs",
            "purge",
            "alpha",
            "--preview",
            "--confirm-token",
            "abc",
            "--json",
        ],
        vec![
            "jobs",
            "purge",
            "alpha",
            "--confirm-token",
            "a",
            "--confirm-token=b",
        ],
        vec!["jobs", "purge", "alpha", "--confirm-token"],
        vec!["jobs", "purge", "alpha", "--dry-run"],
    ] {
        p.run(&invalid, 2);
    }
    assert_eq!(p.jobs().as_array().expect("jobs intact").len(), 2);

    // 4. Negative control: wrong / missing / directory / unsafe DB path creates 0 files.
    let wrong_db = p.0.join("wrong-missing.utdb");
    let wrong_preview = p.run(
        &[
            "jobs",
            "purge",
            "alpha",
            "--preview",
            "--db",
            "wrong-missing.utdb",
            "--json",
        ],
        4,
    );
    assert!(
        wrong_preview.contains("PURGE_DB_PATH_REFUSED"),
        "{wrong_preview}"
    );
    let wrong_confirm = p.run(
        &[
            "jobs",
            "purge",
            "alpha",
            "--confirm-token",
            "deadbeef",
            "--db",
            "wrong-missing.utdb",
            "--json",
        ],
        4,
    );
    assert!(
        wrong_confirm.contains("PURGE_DB_PATH_REFUSED"),
        "{wrong_confirm}"
    );
    assert!(!wrong_db.exists());
    assert!(!p.0.join("wrong-missing.utdb-wal").exists());
    assert!(!p.0.join("wrong-missing.utdb-shm").exists());
    assert!(
        p.run(
            &[
                "jobs",
                "purge",
                "alpha",
                "--preview",
                "--db",
                "inputs",
                "--json"
            ],
            4
        )
        .contains("PURGE_DB_PATH_REFUSED")
    );
    assert!(
        p.run(
            &[
                "jobs",
                "purge",
                "alpha",
                "--preview",
                "--db",
                "../escape.utdb",
                "--json"
            ],
            4
        )
        .contains("PATH_CONFINEMENT_DENIED")
    );

    // 5. Negative control: symlinked DB, symlinked -wal sidecar, and symlinked parent dir.
    let db_file = p.0.join("jobs.utdb");
    let sym_db = p.0.join("sym-jobs.utdb");
    #[cfg(unix)]
    let sym_db_res = std::os::unix::fs::symlink(&db_file, &sym_db);
    #[cfg(windows)]
    let sym_db_res = std::os::windows::fs::symlink_file(&db_file, &sym_db);
    if sym_db_res.is_ok() {
        let out = p.run(
            &[
                "jobs",
                "purge",
                "alpha",
                "--preview",
                "--db",
                "sym-jobs.utdb",
                "--json",
            ],
            4,
        );
        assert!(out.contains("PURGE_SYMLINK_REFUSED"), "{out}");
    }

    let wal_target = p.0.join("wal-decoy.bin");
    fs::write(&wal_target, b"decoy").expect("wal decoy");
    let sym_wal = p.0.join("jobs.utdb-wal");
    let had_wal = sym_wal.exists();
    if !had_wal {
        #[cfg(unix)]
        let sym_wal_res = std::os::unix::fs::symlink(&wal_target, &sym_wal);
        #[cfg(windows)]
        let sym_wal_res = std::os::windows::fs::symlink_file(&wal_target, &sym_wal);
        if sym_wal_res.is_ok() {
            let out = p.run(
                &[
                    "jobs",
                    "purge",
                    "alpha",
                    "--preview",
                    "--db",
                    "jobs.utdb",
                    "--json",
                ],
                4,
            );
            assert!(out.contains("PURGE_SYMLINK_REFUSED"), "{out}");
            let _ = fs::remove_file(&sym_wal);
        }
    }

    // 6. Preview deletion separately and verify changed-selection token refusal.
    let preview_text = p.ok(&["jobs", "purge", "alpha", "--preview"]);
    assert!(preview_text.contains("alpha"), "{preview_text}");
    assert!(preview_text.contains("Retained:"), "{preview_text}");
    assert!(preview_text.contains("--confirm-token"), "{preview_text}");

    let preview_a = p.json(&["jobs", "purge", "alpha", "--preview"]);
    let token_a = preview_a["confirm_token"]
        .as_str()
        .expect("token_a")
        .to_string();
    assert_eq!(preview_a["mode"], "preview");
    assert_eq!(preview_a["preview"]["project_id"], "alpha");
    assert_eq!(preview_a["preview"]["exists"], true);
    assert_eq!(preview_a["preview"]["remove"]["projects"], 1);
    assert_eq!(preview_a["preview"]["remove"]["jobs"], 1);
    assert_eq!(
        preview_a["preview"]["job_ids"],
        serde_json::json!([alpha_job_id])
    );
    assert!(
        preview_a["preview"]["retained"]["other_projects"]
            .as_u64()
            .expect("other_projects")
            >= 1
    );
    assert_eq!(preview_a["preview"]["retained"]["other_jobs"], 1);
    assert_eq!(
        preview_a["preview"]["retained"]["original_source_files_retained"],
        true
    );
    assert!(
        !preview_a["preview"]["consequences"]
            .as_str()
            .expect("consequences")
            .is_empty()
    );
    assert!(
        !preview_a["preview"]["undo_and_retention"]
            .as_str()
            .expect("undo")
            .is_empty()
    );
    assert!(
        preview_a["next_command"]
            .as_str()
            .expect("next_command")
            .contains(&token_a)
    );

    let changed_selection = p.run(
        &[
            "jobs",
            "purge",
            "beta",
            "--confirm-token",
            &token_a,
            "--json",
        ],
        4,
    );
    assert!(
        changed_selection.contains("PURGE_CONFIRMATION_MISMATCH"),
        "{changed_selection}"
    );
    assert_eq!(p.jobs().as_array().expect("both intact").len(), 2);

    // 7. Mutate alpha (add second job) -> old preview token becomes stale and is refused cleanly.
    p.json(&[
        "translate",
        "alpha2.txt",
        "--project",
        "alpha",
        "--from",
        "en",
        "--to",
        "de",
        "--backend",
        "fake",
        "--out",
        "alpha2.de.txt",
    ]);
    let out_a2_bytes = fs::read(p.0.join("alpha2.de.txt")).expect("out alpha2");
    let stale_err = p.run(
        &[
            "jobs",
            "purge",
            "alpha",
            "--confirm-token",
            &token_a,
            "--json",
        ],
        4,
    );
    assert!(
        stale_err.contains("PURGE_CONFIRMATION_MISMATCH"),
        "{stale_err}"
    );
    assert_eq!(p.jobs().as_array().expect("3 jobs intact").len(), 3);

    // 8. Fresh preview & authorized purge removes alpha while retaining beta and original files byte-identical.
    let fresh_a = p.json(&["jobs", "purge", "alpha", "--preview"]);
    let fresh_token_a = fresh_a["confirm_token"]
        .as_str()
        .expect("fresh token")
        .to_string();
    assert_ne!(fresh_token_a, token_a);
    assert_eq!(fresh_a["preview"]["remove"]["jobs"], 2);
    let purged = p.json(&["jobs", "purge", "alpha", "--confirm-token", &fresh_token_a]);
    assert_eq!(purged["ok"], true);
    assert_eq!(purged["purged_project"], "alpha");

    let remaining = p.jobs();
    let remaining_arr = remaining.as_array().expect("remaining jobs");
    assert_eq!(remaining_arr.len(), 1);
    assert_eq!(remaining_arr[0]["job_id"], beta_job_id);
    assert_eq!(remaining_arr[0]["project_id"], "beta");

    assert_eq!(fs::read(&doc_a).expect("doc_a after purge"), doc_a_bytes);
    assert_eq!(fs::read(&doc_a2).expect("doc_a2 after purge"), doc_a2_bytes);
    assert_eq!(fs::read(&doc_b).expect("doc_b after purge"), doc_b_bytes);
    assert_eq!(
        fs::read(p.0.join("alpha.de.txt")).expect("out_a after purge"),
        out_a_bytes
    );
    assert_eq!(
        fs::read(p.0.join("alpha2.de.txt")).expect("out_a2 after purge"),
        out_a2_bytes
    );
    assert_eq!(
        fs::read(p.0.join("beta.de.txt")).expect("out_b after purge"),
        out_b_bytes
    );

    // 9. Post-purge token replay & preview on purged project are both refused.
    let replay_err = p.run(
        &[
            "jobs",
            "purge",
            "alpha",
            "--confirm-token",
            &fresh_token_a,
            "--json",
        ],
        4,
    );
    assert!(
        replay_err.contains("PURGE_PROJECT_NOT_FOUND"),
        "{replay_err}"
    );
    let post_preview_err = p.run(&["jobs", "purge", "alpha", "--preview", "--json"], 4);
    assert!(
        post_preview_err.contains("PURGE_PROJECT_NOT_FOUND"),
        "{post_preview_err}"
    );
}
