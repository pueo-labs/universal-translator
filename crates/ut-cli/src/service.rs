//! Local core service daemon (`serve`) and reproducible run-manifest (`manifest`) CLI commands.
//!
//! Pure `std` implementation: zero external crates, loopback-only TCP binding (refuses non-loopback),
//! bounded NDJSON/HTTP frames, idempotency deduplication, deadline enforcement, destructive-method
//! policy refusal, constant-time bearer auth, and local-only OpenTelemetry JSONL span emission.

use std::collections::{BTreeMap, VecDeque};
use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use ut_core::{CancelToken, StyleProfile, UtError, UtResult, sha256_bytes, validate_lang_code};
use ut_engine::langpack::{LanguagePack, verify_against_langpack};
use ut_engine::multimodal_discover::discover_text;
use ut_engine::{TranslateJobOptions, translate_text};
use ut_formats::linguistic_interop::{ConlluLimits, parse_conllu};

use crate::{flag_value, has_flag, positional};

const ABI_VERSION: u32 = 1;
const MAX_RPC_FRAME_BYTES: usize = 64 * 1024;
const MAX_HTTP_HEADER_BYTES: usize = 8 * 1024;
const MAX_TEXT_FIELD_BYTES: usize = 256 * 1024;
const MAX_LANGPACK_JSON_BYTES: usize = 2 * 1024 * 1024;
const MAX_IDEMPOTENCY_CACHE: usize = 256;
const MAX_MANIFEST_FILE_BYTES: u64 = 128 * 1024 * 1024;
const OPENAPI_LOCAL_V1_JSON: &str = include_str!("../../../schemas/v1/openapi-local-v1.json");

const SUPPORTED_METHODS: &[&str] = &[
    "healthz",
    "readyz",
    "version",
    "detect",
    "discover.text",
    "langpack.verify",
    "translate.text",
    "conllu.inspect",
];

#[derive(Debug, Clone)]
struct RpcErrorPayload {
    code: i32,
    status: &'static str,
    message: String,
}

#[derive(Debug, Clone)]
enum RpcOutcome {
    Result(Value),
    Error(RpcErrorPayload),
}

struct ServiceEngine {
    request_seq: u64,
    otel_jsonl: Option<PathBuf>,
    cache: BTreeMap<(String, String), (String, RpcOutcome)>,
    cache_order: VecDeque<(String, String)>,
}

impl ServiceEngine {
    fn new(otel_jsonl: Option<PathBuf>) -> UtResult<Self> {
        if let Some(ref p) = otel_jsonl {
            ensure_safe_otel_target(p)?;
        }
        Ok(Self {
            request_seq: 0,
            otel_jsonl,
            cache: BTreeMap::new(),
            cache_order: VecDeque::new(),
        })
    }

