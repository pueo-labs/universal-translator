mod support;
use support::ScratchDir;

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::{Value, json};
use ut_core::sha256_bytes;

fn bin_path() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_translator"))
}

fn http_request(
    addr: &str,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    body: Option<&str>,
) -> (u16, String) {
    let mut stream = TcpStream::connect(addr).expect("connect loopback");
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(15)))
        .expect("read timeout");
    let body_bytes = body.map(str::as_bytes).unwrap_or(&[]);
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: {}\r\n",
        body_bytes.len()
    );
    if body.is_some() {
        req.push_str("Content-Type: application/json\r\n");
    }
    if let Some(tok) = bearer {
        req.push_str(&format!("Authorization: Bearer {tok}\r\n"));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).expect("write header");
    if !body_bytes.is_empty() {
        stream.write_all(body_bytes).expect("write body");
    }
    stream.flush().expect("flush");

    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).expect("read http response");
    let full = String::from_utf8(raw).expect("utf8 http response");
    let (head, resp_body) = full
        .split_once("\r\n\r\n")
        .or_else(|| full.split_once("\n\n"))
        .expect("http separator");
    let status_line = head.lines().next().expect("status line");
    let code: u16 = status_line
        .split_whitespace()
        .nth(1)
        .expect("status code")
        .parse()
        .expect("parse status");
    (code, resp_body.to_string())
}

#[test]
fn serve_self_test_and_manifest_create_verify_sha256() {
    let scratch = ScratchDir::new("srv-manifest");
    let out = Command::new(bin_path())
        .args(["serve", "--self-test", "--json"])
        .output()
        .expect("run self-test");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["abi_version"], 1);
    assert_eq!(report["network_egress"], "denied");
    assert_eq!(report["bind_policy"], "loopback_only");
    assert_eq!(report["check_kind"], "self-test");
    assert_eq!(report["checks"]["idempotency_replay"], true);
    assert_eq!(report["checks"]["destructive_method_refused"], true);
    assert_eq!(report["checks"]["deadline_enforced"], true);

    let src = scratch.path().join("source.txt");
    let tgt = scratch.path().join("target.de.txt");
    let manifest = scratch.path().join("run.manifest.json");
    fs::write(&src, b"Hello local pipeline.\n").expect("write src");
    fs::write(&tgt, b"[FAKE->de] Hello local pipeline.\n").expect("write tgt");

    let m_out = Command::new(bin_path())
        .args([
            "manifest",
            "create",
            &src.to_string_lossy(),
            "--out",
            &tgt.to_string_lossy(),
            "--manifest",
            &manifest.to_string_lossy(),
            "--model-file",
            &src.to_string_lossy(),
            "--langpack",
            &tgt.to_string_lossy(),
            "--receipt-file",
            &src.to_string_lossy(),
            "--seed",
            "42",
            "--json",
        ])
        .output()
        .expect("run manifest create");
    assert!(
        m_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&m_out.stderr)
    );
    let doc: Value = serde_json::from_str(&fs::read_to_string(&manifest).expect("read manifest"))
        .expect("manifest json");
    assert_eq!(doc["manifest_kind"], "ut-run-manifest.v1");
    assert_eq!(doc["seed"], 42);
    assert_eq!(
        doc["binary_sha256"],
        ut_core::sha256_file(&bin_path()).expect("hash").to_string()
    );
    assert_eq!(doc["model_sha256"], doc["inputs"][0]["sha256"]);
    assert_eq!(doc["receipt_sha256"], doc["source_sha256"]);
    assert_eq!(doc["pack_sha256"], doc["outputs"][0]["sha256"]);
    assert_eq!(
        doc["inputs"][0]["sha256"],
        sha256_bytes(b"Hello local pipeline.\n").to_string()
    );
    assert_eq!(
        doc["outputs"][0]["sha256"],
        sha256_bytes(b"[FAKE->de] Hello local pipeline.\n").to_string()
    );

    // Must refuse overwrite collision on existing manifest.
    let collide = Command::new(bin_path())
        .args([
            "manifest",
            "create",
            &src.to_string_lossy(),
            "--manifest",
            &manifest.to_string_lossy(),
        ])
        .output()
        .expect("run manifest collide");
    assert!(!collide.status.success());
}

