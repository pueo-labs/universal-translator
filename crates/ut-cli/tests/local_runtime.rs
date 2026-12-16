//! Deterministic stand-in for local inference. Never contacts an installed daemon.
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::process::Command;
use std::time::{Duration, Instant};

fn service(spec: &str, exchanges: Vec<(&str, String)>, expected: i32) -> String {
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
                    assert!(
                        payload["prompt"]
                            .as_str()
                            .expect("prompt")
                            .contains("Review the files")
                    );
                    if expected.contains("generate") {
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
            .args([
                "text",
                "Review the files",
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