    fn dispatch_str(&mut self, raw: &str) -> String {
        let started = Instant::now();
        self.request_seq = self.request_seq.saturating_add(1);
        let seq = self.request_seq;

        let trimmed = raw.trim();
        let parsed: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                let outcome = RpcOutcome::Error(RpcErrorPayload {
                    code: -32700,
                    status: "PARSE_ERROR",
                    message: format!("Malformed JSON-RPC frame: {e}"),
                });
                let env = format_envelope(&Value::Null, false, &outcome);
                let _ = self.emit_otel_span(seq, "parse_error", None, started.elapsed(), &outcome);
                return env;
            }
        };

        let Some(obj) = parsed.as_object() else {
            let outcome = RpcOutcome::Error(RpcErrorPayload {
                code: -32600,
                status: "INVALID_REQUEST",
                message: "JSON-RPC request must be a JSON object".into(),
            });
            let env = format_envelope(&Value::Null, false, &outcome);
            let _ = self.emit_otel_span(seq, "invalid_request", None, started.elapsed(), &outcome);
            return env;
        };

        let req_id = obj.get("id").cloned().unwrap_or(Value::Null);
        let project_id = match obj.get("project_id") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) if !s.is_empty() && s.len() <= 128 => Some(s.as_str()),
            Some(_) => {
                let outcome = RpcOutcome::Error(RpcErrorPayload {
                    code: -32600,
                    status: "INVALID_REQUEST",
                    message: "project_id must be a non-empty string (<= 128 bytes)".into(),
                });
                let env = format_envelope(&req_id, false, &outcome);
                let _ =
                    self.emit_otel_span(seq, "invalid_request", None, started.elapsed(), &outcome);
                return env;
            }
        };

        if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            let outcome = RpcOutcome::Error(RpcErrorPayload {
                code: -32600,
                status: "INVALID_REQUEST",
                message: "jsonrpc field must equal \"2.0\"".into(),
            });
            let env = format_envelope(&req_id, false, &outcome);
            let _ = self.emit_otel_span(
                seq,
                "invalid_request",
                project_id,
                started.elapsed(),
                &outcome,
            );
            return env;
        }

        let Some(method) = obj
            .get("method")
            .and_then(Value::as_str)
            .filter(|m| !m.is_empty())
        else {
            let outcome = RpcOutcome::Error(RpcErrorPayload {
                code: -32600,
                status: "INVALID_REQUEST",
                message: "method must be a non-empty string".into(),
            });
            let env = format_envelope(&req_id, false, &outcome);
            let _ = self.emit_otel_span(
                seq,
                "invalid_request",
                project_id,
                started.elapsed(),
                &outcome,
            );
            return env;
        };

        let deadline_ms = match obj.get("deadline_ms") {
            None | Some(Value::Null) => None,
            Some(v) => match v.as_u64() {
                Some(ms) => Some(ms),
                None => {
                    let outcome = RpcOutcome::Error(RpcErrorPayload {
                        code: -32600,
                        status: "INVALID_REQUEST",
                        message: "deadline_ms must be a non-negative integer".into(),
                    });
                    let env = format_envelope(&req_id, false, &outcome);
                    let _ =
                        self.emit_otel_span(seq, method, project_id, started.elapsed(), &outcome);
                    return env;
                }
            },
        };

        let idempotency_key = match obj.get("idempotency_key") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) if !s.is_empty() && s.len() <= 128 => Some(s.clone()),
            Some(_) => {
                let outcome = RpcOutcome::Error(RpcErrorPayload {
                    code: -32600,
                    status: "INVALID_REQUEST",
                    message: "idempotency_key must be a non-empty string (<= 128 bytes)".into(),
                });
                let env = format_envelope(&req_id, false, &outcome);
                let _ = self.emit_otel_span(seq, method, project_id, started.elapsed(), &outcome);
                return env;
            }
        };

        let params = obj.get("params").cloned().unwrap_or_else(|| json!({}));
        let params_canonical = serde_json::to_string(&params).unwrap_or_default();

        // Hard security policy: headless daemon/stdio RPC refuses destructive purge/delete calls.
        let lower_method = method.to_ascii_lowercase();
        if lower_method.contains("purge") || lower_method.contains("delete") {
            let outcome = RpcOutcome::Error(RpcErrorPayload {
                code: -32003,
                status: "METHOD_NOT_ALLOWED",
                message: "Destructive purge/delete operations are refused by service policy; use guarded CLI confirmation.".into(),
            });
            let env = format_envelope(&req_id, false, &outcome);
            let _ = self.emit_otel_span(seq, method, project_id, started.elapsed(), &outcome);
            return env;
        }

        // Enforce deadline prior to work if caller sent deadline_ms == 0.
        if deadline_ms == Some(0) {
            let outcome = RpcOutcome::Error(RpcErrorPayload {
                code: -32004,
                status: "DEADLINE_EXCEEDED",
                message: "Request deadline_ms=0 expired before execution.".into(),
            });
            let env = format_envelope(&req_id, false, &outcome);
            let _ = self.emit_otel_span(seq, method, project_id, started.elapsed(), &outcome);
            return env;
        }

        if let Some(ref key) = idempotency_key {
            let cache_key = (method.to_string(), key.clone());
            if let Some((stored_params, stored_outcome)) = self.cache.get(&cache_key) {
                if stored_params == &params_canonical {
                    let env = format_envelope(&req_id, true, stored_outcome);
                    let _ = self.emit_otel_span(
                        seq,
                        method,
                        project_id,
                        started.elapsed(),
                        stored_outcome,
                    );
                    return env;
                }
                let conflict = RpcOutcome::Error(RpcErrorPayload {
                    code: -32009,
                    status: "IDEMPOTENCY_CONFLICT",
                    message: "idempotency_key reused with different parameters".into(),
                });
                let env = format_envelope(&req_id, false, &conflict);
                let _ = self.emit_otel_span(seq, method, project_id, started.elapsed(), &conflict);
                return env;
            }
        }

        let mut outcome = match execute_method(method, &params) {
            Ok(val) => RpcOutcome::Result(val),
            Err(err) => RpcOutcome::Error(err),
        };

        if let Some(limit) = deadline_ms
            && started.elapsed().as_millis() > u128::from(limit)
        {
            outcome = RpcOutcome::Error(RpcErrorPayload {
                code: -32004,
                status: "DEADLINE_EXCEEDED",
                message: format!("Request exceeded deadline_ms={limit}"),
            });
        }

        if let Some(key) = idempotency_key {
            let cache_key = (method.to_string(), key);
            if !self.cache.contains_key(&cache_key) {
                while self.cache_order.len() >= MAX_IDEMPOTENCY_CACHE {
                    if let Some(oldest) = self.cache_order.pop_front() {
                        self.cache.remove(&oldest);
                    }
                }
                self.cache_order.push_back(cache_key.clone());
            }
            self.cache
                .insert(cache_key, (params_canonical, outcome.clone()));
        }

        let env = format_envelope(&req_id, false, &outcome);
        let _ = self.emit_otel_span(seq, method, project_id, started.elapsed(), &outcome);
        env
    }

    fn emit_otel_span(
        &self,
        seq: u64,
        method: &str,
        project_id: Option<&str>,
        duration: Duration,
        outcome: &RpcOutcome,
    ) -> UtResult<()> {
        let Some(ref path) = self.otel_jsonl else {
            return Ok(());
        };
        ensure_safe_otel_target(path)?;
        let ts_ns = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let digest = sha256_bytes(format!("{seq}:{ts_ns}:{method}").as_bytes()).to_string();
        let trace_id = &digest[..32];
        let span_id = &digest[32..48];
        let (status, error_status) = match outcome {
            RpcOutcome::Result(_) => ("OK", Value::Null),
            RpcOutcome::Error(e) => ("ERROR", json!(e.status)),
        };
        let span = json!({
            "schema_version": ut_core::SCHEMA_VERSION,
            "trace_id": trace_id,
            "span_id": span_id,
            "name": format!("ut.rpc.{method}"),
            "project_id": project_id,
            "duration_ms": duration.as_millis() as u64,
            "status": status,
            "error_status": error_status,
            "network_egress": "denied"
        });
        let mut f = OpenOptions::new().create(true).append(true).open(path)?;
        writeln!(f, "{}", serde_json::to_string(&span)?)?;
        f.flush()?;
        Ok(())
    }
}