#[test]
fn serve_stdio_handles_rpc_idempotency_deadline_refusals_and_otel() {
    let scratch = ScratchDir::new("srv-stdio");
    let otel = scratch.path().join("spans.jsonl");

    let requests = [
        json!({"jsonrpc": "2.0", "id": 1, "method": "healthz"}).to_string(),
        json!({"jsonrpc": "2.0", "id": 2, "method": "translate.text", "params": {"text": "Offline test.", "from": "en", "to": "de", "backend": "fake"}, "idempotency_key": "k-1", "project_id": "mission-a"}).to_string(),
        json!({"jsonrpc": "2.0", "id": 3, "method": "translate.text", "params": {"text": "Offline test.", "from": "en", "to": "de", "backend": "fake"}, "idempotency_key": "k-1", "project_id": "mission-a"}).to_string(),
        json!({"jsonrpc": "2.0", "id": 4, "method": "detect", "params": {"text": "Hi"}, "deadline_ms": 0}).to_string(),
        json!({"jsonrpc": "2.0", "id": 5, "method": "jobs.purge", "params": {"project_id": "x"}}).to_string(),
        json!({"jsonrpc": "2.0", "id": 6, "method": "conllu.inspect", "params": {"text": "# sent_id = s1\n1\tVolo\tvolo\tNOUN\t_\t_\t0\troot\t_\t_\n\n"}}).to_string(),
        "{not-json".to_string(),
    ];

    let mut child = Command::new(bin_path())
        .args(["serve", "--stdio", "--otel-jsonl", &otel.to_string_lossy()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn stdio");
    {
        let mut stdin = child.stdin.take().expect("stdin");
        for line in &requests {
            writeln!(stdin, "{line}").expect("write rpc");
        }
    }
    let out = child.wait_with_output().expect("wait stdio");
    assert!(out.status.success());

    let lines: Vec<Value> = String::from_utf8(out.stdout)
        .expect("utf8")
        .lines()
        .map(|l| serde_json::from_str(l).expect("rpc resp json"))
        .collect();
    assert_eq!(lines.len(), 7);
    assert_eq!(lines[0]["result"]["status"], "ok");
    assert_eq!(lines[1]["idempotency_replay"], false);
    assert_eq!(lines[2]["idempotency_replay"], true);
    assert_eq!(lines[2]["result"], lines[1]["result"]);
    assert_eq!(lines[3]["error"]["status"], "DEADLINE_EXCEEDED");
    assert_eq!(lines[4]["error"]["status"], "METHOD_NOT_ALLOWED");
    assert_eq!(lines[5]["result"]["valid"], true);
    assert_eq!(lines[6]["error"]["code"], -32700);

    let span_raw = fs::read_to_string(&otel).expect("read otel");
    let spans: Vec<Value> = span_raw
        .lines()
        .map(|l| serde_json::from_str(l).expect("span json"))
        .collect();
    assert_eq!(spans.len(), 7);
    assert_eq!(spans[1]["project_id"], "mission-a");
    assert_eq!(spans[1]["network_egress"], "denied");
    assert_eq!(spans[1]["status"], "OK");
    assert_eq!(spans[4]["status"], "ERROR");
}

#[test]
fn parallel_rpc_handles_overload_duplicate_keys_cancellation_and_recovery() {
    struct Server(std::process::Child);
    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let mut daemon = Server(
        Command::new(bin_path())
            .env("UT_TEST_TOKEN", "offline-test")
            .args([
                "serve",
                "--loopback",
                "127.0.0.1:0",
                "--token-env",
                "UT_TEST_TOKEN",
                "--workers",
                "2",
                "--max-input-bytes",
                "128",
                "--backend",
                "fake:slow:10000",
            ])
            .stdout(Stdio::piped())
            .spawn()
            .expect("start daemon"),
    );
    let mut banner = String::new();
    BufReader::new(daemon.0.stdout.take().expect("stdout"))
        .read_line(&mut banner)
        .expect("banner");
    let ready: Value = serde_json::from_str(&banner).expect("ready JSON");
    assert_eq!(ready["workers"], 2);
    assert_eq!(ready["max_input_bytes"], 128);
    let addr = ready["addr"].as_str().expect("address");
    let call = |request: Value| {
        let (status, body) = http_request(
            addr,
            "POST",
            "/v1/rpc",
            Some("offline-test"),
            Some(&request.to_string()),
        );
        assert_eq!(status, 200, "{body}");
        serde_json::from_str::<Value>(&body).expect("RPC JSON")
    };
    let slow = |project: &str, text: &str| {
        json!({
            "jsonrpc":"2.0","id":project,"project_id":project,"method":"translate.text",
            "idempotency_key":"shared","params":{"text":text,"from":"en","to":"de"}
        })
    };
    let cancel = |project: &str| {
        json!({
            "jsonrpc":"2.0","id":9,"method":"request.cancel","project_id":project,
            "params":{"method":"translate.text","idempotency_key":"shared"}
        })
    };
    assert_eq!(
        call(slow("a", &"a".repeat(160)))["error"]["status"],
        "BUDGET_EXHAUSTED"
    );
    std::thread::scope(|scope| {
        // Submit each key twice. The duplicate response proves its original
        // is running without a polling request competing for the second slot.
        let (send, replies) = std::sync::mpsc::channel::<(&str, Value)>();
        let receive = |expected: &str| {
            let (project, reply) = replies
                .recv_timeout(std::time::Duration::from_secs(8))
                .expect("receive RPC response");
            assert_eq!(reply["error"]["status"], expected, "{project}: {reply}");
            project
        };
        // Stage the two pairs so that even if the listener runs before
        // its handlers, a burst fits the three-entry connection queue.
        for (project, text) in [("a", "First"), ("b", "Second")] {
            for _ in 0..2 {
                let send = send.clone();
                scope.spawn(move || {
                    let reply = call(slow(project, text));
                    send.send((project, reply)).expect("send RPC response");
                });
            }
            assert_eq!(receive("IN_PROGRESS"), project);
        }
        drop(send);
        assert_eq!(
            call(json!({"jsonrpc":"2.0","id":0,"method":"version"}))["error"]["status"],
            "OVERLOAD"
        );
        assert_eq!(
            http_request(addr, "GET", "/readyz", Some("offline-test"), None).0,
            200
        );
        assert_eq!(call(slow("a", "First"))["error"]["status"], "IN_PROGRESS");
        assert_eq!(
            call(slow("a", "Change"))["error"]["status"],
            "IDEMPOTENCY_CONFLICT"
        );
        assert_eq!(call(cancel("other"))["result"]["cancel_requested"], false);
        assert_eq!(
            http_request(
                addr,
                "POST",
                "/v1/rpc",
                None,
                Some(&cancel("a").to_string())
            )
            .0,
            401
        );
        assert_eq!(call(cancel("a"))["result"]["cancel_requested"], true);
        assert_eq!(receive("CANCELLED"), "a");
        assert_eq!(call(cancel("a"))["result"]["cancel_requested"], false);
        assert_eq!(call(slow("b", "Second"))["error"]["status"], "IN_PROGRESS");
        assert_eq!(call(cancel("b"))["result"]["cancel_requested"], true);
        assert_eq!(receive("CANCELLED"), "b");
    });
    let mut retry = slow("a", "Change");
    retry["deadline_ms"] = json!(5);
    assert_eq!(call(retry)["error"]["status"], "DEADLINE_EXCEEDED");
    assert_eq!(
        call(json!({"jsonrpc":"2.0","id":1,"method":"version"}))["result"]["abi_version"],
        1
    );
}

#[test]
fn service_limits_are_validated_before_listening() {
    for flags in [
        &["--loopback", "127.0.0.1:0", "--workers", "0"][..],
        &["--loopback", "127.0.0.1:0", "--workers=17"],
        &["--stdio", "--workers", "2"],
        &["--stdio", "--max-input-bytes", "65537"],
        &["--stdio", "--max-input-bytes", "0"],
        &["--stdio", "--max-input-bytes"],
        &[
            "--stdio",
            "--max-input-bytes",
            "1",
            "--max-input-bytes",
            "2",
        ],
    ] {
        let output = Command::new(bin_path())
            .arg("serve")
            .args(flags)
            .output()
            .expect("serve");
        assert!(!output.status.success(), "{flags:?}");
    }
}

#[test]
fn serve_loopback_refuses_non_loopback_and_enforces_bearer_auth() {
    let refused = Command::new(bin_path())
        .args(["serve", "--loopback", "0.0.0.0:9999"])
        .output()
        .expect("run non-loopback");
    assert!(!refused.status.success());
    let err_txt = String::from_utf8_lossy(&refused.stderr);
    assert!(
        err_txt.contains("NON_LOOPBACK_REFUSED"),
        "expected NON_LOOPBACK_REFUSED, got: {err_txt}"
    );

    let mut child = Command::new(bin_path())
        .env("UT_TEST_SVC_TOKEN", "top-secret-loopback-token")
        .args([
            "serve",
            "--loopback",
            "127.0.0.1:0",
            "--token-env",
            "UT_TEST_SVC_TOKEN",
            "--max-requests",
            "5",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn loopback");

    let mut stdout_reader = BufReader::new(child.stdout.take().expect("stdout"));
    let mut ready_line = String::new();
    stdout_reader
        .read_line(&mut ready_line)
        .expect("ready line");
    let ready: Value = serde_json::from_str(ready_line.trim()).expect("ready json");
    assert_eq!(ready["status"], "listening");
    let addr = ready["addr"].as_str().expect("addr").to_string();

    // 1. Missing bearer -> 401
    let (c1, _) = http_request(&addr, "GET", "/healthz", None, None);
    assert_eq!(c1, 401);

    // 2. Wrong bearer -> 401
    let (c2, _) = http_request(&addr, "GET", "/healthz", Some("wrong"), None);
    assert_eq!(c2, 401);

    // 3. Valid bearer GET /healthz -> 200
    let (c3, b3) = http_request(
        &addr,
        "GET",
        "/healthz",
        Some("top-secret-loopback-token"),
        None,
    );
    assert_eq!(c3, 200);
    let h: Value = serde_json::from_str(&b3).expect("health json");
    assert_eq!(h["status"], "ok");

    // 4. Valid bearer GET /v1/openapi.json -> 200
    let (c4, b4) = http_request(
        &addr,
        "GET",
        "/v1/openapi.json",
        Some("top-secret-loopback-token"),
        None,
    );
    assert_eq!(c4, 200);
    let oa: Value = serde_json::from_str(&b4).expect("openapi json");
    assert_eq!(oa["openapi"], "3.1.0");
    for (path, verb) in [("/healthz", "get"), ("/readyz", "get"), ("/v1/rpc", "post")] {
        let reference = oa["paths"][path][verb]["responses"]["200"]["content"]["application/json"]
            ["schema"]["$ref"]
            .as_str()
            .expect("response schema reference");
        let pointer = reference.strip_prefix('#').expect("offline schema");
        assert_eq!(
            oa.pointer(pointer).expect("embedded schema")["type"],
            "object"
        );
    }

    // 5. Valid bearer POST /v1/rpc -> 200
    let rpc_req = json!({"jsonrpc": "2.0", "id": 9, "method": "version"}).to_string();
    let (c5, b5) = http_request(
        &addr,
        "POST",
        "/v1/rpc",
        Some("top-secret-loopback-token"),
        Some(&rpc_req),
    );
    assert_eq!(c5, 200);
    let env: Value = serde_json::from_str(&b5).expect("rpc env");
    assert_eq!(env["result"]["abi_version"], 1);
    assert_eq!(env["result"]["network_egress"], "denied");

    let status = child.wait().expect("wait loopback");
    assert!(status.success());
}

#[test]
fn serve_native_ipc_uses_private_endpoint_and_rejects_collisions() {
    #[cfg(windows)]
    let endpoint = format!("ut-test-{}", ut_core::JobId::new());
    #[cfg(unix)]
    let scratch = ScratchDir::new("ipc");
    #[cfg(unix)]
    let endpoint = scratch.path().join("ut.sock").display().to_string();
    let mut child = Command::new(bin_path())
        .args(["serve", "--ipc", &endpoint, "--max-requests", "1"])
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn");
    let mut line = String::new();
    BufReader::new(child.stdout.take().expect("banner"))
        .read_line(&mut line)
        .expect("read");
    let ready: Value = serde_json::from_str(&line).expect("native listener");
    assert_eq!(ready["status"], "listening");
    let addr = ready["addr"].as_str().expect("endpoint");
    assert!(
        !Command::new(bin_path())
            .args(["serve", "--ipc", &endpoint])
            .output()
            .expect("second bind")
            .status
            .success()
    );
    #[cfg(unix)]
    let mut channel = {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(fs::metadata(addr).expect("socket").mode() & 0o777, 0o600);
        std::os::unix::net::UnixStream::connect(addr).expect("connect")
    };
    #[cfg(windows)]
    let mut channel = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(addr)
        .expect("connect pipe");
    writeln!(
        channel,
        "{}",
        json!({"jsonrpc":"2.0","id":11,"method":"version"})
    )
    .expect("write");
    line.clear();
    BufReader::new(channel)
        .read_line(&mut line)
        .expect("read reply");
    let reply: Value = serde_json::from_str(&line).expect("RPC response");
    assert_eq!(reply["id"], 11);
    assert_eq!(reply["result"]["abi_version"], 1);
    assert!(child.wait().expect("shutdown").success());
    #[cfg(unix)]
    assert!(!scratch.path().join("ut.sock").exists());
}

#[test]
fn refuses_ignored_auth_and_ephemeral_disk_logging() {
    for args in [
        ["--json", "--token-env", "TOKEN"],
        ["--ephemeral", "--otel-jsonl", "spans.jsonl"],
    ] {
        let result = Command::new(bin_path())
            .args(["serve", "--self-test"])
            .args(args)
            .output()
            .expect("conflict");
        assert!(!result.status.success());
    }
}

#[test]
fn manifest_verify_full_pass_and_honest_partial_disclosure() {
    let scratch = ScratchDir::new("manifest-verify-pass");
    let src = scratch.path().join("source.txt");
    let out_file = scratch.path().join("output.de.txt");
    let model = scratch.path().join("weights.gguf");
    let langpack = scratch.path().join("pack.json");
    let receipt = scratch.path().join("receipt.json");
    let manifest = scratch.path().join("run.manifest.json");

    fs::write(&src, b"Source text for reproducible run.\n").expect("write src");
    fs::write(&out_file, b"Translated text for reproducible run.\n").expect("write out");
    fs::write(&model, b"GGUF-synthetic-weights-bytes-0123456789").expect("write model");
    fs::write(
        &langpack,
        b"{\"schema_version\":1,\"name\":\"demo-pack\"}\n",
    )
    .expect("write langpack");
    fs::write(&receipt, b"{\"schema_version\":1,\"status\":\"ok\"}\n").expect("write receipt");

    let create = Command::new(bin_path())
        .args([
            "manifest",
            "create",
            &src.to_string_lossy(),
            "--out",
            &out_file.to_string_lossy(),
            "--manifest",
            &manifest.to_string_lossy(),
            "--model-file",
            &model.to_string_lossy(),
            "--langpack",
            &langpack.to_string_lossy(),
            "--receipt-file",
            &receipt.to_string_lossy(),
            "--seed",
            "7",
            "--json",
        ])
        .output()
        .expect("manifest create");
    assert!(
        create.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&create.stderr)
    );

    // 1. Full offline verification with all artifacts and --check-binary.
    let full = Command::new(bin_path())
        .args([
            "manifest",
            "verify",
            &manifest.to_string_lossy(),
            "--source",
            &src.to_string_lossy(),
            "--out",
            &out_file.to_string_lossy(),
            "--model-file",
            &model.to_string_lossy(),
            "--langpack",
            &langpack.to_string_lossy(),
            "--receipt-file",
            &receipt.to_string_lossy(),
            "--check-binary",
            "--json",
        ])
        .output()
        .expect("manifest verify full");
    assert!(
        full.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&full.stdout),
        String::from_utf8_lossy(&full.stderr)
    );
    let report: Value = serde_json::from_slice(&full.stdout).expect("verify json");
    assert_eq!(report["status"], "verified");
    assert_eq!(report["manifest_kind"], "ut-run-manifest.v1");
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["binary_checked"], true);
    let verified = report["verified_artifacts"]
        .as_array()
        .expect("verified array");
    assert_eq!(verified.len(), 6);
    let names: Vec<&str> = verified
        .iter()
        .filter_map(|v| v["artifact"].as_str())
        .collect();
    assert_eq!(
        names,
        vec!["source", "output", "model", "langpack", "receipt", "binary"]
    );
    assert_eq!(
        report["unverified_declared_artifacts"]
            .as_array()
            .expect("unverified array")
            .len(),
        0
    );

    // 2. Without optional files: must honestly disclose all 6 declared hashes as unverified.
    let structural = Command::new(bin_path())
        .args(["manifest", "verify", &manifest.to_string_lossy(), "--json"])
        .output()
        .expect("manifest verify structural");
    assert!(structural.status.success());
    let structural_doc: Value = serde_json::from_slice(&structural.stdout).expect("json");
    assert_eq!(structural_doc["status"], "verified");
    assert_eq!(structural_doc["binary_checked"], false);
    assert_eq!(
        structural_doc["verified_artifacts"]
            .as_array()
            .expect("verified")
            .len(),
        0
    );
    let unverified: Vec<&str> = structural_doc["unverified_declared_artifacts"]
        .as_array()
        .expect("unverified")
        .iter()
        .filter_map(|v| v["artifact"].as_str())
        .collect();
    assert_eq!(
        unverified,
        vec!["source", "output", "model", "langpack", "receipt", "binary"]
    );

    // 3. Partial verification (--source only): separates verified from declared-only.
    let partial = Command::new(bin_path())
        .args([
            "manifest",
            "verify",
            &manifest.to_string_lossy(),
            "--source",
            &src.to_string_lossy(),
            "--json",
        ])
        .output()
        .expect("manifest verify partial");
    assert!(partial.status.success());
    let partial_doc: Value = serde_json::from_slice(&partial.stdout).expect("json");
    assert_eq!(partial_doc["status"], "verified");
    assert_eq!(partial_doc["binary_checked"], false);
    assert_eq!(
        partial_doc["verified_artifacts"]
            .as_array()
            .expect("verified")
            .len(),
        1
    );
    assert_eq!(partial_doc["verified_artifacts"][0]["artifact"], "source");
    assert_eq!(
        partial_doc["unverified_declared_artifacts"]
            .as_array()
            .expect("unverified")
            .len(),
        5
    );

    // 4. Text mode explicitly distinguishes verified on disk vs declared-only.
    let text_out = Command::new(bin_path())
        .args(["manifest", "verify", &manifest.to_string_lossy()])
        .output()
        .expect("manifest verify text");
    assert!(text_out.status.success());
    let stdout = String::from_utf8_lossy(&text_out.stdout);
    assert!(stdout.contains("verified on disk: none"), "got: {stdout}");
    assert!(
        stdout.contains(
            "declared-only, not checked on disk: source, output, model, langpack, receipt, binary"
        ),
        "got: {stdout}"
    );
}

#[test]
fn manifest_verify_fails_closed_on_single_byte_tamper() {
    let scratch = ScratchDir::new("manifest-verify-tamper");
    let src = scratch.path().join("source.txt");
    let out_file = scratch.path().join("output.de.txt");
    let model = scratch.path().join("weights.gguf");
    let langpack = scratch.path().join("pack.json");
    let receipt = scratch.path().join("receipt.json");
    let manifest = scratch.path().join("run.manifest.json");

    fs::write(&src, b"Alpha line 1.\n").expect("write src");
    fs::write(&out_file, b"Beta line 1.\n").expect("write out");
    fs::write(&model, b"model-weights-v1").expect("write model");
    fs::write(&langpack, b"{\"pack\":1}\n").expect("write pack");
    fs::write(&receipt, b"{\"receipt\":1}\n").expect("write receipt");

    let create = Command::new(bin_path())
        .args([
            "manifest",
            "create",
            &src.to_string_lossy(),
            "--out",
            &out_file.to_string_lossy(),
            "--manifest",
            &manifest.to_string_lossy(),
            "--model-file",
            &model.to_string_lossy(),
            "--langpack",
            &langpack.to_string_lossy(),
            "--receipt-file",
            &receipt.to_string_lossy(),
        ])
        .output()
        .expect("manifest create");
    assert!(create.status.success());

    for (idx, (flag, original)) in [
        ("--source", &src),
        ("--out", &out_file),
        ("--model-file", &model),
        ("--langpack", &langpack),
        ("--receipt-file", &receipt),
    ]
    .into_iter()
    .enumerate()
    {
        let mut bytes = fs::read(original).expect("read original");
        bytes[0] ^= 0x01;
        let tampered = scratch.path().join(format!("tampered-{idx}.bin"));
        fs::write(&tampered, &bytes).expect("write tampered");

        let res = Command::new(bin_path())
            .args([
                "manifest",
                "verify",
                &manifest.to_string_lossy(),
                flag,
                &tampered.to_string_lossy(),
                "--json",
            ])
            .output()
            .expect("verify tampered");
        assert!(
            !res.status.success(),
            "single-byte tamper via {flag} must fail closed"
        );
        let doc: Value = serde_json::from_slice(&res.stdout).expect("failure json");
        assert_eq!(doc["status"], "failed");
        assert_eq!(doc["ok"], false);
        assert_eq!(doc["failures"][0]["code"], "DIGEST_MISMATCH");
    }

    // Tampered binary_sha256 must fail --check-binary.
    let mut doc: Value =
        serde_json::from_str(&fs::read_to_string(&manifest).expect("read")).expect("json");
    doc["binary_sha256"] = json!("0".repeat(64));
    let bad_bin_manifest = scratch.path().join("bad-bin.manifest.json");
    fs::write(
        &bad_bin_manifest,
        serde_json::to_string_pretty(&doc).expect("ser"),
    )
    .expect("write bad bin");
    let res = Command::new(bin_path())
        .args([
            "manifest",
            "verify",
            &bad_bin_manifest.to_string_lossy(),
            "--check-binary",
            "--json",
        ])
        .output()
        .expect("verify bad bin");
    assert!(!res.status.success());
    let fail_doc: Value = serde_json::from_slice(&res.stdout).expect("json");
    assert_eq!(fail_doc["status"], "failed");
    assert_eq!(fail_doc["binary_checked"], false);
    assert_eq!(fail_doc["failures"][0]["code"], "DIGEST_MISMATCH");
}

#[test]
fn manifest_verify_fails_closed_on_contract_violations_missing_digests_and_non_regular_paths() {
    let scratch = ScratchDir::new("manifest-verify-contract");
    let src = scratch.path().join("source.txt");
    let extra = scratch.path().join("extra.bin");
    let minimal_manifest = scratch.path().join("minimal.manifest.json");
    fs::write(&src, b"Minimal manifest source.\n").expect("write src");
    fs::write(&extra, b"Extra file not declared in manifest.\n").expect("write extra");

    let create = Command::new(bin_path())
        .args([
            "manifest",
            "create",
            &src.to_string_lossy(),
            "--manifest",
            &minimal_manifest.to_string_lossy(),
        ])
        .output()
        .expect("manifest create minimal");
    assert!(create.status.success());

    // Passing artifact flags for digests absent from manifest must fail closed.
    for flag in ["--out", "--model-file", "--langpack", "--receipt-file"] {
        let res = Command::new(bin_path())
            .args([
                "manifest",
                "verify",
                &minimal_manifest.to_string_lossy(),
                flag,
                &extra.to_string_lossy(),
                "--json",
            ])
            .output()
            .expect("verify missing declared digest");
        assert!(
            !res.status.success(),
            "{flag} without declared digest must fail"
        );
        let doc: Value = serde_json::from_slice(&res.stdout).expect("json");
        assert_eq!(doc["status"], "failed");
        assert_eq!(doc["failures"][0]["code"], "MISSING_DECLARED_DIGEST");
    }

    let base_doc: Value =
        serde_json::from_str(&fs::read_to_string(&minimal_manifest).expect("read")).expect("json");

    type ManifestMutator = fn(&mut Value);
    let cases: [(&str, ManifestMutator, &str); 7] = [
        (
            "bad-schema-version",
            |d| d["schema_version"] = json!(2),
            "SCHEMA_VERSION_MISMATCH",
        ),
        (
            "bad-manifest-kind",
            |d| d["manifest_kind"] = json!("ut-run-manifest.v2"),
            "MANIFEST_KIND_MISMATCH",
        ),
        (
            "bad-network-egress",
            |d| d["network_egress"] = json!("allowed"),
            "NETWORK_EGRESS_MISMATCH",
        ),
        (
            "bad-checks-output-count",
            |d| d["checks"]["output_count"] = json!(2),
            "CHECK_COUNT_MISMATCH",
        ),
        (
            "bad-checks-input-count",
            |d| d["checks"]["input_count"] = json!(0),
            "CHECK_COUNT_MISMATCH",
        ),
        (
            "malformed-hex-uppercase",
            |d| d["model_sha256"] = json!("A".repeat(64)),
            "MALFORMED_SHA256",
        ),
        (
            "malformed-hex-short",
            |d| d["source_sha256"] = json!("deadbeef"),
            "MALFORMED_SHA256",
        ),
    ];

    for (label, mutate, expected_code) in cases {
        let mut mutated = base_doc.clone();
        mutate(&mut mutated);
        let p = scratch.path().join(format!("{label}.json"));
        fs::write(&p, serde_json::to_string_pretty(&mutated).expect("ser")).expect("write");
        let res = Command::new(bin_path())
            .args(["manifest", "verify", &p.to_string_lossy(), "--json"])
            .output()
            .expect("verify mutated");
        assert!(!res.status.success(), "{label} must fail closed");
        let out_doc: Value = serde_json::from_slice(&res.stdout).expect("json");
        assert_eq!(out_doc["status"], "failed", "{label}: {out_doc}");
        let has_code = out_doc["failures"]
            .as_array()
            .expect("failures")
            .iter()
            .any(|f| f["code"] == expected_code);
        assert!(has_code, "{label}: expected {expected_code}, got {out_doc}");
    }

    // Tampered declared byte length on inputs[0] fails when --source is verified.
    let mut bad_bytes = base_doc.clone();
    bad_bytes["inputs"][0]["bytes"] = json!(99999);
    let bad_bytes_path = scratch.path().join("bad-bytes.json");
    fs::write(
        &bad_bytes_path,
        serde_json::to_string_pretty(&bad_bytes).expect("ser"),
    )
    .expect("write");
    let res = Command::new(bin_path())
        .args([
            "manifest",
            "verify",
            &bad_bytes_path.to_string_lossy(),
            "--source",
            &src.to_string_lossy(),
            "--json",
        ])
        .output()
        .expect("verify bad bytes");
    assert!(!res.status.success());
    let bad_bytes_doc: Value = serde_json::from_slice(&res.stdout).expect("json");
    assert_eq!(bad_bytes_doc["failures"][0]["code"], "SIZE_MISMATCH");

    // Missing binary_sha256 with --check-binary must fail closed.
    let mut no_bin = base_doc;
    no_bin.as_object_mut().expect("obj").remove("binary_sha256");
    let no_bin_path = scratch.path().join("no-bin.json");
    fs::write(
        &no_bin_path,
        serde_json::to_string_pretty(&no_bin).expect("ser"),
    )
    .expect("write");
    let res = Command::new(bin_path())
        .args([
            "manifest",
            "verify",
            &no_bin_path.to_string_lossy(),
            "--check-binary",
            "--json",
        ])
        .output()
        .expect("verify missing binary digest");
    assert!(!res.status.success());
    let no_bin_doc: Value = serde_json::from_slice(&res.stdout).expect("json");
    assert_eq!(no_bin_doc["failures"][0]["code"], "MISSING_DECLARED_DIGEST");

    // Invalid JSON must fail closed.
    let broken_json = scratch.path().join("broken.json");
    fs::write(&broken_json, b"{not valid json").expect("write broken");
    let res = Command::new(bin_path())
        .args([
            "manifest",
            "verify",
            &broken_json.to_string_lossy(),
            "--json",
        ])
        .output()
        .expect("verify invalid json");
    assert!(!res.status.success());
    let err_doc: Value = serde_json::from_slice(&res.stdout).expect("error json");
    assert_eq!(err_doc["ok"], false);
    assert!(
        err_doc["error"]
            .as_str()
            .unwrap_or("")
            .contains("MANIFEST_INVALID_JSON")
    );

    // Non-regular directory path must be refused for both manifest and artifact flags.
    let dir_res = Command::new(bin_path())
        .args([
            "manifest",
            "verify",
            &scratch.path().to_string_lossy(),
            "--json",
        ])
        .output()
        .expect("verify dir manifest");
    assert!(!dir_res.status.success());
    let dir_doc: Value = serde_json::from_slice(&dir_res.stdout).expect("dir json");
    assert!(
        dir_doc["error"]
            .as_str()
            .unwrap_or("")
            .contains("SYMLINK_OR_NON_REGULAR")
    );

    let dir_src_res = Command::new(bin_path())
        .args([
            "manifest",
            "verify",
            &minimal_manifest.to_string_lossy(),
            "--source",
            &scratch.path().to_string_lossy(),
            "--json",
        ])
        .output()
        .expect("verify dir source");
    assert!(!dir_src_res.status.success());
    let dir_src_doc: Value = serde_json::from_slice(&dir_src_res.stdout).expect("dir src json");
    assert!(
        dir_src_doc["error"]
            .as_str()
            .unwrap_or("")
            .contains("SYMLINK_OR_NON_REGULAR")
    );

    // Symlink target must be refused when symlink creation is available.
    let link_path = scratch.path().join("manifest-link.json");
    #[cfg(unix)]
    let link_created = std::os::unix::fs::symlink(&minimal_manifest, &link_path).is_ok();
    #[cfg(windows)]
    let link_created = std::os::windows::fs::symlink_file(&minimal_manifest, &link_path).is_ok();
    #[cfg(not(any(unix, windows)))]
    let link_created = false;
    if link_created {
        let sym_res = Command::new(bin_path())
            .args(["manifest", "verify", &link_path.to_string_lossy(), "--json"])
            .output()
            .expect("verify symlink");
        assert!(!sym_res.status.success());
        let sym_doc: Value = serde_json::from_slice(&sym_res.stdout).expect("sym json");
        assert!(
            sym_doc["error"]
                .as_str()
                .unwrap_or("")
                .contains("SYMLINK_OR_NON_REGULAR")
        );
    }
}
