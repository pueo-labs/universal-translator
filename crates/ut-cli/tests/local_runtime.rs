//! Deterministic stand-in for local inference. Never contacts an installed daemon.
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::process::Command;
use std::time::{Duration, Instant};

fn service(spec: &str, exchanges: Vec<(&str, String)>, expected: i32) -> String {
    session(&["text", "Review the files"], spec, exchanges, expected)
}

fn session(args: &[&str], spec: &str, exchanges: Vec<(&str, String)>, expected: i32) -> String {
    let socket = TcpListener::bind(("127.0.0.1", 0)).expect("loopback");
    socket.set_nonblocking(true).expect("nonblocking");
    let port = socket.local_addr().expect("addr").port();
    std::thread::scope(|scope| {
        let server = scope.spawn(move || {
            for (expected, response) in exchanges {
                let deadline = Instant::now() + Duration::from_secs(10);
                let mut client = loop {
                    match socket.accept() {
                        Ok((stream, _)) => break stream,
                        Err(e)
                            if e.kind() == std::io::ErrorKind::WouldBlock
                                && Instant::now() < deadline =>
                        {
                            std::thread::sleep(Duration::from_millis(5))
                        }
                        Err(e) => panic!("Expected {expected}: {e}"),
                    }
                };
                client.set_nonblocking(false).expect("blocking client");
                client
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .expect("timeout");
                let mut reader = BufReader::new(&client);
                let mut headers = String::new();
                while !headers.ends_with("\r\n\r\n") {
                    assert!(reader.read_line(&mut headers).expect("header") > 0);
                }
                assert!(headers.starts_with(expected), "{headers}");
                if headers.starts_with("POST") {
                    let len = headers
                        .lines()
                        .find_map(|l| l.strip_prefix("Content-Length: "))
                        .expect("length")
                        .parse()
                        .expect("number");
                    let mut data = vec![0; len];
                    reader.read_exact(&mut data).expect("request");
                    let payload: Value = serde_json::from_slice(&data).expect("json");
                    if expected.contains("chat") {
                        assert!(
                            payload["messages"]
                                .as_array()
                                .is_some_and(|v| !v.is_empty())
                        );
                        assert_eq!(payload["stream"], false);
                        assert_eq!(payload["think"], false);
                        assert!(payload.get("tools").is_none());
                        let message = &payload["messages"][1]["content"];
                        if message
                            .as_str()
                            .is_some_and(|s| s.contains("machine_example"))
                        {
                            let user: Value = serde_json::from_str(message.as_str().expect("user"))
                                .expect("lesson");
                            assert_eq!(user["lesson"]["feedback"], "");
                            assert_eq!(
                                user["automated_references"]["Translate"]["machine_example"],
                                "Prüfen Sie die Dateien"
                            );
                            assert!(user.get("tools").is_none());
                        }
                    } else {
                        assert!(
                            payload["prompt"]
                                .as_str()
                                .expect("prompt")
                                .contains("Review the files")
                        );
                    }
                    if expected.contains("chat") {
                        assert!(
                            payload["options"]["num_predict"]
                                .as_u64()
                                .is_some_and(|n| n <= 1024)
                        );
                    } else if expected.contains("generate") {
                        assert_eq!(payload["stream"], false);
                        assert_eq!(payload["options"]["num_ctx"], 4096);
                    } else {
                        assert_eq!(payload["cache_prompt"], false);
                    }
                }
                client.write_all(response.as_bytes()).expect("reply");
            }
        });
        let out = Command::new(env!("CARGO_BIN_EXE_translator"))
            .env("UT_OLLAMA_PORT", port.to_string())
            .env("UT_OLLAMA_CTX", "4096")
            .args(args)
            .args([
                "--to",
                "de",
                "--backend",
                &spec.replace("PORT", &port.to_string()),
                "--json",
            ])
            .output()
            .expect("CLI");
        server.join().expect("mock server");
        let stdout = String::from_utf8(out.stdout).expect("stdout");
        assert_eq!(out.status.code(), Some(expected), "{stdout}");
        stdout
    })
}
fn reply(code: u16, body: &str) -> String {
    format!(
        "HTTP/1.1 {code} Test\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}
fn chunks(body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{body}\r\n0\r\nProof: yes\r\n\r\n",
        body.len()
    )
}
#[test]
fn loopback_uses_installed_model_only_and_handles_supported_response_types() {
    let tags = reply(200, r#"{"models":[{"name":"sample:latest"}]}"#);
    let response = service(
        "ollama:sample",
        vec![
            ("GET /api/tags", tags.clone()),
            ("POST /api/generate", reply(400, "unsupported think")),
            (
                "POST /api/generate",
                chunks(r#"{"response":"Dateien prüfen"}"#),
            ),
        ],
        0,
    );
    assert!(response.contains("Dateien prüfen"));
    assert!(
        service("ollama:other", vec![("GET /api/tags", tags.clone())], 3).contains("not installed")
    );
    assert!(
        service(
            "ollama:sample",
            vec![
                ("GET /api/tags", tags),
                ("POST /api/generate", reply(200, "{}"))
            ],
            1
        )
        .contains("Missing Ollama translation")
    );
    let result = service(
        "llama-server:PORT",
        vec![
            ("GET /health", reply(200, "{}")),
            (
                "POST /completion",
                chunks(r#"{"content":"Dateien prüfen"}"#),
            ),
        ],
        0,
    );
    assert!(result.contains("Dateien prüfen"));
    assert!(
        service(
            "llama-server:PORT",
            vec![("GET /health", reply(503, "busy"))],
            3
        )
        .contains("unhealthy")
    );
}

#[test]
fn incomplete_local_responses_fail_without_fallback() {
    for raw in [
        "Transfer-Encoding: chunked\r\n\r\n1\r\na!!0\r\n\r\n",
        "Transfer-Encoding: chunked\r\n\r\n1\r\na\r\n0\r\n",
        "Content-Length: 3\r\nContent-Length: 0\r\n\r\n",
        "Transfer-Encoding: chunked\r\nContent-Length: 1\r\n\r\n",
        "Content-Length: unknown\r\n\r\n",
    ] {
        let result = service(
            "ollama:sample",
            vec![("GET /api/tags", format!("HTTP/1.1 200 OK\r\n{raw}"))],
            1,
        );
        assert!(result.contains("HTTP"));
    }
}

fn tags() -> (&'static str, String) {
    (
        "GET /api/tags",
        reply(200, r#"{"models":[{"name":"sample:latest"}]}"#),
    )
}

fn chat(text: &str) -> (&'static str, String) {
    (
        "POST /api/chat",
        reply(
            200,
            &serde_json::json!({"message":{"content":text},"done_reason":"stop"}).to_string(),
        ),
    )
}

#[test]
fn assistant_tools_are_bounded_and_revision_is_distinct_from_translation() {
    let spec = "ollama:sample";
    let joke = session(
        &[
            "joke",
            "Review the files",
            "--audience",
            "friends",
            "--feedback",
            "shorter",
            "--previous",
            "first",
        ],
        spec,
        vec![tags(), chat("A, B, C"), chat("Final joke")],
        0,
    );
    let result: Value = serde_json::from_str(&joke).expect("joke");
    assert_eq!(result["answer"], "Final joke");
    assert_eq!(result["steps"], serde_json::json!(["Draft", "Edit"]));
    let tutor = ["tutor", "Review the files", "--from", "en"];
    let quick = session(
        &["tutor", "Translate this", "--tool-budget", "0"],
        spec,
        vec![tags(), chat("One response")],
        0,
    );
    let one: Value = serde_json::from_str(&quick).expect("direct reply");
    assert_eq!(one["steps"], serde_json::json!([]));
    let assisted = session(
        &[
            "tutor",
            "Review the files",
            "--tool-budget",
            "1",
            "--tool-model",
            "ollama:other",
        ],
        spec,
        vec![
            tags(),
            (
                "GET /api/tags",
                reply(200, r#"{"models":[{"name":"other:latest"}]}"#),
            ),
            (
                "POST /api/generate",
                reply(200, r#"{"response":"Prüfen Sie die Dateien"}"#),
            ),
            chat("Worked example"),
        ],
        0,
    );
    let result: Value = serde_json::from_str(&assisted).expect("budget");
    assert_eq!(result["steps"], serde_json::json!(["Translate"]));
    assert_eq!(result["tutor_tools"]["max_calls"], 1);
    let answer = session(
        &tutor,
        spec,
        vec![
            tags(),
            chat(r#"{"action":"translate","text":"Review the files"}"#),
            (
                "POST /api/generate",
                reply(200, r#"{"response":"Prüfen Sie die Dateien"}"#),
            ),
            chat(r#"{"action":"check","text":"Prüfen Sie die Dateien"}"#),
            chat(r#"{"action":"answer","text":"Try reading this."}"#),
        ],
        0,
    );
    let report: Value = serde_json::from_str(&answer).expect("answer");
    assert_eq!(
        report["steps"],
        serde_json::json!(["Identify", "Translate", "Check"])
    );
    let call = r#"{"action":"identify","text":"Hello"}"#;
    let capped = session(
        &tutor,
        spec,
        vec![tags(), chat(call), chat(call), chat(call), chat("Done")],
        0,
    );
    assert!(capped.contains("Done"));
    assert!(
        session(
            &tutor,
            spec,
            vec![tags(), chat(r#"{"action":"open","text":"file"}"#)],
            1
        )
        .contains("Invalid tutor")
    );
    assert!(
        service(
            spec,
            vec![(
                "GET /api/tags",
                reply(
                    200,
                    r#"{"models":[{"name":"sample:latest","remote_host":"example.org"}]}"#
                )
            )],
            3
        )
        .contains("not installed")
    );
}

#[test]
fn valid_pixels_reach_the_selected_vision_worker_and_are_marked_for_review() {
    let tmp = std::env::temp_dir().join(format!("{}.png", ut_core::JobId::new()));
    let bytes = [
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 4,
        0, 0, 0, 181, 28, 12, 2, 0, 0, 0, 11, 73, 68, 65, 84, 120, 218, 99, 100, 248, 15, 0, 1, 5,
        1, 1, 39, 24, 227, 102, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];
    std::fs::write(&tmp, bytes).expect("fixture");
    ut_engine::vision::validate_png(&bytes).expect("fixture png");
    let file = tmp.to_str().expect("utf8");
    let image = session(
        &["image", file],
        "ollama:sample",
        vec![tags(), chat("Hallo")],
        0,
    );
    let result: Value = serde_json::from_str(&image).expect("result");
    assert_eq!(result["translation"], "Hallo");
    assert_eq!(result["review_required"], true);
    let joke = session(
        &["joke", "--file", file, "--audience", "friends"],
        "ollama:sample",
        vec![tags(), chat("options"), chat("a joke")],
        0,
    );
    assert!(joke.contains("a joke"));
    std::fs::remove_file(tmp).expect("remove fixture");
}

#[test]
fn comedy_formats_preserve_the_brief_and_separate_spoken_lines() {
    let run = |kind: &str, replies: Vec<&str>, expected| {
        let mut exchanges = vec![tags()];
        exchanges.extend(replies.into_iter().map(chat));
        let out = session(
            &[
                "comedy",
                "ten minutes",
                "--audience",
                "coworkers",
                "--format",
                kind,
                "--keep",
                "10",
            ],
            "ollama:sample",
            exchanges,
            expected,
        );
        serde_json::from_str::<Value>(&out).expect("answer")
    };
    assert_eq!(
        run("angles", vec![r#"["10","B","C"]"#], 0)["answer"],
        "10\n\nB\n\nC"
    );
    assert_eq!(run("adapt", vec![r#"["10","B"]"#], 0)["answer"], "10\nB");
    assert_eq!(
        run("dialogue", vec![r#"["10","B","C","D","E","F"]"#], 0)["answer"],
        "A: 10\nB: B\nA: C\nB: D\nA: E\nB: F"
    );
    assert!(
        run("adapt", vec![r#"["A","B"]"#, r#"["A","B"]"#], 1)["error"]
            .as_str()
            .expect("valid comedy fixture")
            .contains("omitted")
    );
    let plan = r#"["intro","reveal","roster","switch","callback"]"#;
    let first = r#"["10","2","3","4","5","6","7","8"]"#;
    let last = r#"["a","b","c","d","e","f","g","end"]"#;
    let minute = run("minute", vec![plan, last, first], 0);
    assert_eq!(minute["steps"][1], "Retry part 1");
    assert!(
        !minute["answer"]
            .as_str()
            .expect("valid comedy fixture")
            .contains("intro")
    );
    let full = run(
        "set",
        vec![
            plan,
            first,
            first,
            r#"["a","b","c","d","e","f","g","middle"]"#,
            r#"["a","b","c","d","e","f","g","later"]"#,
            r#"["a","b","c","d","e","f","g","almost"]"#,
            last,
        ],
        0,
    );
    assert_eq!(
        full["answer"]
            .as_str()
            .expect("valid comedy fixture")
            .split("\n\n")
            .count(),
        5
    );
    assert_eq!(full["steps"][2], "Retry part 2");
    assert!(
        run("set", vec![plan, first, first, first], 1)["error"]
            .as_str()
            .expect("valid comedy fixture")
            .contains("Repeated ending")
    );
    // Keep phrase inside {display|reading} should succeed, and short formats retry once on omission.
    let annotated = run("adapt", vec![r#"["A","B"]"#, r#"["{10|じゅっ}分","B"]"#], 0);
    assert_eq!(
        annotated["steps"],
        serde_json::json!(["Draft", "Retry draft"])
    );
    assert_eq!(annotated["answer"], "{10|じゅっ}分\nB");
}

#[test]
fn comedy_check_runs_offline_on_utset_and_plain_scripts() {
    let utset = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("docs")
        .join("examples")
        .join("office-lights.utset");
    let ok = Command::new(env!("CARGO_BIN_EXE_translator"))
        .args(["comedy", "check", utset.to_str().expect("path"), "--json"])
        .output()
        .expect("run comedy check");
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    let report: Value = serde_json::from_slice(&ok.stdout).expect("json");
    assert_eq!(report["beats_count"], 4);
    assert_eq!(report["required_phrase_present"], true);
    assert_eq!(report["warnings"], serde_json::json!([]));

    let dir = std::env::temp_dir().join(format!("ut-comedy-check-{}", ut_core::JobId::new()));
    std::fs::create_dir_all(&dir).expect("mkdir");
    let bad_script = dir.join("script.txt");
    std::fs::write(&bad_script, "十分間動かないと消える。\n（笑）\n").expect("write");
    let warn = Command::new(env!("CARGO_BIN_EXE_translator"))
        .args([
            "comedy",
            "check",
            bad_script.to_str().expect("path"),
            "--keep",
            "スイッチ",
            "--setup",
            "電気",
            "--json",
        ])
        .output()
        .expect("run check");
    assert!(warn.status.success());
    let warn_json: Value = serde_json::from_slice(&warn.stdout).expect("json");
    let codes: Vec<_> = warn_json["warnings"]
        .as_array()
        .expect("warnings")
        .iter()
        .filter_map(|w| w["code"].as_str())
        .collect();
    assert!(codes.contains(&"READING_TRAP"));
    assert!(codes.contains(&"STAGE_DIRECTION"));
    assert!(codes.contains(&"REQUIRED_PHRASE_MISSING"));
    assert!(codes.contains(&"CALLBACK_MISSING"));

    let syntax_err = dir.join("bad.txt");
    std::fs::write(&syntax_err, "[9999] invalid pause").expect("write");
    let fail = Command::new(env!("CARGO_BIN_EXE_translator"))
        .args([
            "comedy",
            "check",
            syntax_err.to_str().expect("path"),
            "--json",
        ])
        .output()
        .expect("fail check");
    assert_eq!(fail.status.code(), Some(2));

    let v1 = dir.join("v1.txt");
    let v2 = dir.join("v2.txt");
    std::fs::write(
        &v1,
        "A: 手を振る係を雇った。\n[180] B: なんで？\nA: じゃあ手を振る係でいいじゃん。\n",
    )
    .expect("write v1");
    std::fs::write(
        &v2,
        "A: 手を振る係を雇った。\n[450] B: なんで？\nA: お疲れ様。\n",
    )
    .expect("write v2");
    let diff = Command::new(env!("CARGO_BIN_EXE_translator"))
        .args([
            "comedy",
            "diff",
            v1.to_str().expect("v1"),
            v2.to_str().expect("v2"),
            "--setup",
            "手を振る",
            "--dialogue",
            "--json",
        ])
        .output()
        .expect("run comedy diff");
    assert!(
        diff.status.success(),
        "{}",
        String::from_utf8_lossy(&diff.stderr)
    );
    let diff_json: Value = serde_json::from_slice(&diff.stdout).expect("diff json");
    assert_eq!(diff_json["unchanged_count"], 1);
    assert_eq!(diff_json["retimed_count"], 1);
    assert_eq!(diff_json["reworded_count"], 1);
    assert_eq!(diff_json["reusable_audio_beats"], 2);
    assert_eq!(diff_json["rerender_audio_beats"], 1);
    assert_eq!(diff_json["callback_warning"]["code"], "CALLBACK_BROKEN");

    let _ = std::fs::remove_dir_all(&dir);
}