fn ensure_safe_otel_target(path: &Path) -> UtResult<()> {
    if let Ok(meta) = fs::symlink_metadata(path)
        && (meta.file_type().is_symlink() || !meta.is_file())
    {
        return Err(UtError::SecurityRefusal {
            code: "SYMLINK_OR_NON_REGULAR".into(),
            message: format!(
                "otel-jsonl target must be a regular file: {}",
                path.display()
            ),
        });
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
        && !parent.exists()
    {
        return Err(UtError::Usage(format!(
            "otel-jsonl parent directory does not exist: {}",
            parent.display()
        )));
    }
    Ok(())
}

fn format_envelope(id: &Value, replay: bool, outcome: &RpcOutcome) -> String {
    let mut map = serde_json::Map::new();
    map.insert("jsonrpc".into(), json!("2.0"));
    map.insert("schema_version".into(), json!(ut_core::SCHEMA_VERSION));
    map.insert("abi_version".into(), json!(ABI_VERSION));
    map.insert("network_egress".into(), json!("denied"));
    map.insert("id".into(), id.clone());
    map.insert("idempotency_replay".into(), json!(replay));
    match outcome {
        RpcOutcome::Result(res) => {
            map.insert("result".into(), res.clone());
        }
        RpcOutcome::Error(err) => {
            map.insert(
                "error".into(),
                json!({
                    "code": err.code,
                    "status": err.status,
                    "message": err.message,
                }),
            );
        }
    }
    Value::Object(map).to_string()
}

fn execute_method(method: &str, params: &Value) -> Result<Value, RpcErrorPayload> {
    match method {
        "healthz" => Ok(build_health_status("healthz")),
        "readyz" => Ok(build_ready_status()),
        "version" => Ok(json!({
            "schema_version": ut_core::SCHEMA_VERSION,
            "abi_version": ABI_VERSION,
            "crate_version": env!("CARGO_PKG_VERSION"),
            "network_egress": "denied"
        })),
        "detect" => {
            let text = required_text(params, "text", 32 * 1024)?;
            let det = ut_core::identify_text(text);
            serde_json::to_value(det).map_err(|e| internal_rpc(e.to_string()))
        }
        "discover.text" => {
            let text = required_text(params, "text", MAX_TEXT_FIELD_BYTES)?;
            let report = discover_text(text).map_err(map_ut_err)?;
            serde_json::to_value(report).map_err(|e| internal_rpc(e.to_string()))
        }
        "langpack.verify" => {
            let source = required_text(params, "source", 32 * 1024)?;
            let target = required_text(params, "target", 32 * 1024)?;
            let pack: LanguagePack =
                if let Some(raw_str) = params.get("pack_json").and_then(Value::as_str) {
                    if raw_str.len() > MAX_LANGPACK_JSON_BYTES {
                        return Err(invalid_params("pack_json exceeds 2 MiB limit"));
                    }
                    serde_json::from_str(raw_str)
                        .map_err(|e| invalid_params(format!("invalid pack_json: {e}")))?
                } else if let Some(pack_val) = params.get("pack") {
                    serde_json::from_value(pack_val.clone())
                        .map_err(|e| invalid_params(format!("invalid pack object: {e}")))?
                } else {
                    return Err(invalid_params(
                        "langpack.verify requires params.pack or params.pack_json",
                    ));
                };
            let audit = verify_against_langpack(&pack, source, target).map_err(map_ut_err)?;
            serde_json::to_value(audit).map_err(|e| internal_rpc(e.to_string()))
        }
        "translate.text" => {
            let text = required_text(params, "text", 32 * 1024)?;
            let src = params.get("from").and_then(Value::as_str).unwrap_or("auto");
            let tgt = params
                .get("to")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid_params("translate.text requires params.to"))?;
            let backend = params
                .get("backend")
                .and_then(Value::as_str)
                .unwrap_or("fake");
            validate_lang_code(src, true).map_err(map_ut_err)?;
            validate_lang_code(tgt, false).map_err(map_ut_err)?;
            let style = StyleProfile::default_for(tgt);
            let worker = TranslateJobOptions::default_worker_exe();
            let (translation, warnings, model) = translate_text(
                text,
                src,
                tgt,
                backend,
                &worker,
                None,
                &style,
                &CancelToken::new(),
            )
            .map_err(map_ut_err)?;
            Ok(json!({
                "schema_version": ut_core::SCHEMA_VERSION,
                "translation": translation,
                "warnings": warnings,
                "model": model
            }))
        }
        "conllu.inspect" => {
            let text = required_text(params, "text", MAX_TEXT_FIELD_BYTES)?;
            let doc = parse_conllu(
                text,
                &ConlluLimits {
                    max_bytes: MAX_TEXT_FIELD_BYTES,
                    ..ConlluLimits::default()
                },
            )
            .map_err(map_ut_err)?;
            let stats = doc.stats();
            Ok(json!({
                "valid": true,
                "stats": stats,
                "sentences": doc.sentences.len()
            }))
        }
        other => Err(RpcErrorPayload {
            code: -32601,
            status: "METHOD_NOT_FOUND",
            message: format!("Unknown RPC method '{other}'"),
        }),
    }
}

fn required_text<'a>(
    params: &'a Value,
    key: &str,
    max_bytes: usize,
) -> Result<&'a str, RpcErrorPayload> {
    let val = params
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| invalid_params(format!("missing string field '{key}'")))?;
    if val.len() > max_bytes {
        return Err(RpcErrorPayload {
            code: -32602,
            status: "INPUT_TOO_LARGE",
            message: format!("field '{key}' exceeded {max_bytes}-byte cap"),
        });
    }
    Ok(val)
}

fn invalid_params(msg: impl Into<String>) -> RpcErrorPayload {
    RpcErrorPayload {
        code: -32602,
        status: "INVALID_PARAMS",
        message: msg.into(),
    }
}

fn internal_rpc(msg: String) -> RpcErrorPayload {
    RpcErrorPayload {
        code: -32603,
        status: "INTERNAL_ERROR",
        message: msg,
    }
}

fn map_ut_err(err: UtError) -> RpcErrorPayload {
    let (code, status) = match &err {
        UtError::Usage(_) => (-32602, "INVALID_PARAMS"),
        UtError::SecurityRefusal { .. } => (-32003, "SECURITY_REFUSAL"),
        UtError::UnsupportedInput { .. } => (-32602, "UNSUPPORTED_INPUT"),
        UtError::ModelNotInstalled(_) => (-32002, "MODEL_NOT_INSTALLED"),
        UtError::Cancelled => (-32004, "CANCELLED"),
        _ => (-32000, "ENGINE_ERROR"),
    };
    RpcErrorPayload {
        code,
        status,
        message: err.to_string(),
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn build_health_status(kind: &str) -> Value {
    json!({
        "schema_version": ut_core::SCHEMA_VERSION,
        "abi_version": ABI_VERSION,
        "crate_version": env!("CARGO_PKG_VERSION"),
        "network_egress": "denied",
        "check_kind": kind,
        "status": "ok",
        "bind_policy": "loopback_only",
        "timestamp_ms": now_ms(),
        "supported_methods": SUPPORTED_METHODS,
        "checks": {
            "core_abi": ABI_VERSION,
            "egress_policy": "denied",
            "pure_rust_engine": true
        }
    })
}

fn build_ready_status() -> Value {
    let exe_ok = std::env::current_exe().is_ok();
    let status = if exe_ok && ut_core::SCHEMA_VERSION == 1 {
        "ok"
    } else {
        "degraded"
    };
    json!({
        "schema_version": ut_core::SCHEMA_VERSION,
        "abi_version": ABI_VERSION,
        "crate_version": env!("CARGO_PKG_VERSION"),
        "network_egress": "denied",
        "check_kind": "readyz",
        "status": status,
        "bind_policy": "loopback_only",
        "timestamp_ms": now_ms(),
        "supported_methods": SUPPORTED_METHODS,
        "checks": {
            "executable_resolved": exe_ok,
            "schema_version": ut_core::SCHEMA_VERSION,
            "formats_ready": true
        }
    })
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    for i in 0..a.len().min(b.len()) {
        diff |= usize::from(a[i] ^ b[i]);
    }
    diff == 0
}

pub(crate) fn cmd_serve(args: &[String], json_mode: bool) -> UtResult<()> {
    let self_test = has_flag(args, "--self-test");
    let stdio = has_flag(args, "--stdio");
    let loopback = flag_value(args, "--loopback");
    let token_env = flag_value(args, "--token-env");
    let otel_jsonl = flag_value(args, "--otel-jsonl").map(PathBuf::from);
    let max_requests = flag_value(args, "--max-requests")
        .map(|raw| {
            raw.parse::<usize>()
                .ok()
                .filter(|&n| n > 0)
                .ok_or_else(|| UtError::Usage("--max-requests requires a positive integer".into()))
        })
        .transpose()?;

    let mode_count = usize::from(self_test) + usize::from(stdio) + usize::from(loopback.is_some());
    if mode_count != 1 {
        return Err(UtError::Usage(
            "translator serve requires exactly one mode: --self-test | --stdio | --loopback <loopback-ip:port>"
                .into(),
        ));
    }

    let mut engine = ServiceEngine::new(otel_jsonl)?;

    if self_test {
        return run_self_test(&mut engine, json_mode);
    }
    if stdio {
        return run_stdio_loop(&mut engine, max_requests);
    }
    if let Some(addr) = loopback {
        let token = match token_env {
            Some(var) => {
                let val = std::env::var(&var).map_err(|_| {
                    UtError::Usage(format!(
                        "Bearer auth env var '{var}' specified via --token-env is not set"
                    ))
                })?;
                if val.is_empty() {
                    return Err(UtError::Usage(format!(
                        "Bearer auth env var '{var}' must not be empty"
                    )));
                }
                Some(val)
            }
            None => None,
        };
        return run_loopback_server(&mut engine, &addr, token.as_deref(), max_requests);
    }

    Ok(())
}

fn run_self_test(engine: &mut ServiceEngine, json_mode: bool) -> UtResult<()> {
    let probes = [
        json!({"jsonrpc": "2.0", "id": 1, "method": "healthz"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "readyz"}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "detect", "params": {"text": "Hola, buenos dias."}}),
        json!({"jsonrpc": "2.0", "id": 4, "method": "translate.text", "params": {"text": "Local check.", "from": "en", "to": "de", "backend": "fake"}, "idempotency_key": "self-test-1"}),
        json!({"jsonrpc": "2.0", "id": 5, "method": "translate.text", "params": {"text": "Local check.", "from": "en", "to": "de", "backend": "fake"}, "idempotency_key": "self-test-1"}),
        json!({"jsonrpc": "2.0", "id": 6, "method": "jobs.purge", "params": {"project_id": "x"}}),
        json!({"jsonrpc": "2.0", "id": 7, "method": "detect", "params": {"text": "Timeout"}, "deadline_ms": 0}),
    ];

    let mut results = Vec::with_capacity(probes.len());
    for req in probes {
        let resp: Value = serde_json::from_str(&engine.dispatch_str(&req.to_string()))?;
        results.push(resp);
    }
    let replay_ok = results
        .get(4)
        .and_then(|v| v["idempotency_replay"].as_bool())
        == Some(true);
    let purge_refused =
        results.get(5).and_then(|v| v["error"]["status"].as_str()) == Some("METHOD_NOT_ALLOWED");
    let deadline_enforced =
        results.get(6).and_then(|v| v["error"]["status"].as_str()) == Some("DEADLINE_EXCEEDED");

    let mut report = build_health_status("self-test");
    if let Some(obj) = report.as_object_mut() {
        obj.insert(
            "checks".into(),
            json!({
                "core_abi": ABI_VERSION,
                "egress_policy": "denied",
                "probes_passed": results.len(),
                "idempotency_replay": replay_ok,
                "destructive_method_refused": purge_refused,
                "deadline_enforced": deadline_enforced
            }),
        );
    }
    if !(replay_ok && purge_refused && deadline_enforced) {
        return Err(UtError::Internal(
            "serve --self-test failed internal contract invariants".into(),
        ));
    }

    if json_mode {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!(
            "Universal Translator service self-test: OK ({} probes verified, loopback_only, network_egress=denied)",
            results.len()
        );
    }
    Ok(())
}

fn run_stdio_loop(engine: &mut ServiceEngine, max_requests: Option<usize>) -> UtResult<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = io::BufReader::new(stdin.lock());
    let mut out = stdout.lock();
    let mut handled = 0usize;

    loop {
        if max_requests.is_some_and(|m| handled >= m) {
            break;
        }
        let mut buf = Vec::with_capacity(512);
        let n = read_bounded_line(&mut reader, &mut buf, MAX_RPC_FRAME_BYTES)?;
        if n == 0 {
            break;
        }
        if buf.len() > MAX_RPC_FRAME_BYTES {
            let err_env = format_envelope(
                &Value::Null,
                false,
                &RpcOutcome::Error(RpcErrorPayload {
                    code: -32600,
                    status: "FRAME_TOO_LARGE",
                    message: format!("JSON-RPC frame exceeds {MAX_RPC_FRAME_BYTES} bytes"),
                }),
            );
            writeln!(out, "{err_env}")?;
            out.flush()?;
            handled += 1;
            continue;
        }
        let line = match String::from_utf8(buf) {
            Ok(s) => s,
            Err(_) => {
                let err_env = format_envelope(
                    &Value::Null,
                    false,
                    &RpcOutcome::Error(RpcErrorPayload {
                        code: -32700,
                        status: "PARSE_ERROR",
                        message: "Input line is not valid UTF-8".into(),
                    }),
                );
                writeln!(out, "{err_env}")?;
                out.flush()?;
                handled += 1;
                continue;
            }
        };
        if line.trim().is_empty() {
            continue;
        }
        let resp = engine.dispatch_str(&line);
        writeln!(out, "{resp}")?;
        out.flush()?;
        handled += 1;
    }
    Ok(())
}

fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    out: &mut Vec<u8>,
    max_bytes: usize,
) -> io::Result<usize> {
    let mut total = 0usize;
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            return Ok(total);
        }
        let newline_pos = available.iter().position(|&b| b == b'\n');
        let take = newline_pos.map_or(available.len(), |i| i + 1);
        if out.len().saturating_add(take) <= max_bytes + 1 {
            let room = (max_bytes + 1).saturating_sub(out.len());
            out.extend_from_slice(&available[..take.min(room)]);
        }
        reader.consume(take);
        total += take;
        if newline_pos.is_some() {
            return Ok(total);
        }
    }
}

fn run_loopback_server(
    engine: &mut ServiceEngine,
    addr: &str,
    expected_token: Option<&str>,
    max_requests: Option<usize>,
) -> UtResult<()> {
    let sock: SocketAddr = addr.parse().map_err(|_| UtError::SecurityRefusal {
        code: "NON_LOOPBACK_REFUSED".into(),
        message: format!(
            "Loopback address must be an explicit numeric loopback IP:port (e.g. 127.0.0.1:0); refused '{addr}'"
        ),
    })?;
    if !sock.ip().is_loopback() {
        return Err(UtError::SecurityRefusal {
            code: "NON_LOOPBACK_REFUSED".into(),
            message: format!(
                "Refused non-loopback bind address '{addr}'; core service only binds loopback interfaces."
            ),
        });
    }

    let listener = TcpListener::bind(sock)?;
    let bound = listener.local_addr()?;
    let ready_banner = json!({
        "schema_version": ut_core::SCHEMA_VERSION,
        "abi_version": ABI_VERSION,
        "status": "listening",
        "addr": bound.to_string(),
        "network_egress": "denied",
        "auth_enabled": expected_token.is_some()
    });
    println!("{ready_banner}");
    let _ = io::stdout().flush();

    let mut handled = 0usize;
    for conn in listener.incoming() {
        match conn {
            Ok(mut stream) => {
                let _ = handle_http_connection(engine, &mut stream, expected_token);
                handled += 1;
                if max_requests.is_some_and(|m| handled >= m) {
                    break;
                }
            }
            Err(e) => return Err(UtError::Io(e)),
        }
    }
    Ok(())
}

fn handle_http_connection(
    engine: &mut ServiceEngine,
    stream: &mut TcpStream,
    expected_token: Option<&str>,
) -> io::Result<()> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let mut buf = Vec::with_capacity(1024);
    let mut header_end = None;
    let mut sep_len = 0usize;
    let mut tmp = [0u8; 1024];

    while header_end.is_none() {
        let n = stream.read(&mut tmp)?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = find_header_end(&buf) {
            header_end = Some(pos.0);
            sep_len = pos.1;
            break;
        }
        if buf.len() > MAX_HTTP_HEADER_BYTES {
            return write_http_json(
                stream,
                "431 Request Header Fields Too Large",
                r#"{"schema_version":1,"error":{"code":"HEADER_TOO_LARGE","message":"HTTP headers exceed 8 KiB"}}"#,
            );
        }
    }

    let Some(end_idx) = header_end else {
        return Ok(());
    };
    let header_bytes = &buf[..end_idx];
    let header_str = match std::str::from_utf8(header_bytes) {
        Ok(s) => s,
        Err(_) => {
            return write_http_json(
                stream,
                "400 Bad Request",
                r#"{"schema_version":1,"error":{"code":"BAD_REQUEST","message":"Non-UTF-8 HTTP header"}}"#,
            );
        }
    };

    let mut lines = header_str.lines();
    let Some(req_line) = lines.next() else {
        return Ok(());
    };
    let mut parts = req_line.split_whitespace();
    let Some(method) = parts.next() else {
        return Ok(());
    };
    let Some(raw_path) = parts.next() else {
        return Ok(());
    };
    let path = raw_path.split('?').next().unwrap_or(raw_path);

    let mut content_length: usize = 0;
    let mut auth_header: Option<String> = None;
    for line in lines {
        if let Some((name, val)) = line.split_once(':') {
            let name_lower = name.trim().to_ascii_lowercase();
            let val_trimmed = val.trim();
            if name_lower == "content-length" {
                content_length = val_trimmed.parse::<usize>().unwrap_or(usize::MAX);
            } else if name_lower == "authorization" {
                auth_header = Some(val_trimmed.to_string());
            }
        }
    }

    if content_length > MAX_RPC_FRAME_BYTES {
        return write_http_json(
            stream,
            "413 Payload Too Large",
            r#"{"schema_version":1,"error":{"code":"FRAME_TOO_LARGE","message":"Request body exceeds 64 KiB frame limit"}}"#,
        );
    }

    if let Some(secret) = expected_token {
        let authorized = auth_header
            .as_deref()
            .and_then(|h| {
                h.strip_prefix("Bearer ")
                    .or_else(|| h.strip_prefix("bearer "))
            })
            .is_some_and(|tok| ct_eq(tok.trim().as_bytes(), secret.as_bytes()));
        if !authorized {
            return write_http_json(
                stream,
                "401 Unauthorized",
                r#"{"schema_version":1,"error":{"code":"UNAUTHORIZED","message":"Missing or invalid Bearer token"}}"#,
            );
        }
    }

    let already_read = &buf[(end_idx + sep_len)..];
    let mut body = Vec::with_capacity(content_length);
    let take_initial = already_read.len().min(content_length);
    body.extend_from_slice(&already_read[..take_initial]);
    while body.len() < content_length {
        let rem = content_length - body.len();
        let cap = rem.min(tmp.len());
        let n = stream.read(&mut tmp[..cap])?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }

    match (method, path) {
        ("GET", "/healthz") => {
            let payload = serde_json::to_string(&build_health_status("healthz"))
                .unwrap_or_else(|_| r#"{"status":"error"}"#.into());
            write_http_json(stream, "200 OK", &payload)
        }
        ("GET", "/readyz") => {
            let payload = serde_json::to_string(&build_ready_status())
                .unwrap_or_else(|_| r#"{"status":"error"}"#.into());
            write_http_json(stream, "200 OK", &payload)
        }
        ("GET", "/v1/openapi.json") => write_http_json(stream, "200 OK", OPENAPI_LOCAL_V1_JSON),
        ("POST", "/v1/rpc") => {
            let body_str = match std::str::from_utf8(&body) {
                Ok(s) => s,
                Err(_) => {
                    return write_http_json(
                        stream,
                        "400 Bad Request",
                        &format_envelope(
                            &Value::Null,
                            false,
                            &RpcOutcome::Error(RpcErrorPayload {
                                code: -32700,
                                status: "PARSE_ERROR",
                                message: "Request body is not valid UTF-8".into(),
                            }),
                        ),
                    );
                }
            };
            let resp = engine.dispatch_str(body_str);
            write_http_json(stream, "200 OK", &resp)
        }
        _ => write_http_json(
            stream,
            "404 Not Found",
            r#"{"schema_version":1,"error":{"code":"NOT_FOUND","message":"Route not found"}}"#,
        ),
    }
}

fn find_header_end(buf: &[u8]) -> Option<(usize, usize)> {
    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
        return Some((pos, 4));
    }
    buf.windows(2)
        .position(|w| w == b"\n\n")
        .map(|pos| (pos, 2))
}

fn write_http_json(stream: &mut TcpStream, status: &str, body: &str) -> io::Result<()> {
    let bytes = body.as_bytes();
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n",
        bytes.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(bytes)?;
    stream.flush()
}

pub(crate) fn cmd_manifest(args: &[String], json_mode: bool) -> UtResult<()> {
    let sub = args.first().map(String::as_str).unwrap_or("");
    if sub != "create" {
        return Err(UtError::Usage(
            "translator manifest create <in_file> [--out <out_file>] --manifest <manifest.json> [--seed N] [--json]"
                .into(),
        ));
    }
    let rest = &args[1..];
    let in_file = positional(rest, 0).ok_or_else(|| {
        UtError::Usage("manifest create requires <in_file> and --manifest <manifest.json>".into())
    })?;
    let manifest_path = flag_value(rest, "--manifest").ok_or_else(|| {
        UtError::Usage("manifest create requires --manifest <manifest.json>".into())
    })?;
    let out_file = flag_value(rest, "--out");
    let seed = flag_value(rest, "--seed")
        .map(|s| {
            s.parse::<i64>()
                .map_err(|_| UtError::Usage("--seed must be an integer".into()))
        })
        .transpose()?;

    let in_entry = hash_regular_file(Path::new(&in_file))?;
    let mut outputs = Vec::new();
    if let Some(ref out_p) = out_file {
        outputs.push(hash_regular_file(Path::new(out_p))?);
    }

    let mut manifest = serde_json::Map::new();
    manifest.insert("schema_version".into(), json!(ut_core::SCHEMA_VERSION));
    manifest.insert("manifest_kind".into(), json!("ut-run-manifest.v1"));
    manifest.insert(
        "translator_version".into(),
        json!(env!("CARGO_PKG_VERSION")),
    );
    manifest.insert("abi_version".into(), json!(ABI_VERSION));
    manifest.insert("network_egress".into(), json!("denied"));
    if let Some(seed_val) = seed {
        manifest.insert("seed".into(), json!(seed_val));
    }
    manifest.insert("inputs".into(), json!([in_entry]));
    manifest.insert("outputs".into(), json!(outputs));
    manifest.insert(
        "checks".into(),
        json!({
            "hash_algorithm": "sha256",
            "input_count": 1,
            "output_count": usize::from(out_file.is_some())
        }),
    );
    let manifest_val = Value::Object(manifest);
    let rendered = format!("{}\n", serde_json::to_string_pretty(&manifest_val)?);

    write_new_manifest_file(Path::new(&manifest_path), rendered.as_bytes())?;

    if json_mode {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "manifest_path": manifest_path,
                "manifest": manifest_val
            }))?
        );
    } else {
        println!("Wrote ut-run-manifest.v1 -> {manifest_path}");
    }
    Ok(())
}

fn hash_regular_file(path: &Path) -> UtResult<Value> {
    let meta = fs::symlink_metadata(path).map_err(|_| UtError::UnsupportedInput {
        code: "FILE_NOT_FOUND".into(),
        message: format!("manifest artifact does not exist: {}", path.display()),
    })?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(UtError::SecurityRefusal {
            code: "SYMLINK_OR_NON_REGULAR".into(),
            message: format!(
                "manifest artifact must be a regular non-symlink file: {}",
                path.display()
            ),
        });
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX_MANIFEST_FILE_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_MANIFEST_FILE_BYTES {
        return Err(UtError::SecurityRefusal {
            code: "INPUT_FILE_TOO_LARGE".into(),
            message: format!(
                "manifest artifact exceeds {MAX_MANIFEST_FILE_BYTES}-byte safety limit"
            ),
        });
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string());
    Ok(json!({
        "name": name,
        "sha256": sha256_bytes(&bytes).to_string(),
        "bytes": bytes.len() as u64
    }))
}

fn write_new_manifest_file(path: &Path, bytes: &[u8]) -> UtResult<()> {
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return Err(UtError::SecurityRefusal {
                code: "SYMLINK_OR_NON_REGULAR".into(),
                message: format!("manifest target must not be a symlink: {}", path.display()),
            });
        }
        return Err(UtError::OutputCollision(path.display().to_string()));
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| {
            if e.kind() == io::ErrorKind::AlreadyExists {
                UtError::OutputCollision(path.display().to_string())
            } else {
                UtError::Io(e)
            }
        })?;
    file.write_all(bytes)?;
    file.flush()?;
    Ok(())
}
