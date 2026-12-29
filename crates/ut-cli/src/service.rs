//! Local core service daemon (`serve`) and reproducible run-manifest (`manifest`) CLI commands.
//!
//! Synchronous local IPC, opt-in loopback-only TCP binding (refuses non-loopback),
//! bounded NDJSON/HTTP frames, idempotency deduplication, deadline enforcement, destructive-method
//! policy refusal, constant-time bearer auth, and local-only OpenTelemetry JSONL span emission.

mod dispatch;
#[cfg(any(unix, windows))]
mod ipc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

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
    "request.cancel",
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

type CacheKey = (Option<String>, String, String);

struct ServiceEngine {
    backend: String,
    request_seq: AtomicU64,
    workers: usize,
    max_input_bytes: usize,
    registry: Mutex<dispatch::Registry>,
    trace_lock: Mutex<()>,
    otel_jsonl: Option<PathBuf>,
}

impl ServiceEngine {
    fn new(otel_jsonl: Option<PathBuf>) -> UtResult<Self> {
        if let Some(ref p) = otel_jsonl {
            ensure_safe_otel_target(p)?;
        }
        Ok(Self {
            backend: "fake".into(),
            request_seq: AtomicU64::new(0),
            workers: 1,
            max_input_bytes: MAX_RPC_FRAME_BYTES,
            registry: Mutex::default(),
            trace_lock: Mutex::new(()),
            otel_jsonl,
        })
    }

    fn dispatch_str(&self, raw: &str) -> String {
        let started = Instant::now();
        let seq = self.request_seq.fetch_add(1, Ordering::Relaxed) + 1;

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
        if !(req_id.is_null() || req_id.is_string() || req_id.is_i64() || req_id.is_u64())
            || obj.get("params").is_some_and(|p| !p.is_object())
        {
            let outcome = RpcOutcome::Error(RpcErrorPayload {
                code: -32600,
                status: "INVALID_REQUEST",
                message: "Expected a string, integer or null id and object params".into(),
            });
            let _ = self.emit_otel_span(seq, "invalid_request", None, started.elapsed(), &outcome);
            return format_envelope(&Value::Null, false, &outcome);
        }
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

        let deadline = deadline_ms.and_then(|ms| started.checked_add(Duration::from_millis(ms)));
        let (outcome, replay) =
            self.dispatch_method(project_id, method, &params, idempotency_key, deadline);
        let env = format_envelope(&req_id, replay, &outcome);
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
        let _guard = self.trace_lock.lock().unwrap_or_else(|e| e.into_inner());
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

fn execute_method(
    method: &str,
    params: &Value,
    backend: &str,
    cancel: &CancelToken,
) -> Result<Value, RpcErrorPayload> {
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
            if params
                .get("backend")
                .is_some_and(|b| b.as_str() != Some(backend))
            {
                return Err(RpcErrorPayload {
                    code: -32003,
                    status: "BACKEND_NOT_ALLOWED",
                    message: "Use the backend selected by the service operator".into(),
                });
            }
            validate_lang_code(src, true).map_err(map_ut_err)?;
            validate_lang_code(tgt, false).map_err(map_ut_err)?;
            let style = StyleProfile::default_for(tgt);
            let worker = TranslateJobOptions::default_worker_exe();
            let (translation, warnings, model) =
                translate_text(text, src, tgt, backend, &worker, None, &style, cancel)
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

fn service_limit(args: &[String], name: &str, max: usize) -> UtResult<Option<usize>> {
    let values = crate::flag_values(args, name);
    if values.is_empty() && !has_flag(args, name) {
        return Ok(None);
    }
    if let [raw] = values.as_slice()
        && let Ok(value) = raw.parse::<usize>()
        && (1..=max).contains(&value)
    {
        return Ok(Some(value));
    }
    Err(UtError::Usage(format!(
        "Specify {name} once, with a value from 1 to {max}"
    )))
}

pub(crate) fn cmd_serve(args: &[String], json_mode: bool) -> UtResult<()> {
    let self_test = has_flag(args, "--self-test");
    let stdio = has_flag(args, "--stdio");
    let loopback = flag_value(args, "--loopback");
    let ipc = flag_value(args, "--ipc");
    let token_env = flag_value(args, "--token-env");
    let otel_jsonl = flag_value(args, "--otel-jsonl").map(PathBuf::from);
    let max_requests = service_limit(args, "--max-requests", usize::MAX)?;
    let workers = service_limit(args, "--workers", 16)?;
    let budget = service_limit(args, "--max-input-bytes", MAX_RPC_FRAME_BYTES)?;
    if workers.is_some() && loopback.is_none() {
        return Err(UtError::Usage("--workers requires --loopback".into()));
    }
    if self_test && budget.is_some() {
        return Err(UtError::Usage(
            "--max-input-bytes requires a serving mode".into(),
        ));
    }

    let mode_count = usize::from(ipc.is_some())
        + usize::from(self_test)
        + usize::from(stdio)
        + usize::from(loopback.is_some());
    if mode_count != 1 {
        return Err(UtError::Usage(
            "translator serve requires exactly one mode: --self-test | --stdio | --ipc <endpoint> | --loopback <loopback-ip:port>"
                .into(),
        ));
    }

    if token_env.is_some() && loopback.is_none() {
        return Err(UtError::Usage("--token-env requires --loopback".into()));
    }
    if has_flag(args, "--ephemeral") && otel_jsonl.is_some() {
        return Err(UtError::Usage("--ephemeral forbids --otel-jsonl".into()));
    }
    let mut engine = ServiceEngine::new(otel_jsonl)?;
    engine.workers = workers.unwrap_or(1);
    engine.max_input_bytes = budget.unwrap_or(MAX_RPC_FRAME_BYTES);
    if let Some(spec) = flag_value(args, "--backend") {
        if self_test || spec.trim().is_empty() {
            return Err(UtError::Usage(
                "Choose a nonempty backend for a serving mode".into(),
            ));
        }
        engine.backend = spec;
    }
    if let Some(endpoint) = ipc {
        #[cfg(any(unix, windows))]
        return ipc::serve(&engine, &endpoint, max_requests);
        #[cfg(not(any(unix, windows)))]
        return Err(UtError::Usage("Native IPC unavailable on this OS".into()));
    }

    if self_test {
        return run_self_test(&engine, json_mode);
    }
    if stdio {
        return run_stdio_loop(&engine, max_requests);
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
        return run_loopback_server(&engine, &addr, token.as_deref(), max_requests);
    }

    Ok(())
}

fn run_self_test(engine: &ServiceEngine, json_mode: bool) -> UtResult<()> {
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
    if !(replay_ok
        && purge_refused
        && deadline_enforced
        && results[..5].iter().all(|r| r["result"].is_object())
        && results[0]["result"]["status"] == "ok"
        && results[1]["result"]["status"] == "ok"
        && results[3]["result"] == results[4]["result"])
    {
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

fn run_stdio_loop(engine: &ServiceEngine, max_requests: Option<usize>) -> UtResult<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = io::BufReader::new(stdin.lock());
    let mut out = stdout.lock();
    for _ in 0..max_requests.unwrap_or(usize::MAX) {
        let Some(response) = read_request(engine, &mut reader)? else {
            break;
        };
        writeln!(out, "{response}")?;
        out.flush()?;
    }
    Ok(())
}

fn read_request(engine: &ServiceEngine, reader: &mut impl BufRead) -> io::Result<Option<String>> {
    let mut buf = Vec::with_capacity(512);
    loop {
        buf.clear();
        // Allow both LF and CRLF without counting them against the payload.
        let count = reader
            .take((MAX_RPC_FRAME_BYTES + 2) as u64)
            .read_until(b'\n', &mut buf)?;
        if count == 0 {
            return Ok(None);
        }
        if buf.last() == Some(&b'\n') {
            buf.pop();
            if buf.last() == Some(&b'\r') {
                buf.pop();
            }
        } else if count > MAX_RPC_FRAME_BYTES {
            reader.skip_until(b'\n')?;
        }
        let error = if buf.len() > MAX_RPC_FRAME_BYTES {
            RpcErrorPayload {
                code: -32600,
                status: "FRAME_TOO_LARGE",
                message: format!("JSON-RPC frame exceeds {MAX_RPC_FRAME_BYTES} bytes"),
            }
        } else {
            match std::str::from_utf8(&buf) {
                Ok(line) if line.trim().is_empty() => continue,
                Ok(line) => return Ok(Some(engine.dispatch_str(line))),
                Err(_) => RpcErrorPayload {
                    code: -32700,
                    status: "PARSE_ERROR",
                    message: "Input line is not valid UTF-8".into(),
                },
            }
        };
        return Ok(Some(format_envelope(
            &Value::Null,
            false,
            &RpcOutcome::Error(error),
        )));
    }
}

fn run_loopback_server(
    engine: &ServiceEngine,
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
        "workers": engine.workers,
        "max_input_bytes": engine.max_input_bytes,
        "auth_enabled": expected_token.is_some()
    });
    // Keep one extra connection handler available for control requests while
    // all execution slots are occupied. Bound the accept queue independently.
    std::thread::scope(|scope| -> UtResult<()> {
        use std::sync::{Arc, mpsc};
        let (sender, receiver) = mpsc::sync_channel::<TcpStream>(engine.workers + 1);
        let receiver = Arc::new(Mutex::new(receiver));
        for i in 0..=engine.workers {
            let receiver = Arc::clone(&receiver);
            std::thread::Builder::new()
                .name(format!("ut-http-{i}"))
                .spawn_scoped(scope, move || {
                    loop {
                        let incoming = receiver.lock().unwrap_or_else(|e| e.into_inner()).recv();
                        let Ok(mut stream) = incoming else { break };
                        let _ = handle_http_connection(engine, &mut stream, expected_token);
                    }
                })?;
        }
        drop(receiver);
        println!("{ready_banner}");
        io::stdout().flush()?;
        for conn in listener.incoming().take(max_requests.unwrap_or(usize::MAX)) {
            match sender.try_send(conn?) {
                Ok(()) => {}
                Err(mpsc::TrySendError::Full(mut stream)) => {
                    let _ = stream.set_write_timeout(Some(Duration::from_millis(100)));
                    let _ = write_http_json(
                        &mut stream,
                        "503 Service Unavailable",
                        r#"{"error":{"code":"OVERLOAD","message":"Connection queue full"}}"#,
                    );
                }
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    return Err(io::Error::other("HTTP handlers stopped").into());
                }
            }
        }
        Ok(())
    })
}

fn handle_http_connection(
    engine: &ServiceEngine,
    stream: &mut TcpStream,
    expected_token: Option<&str>,
) -> io::Result<()> {
    let expires = Instant::now() + Duration::from_secs(5);
    let read = |stream: &mut TcpStream, buffer: &mut [u8]| -> io::Result<usize> {
        let remaining = expires.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        stream.set_read_timeout(Some(remaining))?;
        stream.read(buffer)
    };
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;

    let mut buf = Vec::with_capacity(1024);
    let mut header_end = None;
    let mut sep_len = 0usize;
    let mut tmp = [0u8; 1024];

    while header_end.is_none() {
        let n = read(stream, &mut tmp)?;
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
    if end_idx > MAX_HTTP_HEADER_BYTES {
        return write_http_json(
            stream,
            "431 Request Header Fields Too Large",
            r#"{"error":{"code":"HEADER_TOO_LARGE"}}"#,
        );
    }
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

    let mut length = None;
    let mut auth_header: Option<String> = None;
    for line in lines {
        if let Some((name, val)) = line.split_once(':') {
            let name_lower = name.trim().to_ascii_lowercase();
            let val_trimmed = val.trim();
            if name_lower == "transfer-encoding"
                || (name_lower == "content-length" && length.is_some())
                || (name_lower == "authorization" && auth_header.is_some())
            {
                return write_http_json(
                    stream,
                    "400 Bad Request",
                    r#"{"error":{"code":"AMBIGUOUS_HEADERS"}}"#,
                );
            }
            if name_lower == "content-length" {
                length = Some(val_trimmed.parse::<usize>().unwrap_or(usize::MAX));
            } else if name_lower == "authorization" {
                auth_header = Some(val_trimmed.to_string());
            }
        }
    }

    let content_length = length.unwrap_or(0);
    if content_length > MAX_RPC_FRAME_BYTES {
        return write_http_json(
            stream,
            "413 Payload Too Large",
            r#"{"schema_version":1,"error":{"code":"FRAME_TOO_LARGE","message":"Request body exceeds 64 KiB frame limit"}}"#,
        );
    }

    // Consume the bounded body before replying, even on an auth failure.
    // Closing a socket with unread POST bytes can reset a Windows client
    // before it receives the 401. No body is dispatched until authenticated.
    let already_read = &buf[(end_idx + sep_len)..];
    let mut body = Vec::with_capacity(content_length);
    let take_initial = already_read.len().min(content_length);
    body.extend_from_slice(&already_read[..take_initial]);
    while body.len() < content_length {
        let rem = content_length - body.len();
        let cap = rem.min(tmp.len());
        let n = read(stream, &mut tmp[..cap])?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }

    if body.len() != content_length {
        return write_http_json(
            stream,
            "400 Bad Request",
            r#"{"error":{"code":"TRUNCATED_BODY"}}"#,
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
    stream.flush()?;
    stream.shutdown(std::net::Shutdown::Write)
}

pub(crate) fn cmd_manifest(args: &[String], json_mode: bool) -> UtResult<()> {
    let sub = args.first().map(String::as_str).unwrap_or("");
    match sub {
        "create" => cmd_manifest_create(&args[1..], json_mode),
        "verify" => cmd_manifest_verify(&args[1..], json_mode),
        _ => Err(UtError::Usage(
            "translator manifest create <in_file> [--out <out_file>] --manifest <manifest.json> [--model-file <file>] [--langpack <pack>] [--receipt-file <file>] [--seed N] [--json]\n  translator manifest verify <manifest.json> [--source <file>] [--out <file>] [--model-file <file>] [--langpack <file>] [--receipt-file <file>] [--check-binary] [--json]"
                .into(),
        )),
    }
}

fn cmd_manifest_create(rest: &[String], json_mode: bool) -> UtResult<()> {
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
    manifest.insert(
        "binary_sha256".into(),
        json!(ut_core::sha256_file(&std::env::current_exe()?)?.to_string()),
    );
    manifest.insert("source_sha256".into(), in_entry["sha256"].clone());
    for (flag, key) in [
        ("--model-file", "model_sha256"),
        ("--langpack", "pack_sha256"),
        ("--receipt-file", "receipt_sha256"),
    ] {
        if let Some(path) = flag_value(rest, flag) {
            manifest.insert(
                key.into(),
                hash_artifact(Path::new(&path), flag != "--model-file")?["sha256"].clone(),
            );
        }
    }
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

struct ManifestVerifyArgs {
    manifest_path: String,
    source: Option<String>,
    out: Option<String>,
    model_file: Option<String>,
    langpack: Option<String>,
    receipt_file: Option<String>,
    check_binary: bool,
}

struct ManifestEntry {
    sha256: String,
    bytes: Option<u64>,
}

struct ValidatedManifest {
    schema_version: u64,
    manifest_kind: String,
    source_sha256: String,
    binary_sha256: Option<String>,
    model_sha256: Option<String>,
    pack_sha256: Option<String>,
    receipt_sha256: Option<String>,
    inputs: Vec<ManifestEntry>,
    outputs: Vec<ManifestEntry>,
}

struct HashedArtifact {
    name: String,
    sha256: String,
    bytes: u64,
}

fn parse_manifest_verify_args(args: &[String]) -> UtResult<ManifestVerifyArgs> {
    let mut positionals = Vec::new();
    let mut source = None;
    let mut out = None;
    let mut model_file = None;
    let mut langpack = None;
    let mut receipt_file = None;
    let mut check_binary = false;
    let mut after_terminator = false;
    let mut i = 0;

    while i < args.len() {
        let a = &args[i];
        if !after_terminator && a == "--" {
            after_terminator = true;
            i += 1;
            continue;
        }
        if !after_terminator && a.starts_with("--") {
            let mut take_val =
                |flag: &str, slot: &mut Option<String>, inline: Option<&str>| -> UtResult<()> {
                    if slot.is_some() {
                        return Err(UtError::Usage(format!(
                            "flag '{flag}' may only be specified once"
                        )));
                    }
                    let val = if let Some(v) = inline {
                        v.to_string()
                    } else {
                        i += 1;
                        args.get(i).cloned().ok_or_else(|| {
                            UtError::Usage(format!("flag '{flag}' requires a value"))
                        })?
                    };
                    if val.is_empty() {
                        return Err(UtError::Usage(format!(
                            "flag '{flag}' requires a non-empty file path"
                        )));
                    }
                    *slot = Some(val);
                    Ok(())
                };

            let (flag_name, inline_val) = match a.split_once('=') {
                Some((k, v)) => (k, Some(v)),
                None => (a.as_str(), None),
            };

            match flag_name {
                "--source" => take_val("--source", &mut source, inline_val)?,
                "--out" => take_val("--out", &mut out, inline_val)?,
                "--model-file" => take_val("--model-file", &mut model_file, inline_val)?,
                "--langpack" => take_val("--langpack", &mut langpack, inline_val)?,
                "--receipt-file" => take_val("--receipt-file", &mut receipt_file, inline_val)?,
                "--check-binary" => {
                    if inline_val.is_some() {
                        return Err(UtError::Usage(
                            "--check-binary does not take a value".into(),
                        ));
                    }
                    check_binary = true;
                }
                "--json" => {
                    if inline_val.is_some() {
                        return Err(UtError::Usage("--json does not take a value".into()));
                    }
                }
                other => {
                    return Err(UtError::Usage(format!(
                        "unknown flag '{other}' for manifest verify"
                    )));
                }
            }
            i += 1;
            continue;
        }
        positionals.push(a.clone());
        i += 1;
    }

    if positionals.len() != 1 {
        return Err(UtError::Usage(
            "manifest verify requires exactly one <manifest.json> path".into(),
        ));
    }

    Ok(ManifestVerifyArgs {
        manifest_path: positionals.remove(0),
        source,
        out,
        model_file,
        langpack,
        receipt_file,
        check_binary,
    })
}

fn read_manifest_json(path: &Path) -> UtResult<Value> {
    let meta = fs::symlink_metadata(path).map_err(|_| UtError::UnsupportedInput {
        code: "FILE_NOT_FOUND".into(),
        message: format!("manifest file does not exist: {}", path.display()),
    })?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(UtError::SecurityRefusal {
            code: "SYMLINK_OR_NON_REGULAR".into(),
            message: format!(
                "manifest file must be a regular non-symlink file: {}",
                path.display()
            ),
        });
    }
    if meta.len() > MAX_MANIFEST_FILE_BYTES {
        return Err(UtError::SecurityRefusal {
            code: "INPUT_FILE_TOO_LARGE".into(),
            message: format!("manifest file exceeds {MAX_MANIFEST_FILE_BYTES}-byte safety limit"),
        });
    }
    let mut reader = fs::File::open(path)?.take(MAX_MANIFEST_FILE_BYTES.saturating_add(1));
    let mut bytes = Vec::new();
    reader.read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_MANIFEST_FILE_BYTES {
        return Err(UtError::SecurityRefusal {
            code: "INPUT_FILE_TOO_LARGE".into(),
            message: format!("manifest file exceeds {MAX_MANIFEST_FILE_BYTES}-byte safety limit"),
        });
    }
    if bytes.len() as u64 != meta.len() || reader.get_ref().metadata()?.len() != meta.len() {
        return Err(UtError::Usage(
            "Manifest file changed during reading".into(),
        ));
    }
    serde_json::from_slice(&bytes).map_err(|e| UtError::UnsupportedInput {
        code: "MANIFEST_INVALID_JSON".into(),
        message: format!("invalid manifest JSON in {}: {e}", path.display()),
    })
}

fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn failure_entry(code: &str, field: &str, message: String) -> Value {
    json!({
        "code": code,
        "field": field,
        "message": message,
    })
}

fn parse_artifact_array(
    map: &serde_json::Map<String, Value>,
    field: &str,
    failures: &mut Vec<Value>,
) -> Option<Vec<ManifestEntry>> {
    let Some(val) = map.get(field) else {
        failures.push(failure_entry(
            "MISSING_FIELD",
            field,
            format!("manifest missing required '{field}' array"),
        ));
        return None;
    };
    let Some(items) = val.as_array() else {
        failures.push(failure_entry(
            "INVALID_FIELD",
            field,
            format!("manifest '{field}' must be a JSON array"),
        ));
        return None;
    };
    let mut parsed = Vec::with_capacity(items.len());
    for (idx, item) in items.iter().enumerate() {
        let item_path = format!("{field}[{idx}]");
        let Some(obj) = item.as_object() else {
            failures.push(failure_entry(
                "INVALID_FIELD",
                &item_path,
                format!("{item_path} must be a JSON object"),
            ));
            continue;
        };
        let name_field = format!("{item_path}.name");
        match obj.get("name").and_then(Value::as_str) {
            Some(name) if !name.trim().is_empty() => {}
            Some(_) => failures.push(failure_entry(
                "INVALID_FIELD",
                &name_field,
                format!("{name_field} must be a non-empty string"),
            )),
            None => failures.push(failure_entry(
                "MISSING_FIELD",
                &name_field,
                format!("{name_field} must be a non-empty string"),
            )),
        }

        let sha_field = format!("{item_path}.sha256");
        let sha = match obj.get("sha256") {
            Some(Value::String(s)) if is_valid_sha256_hex(s) => Some(s.clone()),
            Some(_) => {
                failures.push(failure_entry(
                    "MALFORMED_SHA256",
                    &sha_field,
                    format!("{sha_field} must be a 64-character lowercase hex SHA-256 digest"),
                ));
                None
            }
            None => {
                failures.push(failure_entry(
                    "MISSING_FIELD",
                    &sha_field,
                    format!("{sha_field} is required"),
                ));
                None
            }
        };

        let bytes = if let Some(b_val) = obj.get("bytes") {
            if let Some(n) = b_val.as_u64() {
                Some(n)
            } else {
                let bytes_field = format!("{item_path}.bytes");
                failures.push(failure_entry(
                    "INVALID_FIELD",
                    &bytes_field,
                    format!("{bytes_field} must be a non-negative integer"),
                ));
                None
            }
        } else {
            None
        };

        if let Some(sha256) = sha {
            parsed.push(ManifestEntry { sha256, bytes });
        }
    }
    Some(parsed)
}

fn parse_optional_digest(
    map: &serde_json::Map<String, Value>,
    field: &str,
    failures: &mut Vec<Value>,
) -> Option<String> {
    let val = map.get(field)?;
    match val.as_str() {
        Some(s) if is_valid_sha256_hex(s) => Some(s.to_string()),
        _ => {
            failures.push(failure_entry(
                "MALFORMED_SHA256",
                field,
                format!("{field} must be a 64-character lowercase hex SHA-256 digest"),
            ));
            None
        }
    }
}

fn validate_manifest_contract(doc: &Value) -> Result<ValidatedManifest, Vec<Value>> {
    let mut failures = Vec::new();
    let Some(map) = doc.as_object() else {
        failures.push(failure_entry(
            "INVALID_MANIFEST_TYPE",
            "$",
            "manifest top-level value must be a JSON object".into(),
        ));
        return Err(failures);
    };

    let expected_schema = u64::from(ut_core::SCHEMA_VERSION);
    let schema_version = match map.get("schema_version") {
        Some(v) if v.as_u64() == Some(expected_schema) => Some(expected_schema),
        Some(v) => {
            failures.push(failure_entry(
                "SCHEMA_VERSION_MISMATCH",
                "schema_version",
                format!("expected schema_version {expected_schema}, got {v}"),
            ));
            None
        }
        None => {
            failures.push(failure_entry(
                "MISSING_FIELD",
                "schema_version",
                "manifest missing required 'schema_version'".into(),
            ));
            None
        }
    };

    let manifest_kind = match map.get("manifest_kind") {
        Some(Value::String(s)) if s == "ut-run-manifest.v1" => Some(s.clone()),
        Some(v) => {
            failures.push(failure_entry(
                "MANIFEST_KIND_MISMATCH",
                "manifest_kind",
                format!("expected manifest_kind \"ut-run-manifest.v1\", got {v}"),
            ));
            None
        }
        None => {
            failures.push(failure_entry(
                "MISSING_FIELD",
                "manifest_kind",
                "manifest missing required 'manifest_kind'".into(),
            ));
            None
        }
    };

    match map.get("network_egress") {
        Some(Value::String(s)) if s == "denied" => {}
        Some(v) => failures.push(failure_entry(
            "NETWORK_EGRESS_MISMATCH",
            "network_egress",
            format!("expected network_egress \"denied\", got {v}"),
        )),
        None => failures.push(failure_entry(
            "MISSING_FIELD",
            "network_egress",
            "manifest missing required 'network_egress'".into(),
        )),
    }

    match map.get("translator_version") {
        Some(Value::String(s)) if !s.trim().is_empty() => {}
        Some(_) => failures.push(failure_entry(
            "INVALID_FIELD",
            "translator_version",
            "translator_version must be a non-empty string".into(),
        )),
        None => failures.push(failure_entry(
            "MISSING_FIELD",
            "translator_version",
            "manifest missing required 'translator_version'".into(),
        )),
    }

    if let Some(abi) = map.get("abi_version")
        && !abi.as_u64().is_some_and(|v| v >= 1)
    {
        failures.push(failure_entry(
            "INVALID_FIELD",
            "abi_version",
            format!("abi_version must be an integer >= 1, got {abi}"),
        ));
    }

    if let Some(seed) = map.get("seed")
        && seed.as_i64().is_none()
    {
        failures.push(failure_entry(
            "INVALID_FIELD",
            "seed",
            format!("seed must be an integer, got {seed}"),
        ));
    }

    let source_sha256 = match map.get("source_sha256") {
        Some(Value::String(s)) if is_valid_sha256_hex(s) => Some(s.clone()),
        Some(_) => {
            failures.push(failure_entry(
                "MALFORMED_SHA256",
                "source_sha256",
                "source_sha256 must be a 64-character lowercase hex SHA-256 digest".into(),
            ));
            None
        }
        None => {
            failures.push(failure_entry(
                "MISSING_FIELD",
                "source_sha256",
                "manifest missing required 'source_sha256'".into(),
            ));
            None
        }
    };

    let binary_sha256 = parse_optional_digest(map, "binary_sha256", &mut failures);
    let model_sha256 = parse_optional_digest(map, "model_sha256", &mut failures);
    let pack_sha256 = parse_optional_digest(map, "pack_sha256", &mut failures);
    let receipt_sha256 = parse_optional_digest(map, "receipt_sha256", &mut failures);

    let inputs = parse_artifact_array(map, "inputs", &mut failures);
    let outputs = parse_artifact_array(map, "outputs", &mut failures);

    if let Some(ref ins) = inputs {
        if ins.is_empty() {
            failures.push(failure_entry(
                "MISSING_FIELD",
                "inputs[0]",
                "manifest 'inputs' must contain at least one entry matching source_sha256".into(),
            ));
        } else if let Some(ref src_sha) = source_sha256
            && !ct_eq(ins[0].sha256.as_bytes(), src_sha.as_bytes())
        {
            failures.push(failure_entry(
                "DIGEST_INCONSISTENCY",
                "inputs[0].sha256",
                format!(
                    "inputs[0].sha256 ({}) does not match source_sha256 ({src_sha})",
                    ins[0].sha256
                ),
            ));
        }
    }

    match map.get("checks") {
        Some(Value::Object(checks)) => {
            if let Some(algo) = checks.get("hash_algorithm")
                && algo.as_str() != Some("sha256")
            {
                failures.push(failure_entry(
                    "INVALID_FIELD",
                    "checks.hash_algorithm",
                    format!("expected checks.hash_algorithm \"sha256\", got {algo}"),
                ));
            }
            for (count_key, arr_len) in [
                ("input_count", inputs.as_ref().map(Vec::len)),
                ("output_count", outputs.as_ref().map(Vec::len)),
            ] {
                let field = format!("checks.{count_key}");
                match checks.get(count_key) {
                    Some(v) => match v.as_u64() {
                        Some(declared) => {
                            if let Some(actual) = arr_len
                                && declared != actual as u64
                            {
                                failures.push(failure_entry(
                                    "CHECK_COUNT_MISMATCH",
                                    &field,
                                    format!(
                                        "{field} declares {declared}, but array has {actual} item(s)"
                                    ),
                                ));
                            }
                        }
                        None => failures.push(failure_entry(
                            "INVALID_FIELD",
                            &field,
                            format!("{field} must be a non-negative integer, got {v}"),
                        )),
                    },
                    None => failures.push(failure_entry(
                        "MISSING_FIELD",
                        &field,
                        format!("manifest missing required '{field}'"),
                    )),
                }
            }
        }
        Some(_) => failures.push(failure_entry(
            "INVALID_FIELD",
            "checks",
            "manifest 'checks' must be a JSON object".into(),
        )),
        None => failures.push(failure_entry(
            "MISSING_FIELD",
            "checks",
            "manifest missing required 'checks' object".into(),
        )),
    }

    if failures.is_empty()
        && let (
            Some(schema_version),
            Some(manifest_kind),
            Some(source_sha256),
            Some(inputs),
            Some(outputs),
        ) = (
            schema_version,
            manifest_kind,
            source_sha256,
            inputs,
            outputs,
        )
    {
        Ok(ValidatedManifest {
            schema_version,
            manifest_kind,
            source_sha256,
            binary_sha256,
            model_sha256,
            pack_sha256,
            receipt_sha256,
            inputs,
            outputs,
        })
    } else {
        Err(failures)
    }
}

fn emit_manifest_verify_failure(
    manifest_path: &str,
    manifest_kind: Value,
    verified_artifacts: &[Value],
    unverified_declared_artifacts: &[Value],
    binary_checked: bool,
    failures: &[Value],
    json_mode: bool,
) -> UtResult<()> {
    let summary = failures
        .iter()
        .map(|f| {
            let code = f["code"].as_str().unwrap_or("VERIFY_FAILED");
            let field = f["field"].as_str().unwrap_or("$");
            let msg = f["message"].as_str().unwrap_or("verification failed");
            format!("[{code}] {field}: {msg}")
        })
        .collect::<Vec<_>>()
        .join("; ");
    if json_mode {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "status": "failed",
                "ok": false,
                "manifest_path": manifest_path,
                "manifest_kind": manifest_kind,
                "schema_version": ut_core::SCHEMA_VERSION,
                "verified_artifacts": verified_artifacts,
                "unverified_declared_artifacts": unverified_declared_artifacts,
                "binary_checked": binary_checked,
                "failures": failures,
            }))?
        );
    }
    Err(UtError::UnsupportedInput {
        code: "MANIFEST_VERIFY_FAILED".into(),
        message: summary,
    })
}

struct ArtifactCheck<'a> {
    artifact: &'a str,
    field: &'a str,
    path: &'a str,
    expected_sha: &'a str,
    expected_bytes: Option<u64>,
    bounded: bool,
}

fn verify_entry_against_file(
    check: ArtifactCheck<'_>,
    verified_artifacts: &mut Vec<Value>,
    failures: &mut Vec<Value>,
) -> UtResult<()> {
    let hashed = hash_artifact_info(Path::new(check.path), check.bounded)?;
    let mut matched = true;
    if !ct_eq(hashed.sha256.as_bytes(), check.expected_sha.as_bytes()) {
        matched = false;
        failures.push(json!({
            "code": "DIGEST_MISMATCH",
            "artifact": check.artifact,
            "field": check.field,
            "path": check.path,
            "expected": check.expected_sha,
            "actual": hashed.sha256,
            "message": format!(
                "{} SHA-256 mismatch for {}: expected {}, got {}",
                check.artifact, check.path, check.expected_sha, hashed.sha256
            ),
        }));
    }
    if let Some(exp_len) = check.expected_bytes
        && hashed.bytes != exp_len
    {
        matched = false;
        failures.push(json!({
            "code": "SIZE_MISMATCH",
            "artifact": check.artifact,
            "field": format!("{}.bytes", check.field),
            "path": check.path,
            "expected_bytes": exp_len,
            "actual_bytes": hashed.bytes,
            "message": format!(
                "{} byte length mismatch for {}: expected {}, got {}",
                check.artifact, check.path, exp_len, hashed.bytes
            ),
        }));
    }
    if matched {
        verified_artifacts.push(json!({
            "artifact": check.artifact,
            "field": check.field,
            "path": check.path,
            "sha256": hashed.sha256,
            "bytes": hashed.bytes,
        }));
    }
    Ok(())
}

fn cmd_manifest_verify(rest: &[String], json_mode: bool) -> UtResult<()> {
    let opts = parse_manifest_verify_args(rest)?;
    let doc = read_manifest_json(Path::new(&opts.manifest_path))?;

    let manifest = match validate_manifest_contract(&doc) {
        Ok(m) => m,
        Err(failures) => {
            let kind = doc.get("manifest_kind").cloned().unwrap_or(Value::Null);
            return emit_manifest_verify_failure(
                &opts.manifest_path,
                kind,
                &[],
                &[],
                false,
                &failures,
                json_mode,
            );
        }
    };

    let mut verified_artifacts = Vec::new();
    let mut unverified_declared_artifacts = Vec::new();
    let mut failures = Vec::new();
    let mut binary_checked = false;

    if let Some(ref src_path) = opts.source {
        verify_entry_against_file(
            ArtifactCheck {
                artifact: "source",
                field: "source_sha256",
                path: src_path,
                expected_sha: &manifest.source_sha256,
                expected_bytes: manifest.inputs[0].bytes,
                bounded: true,
            },
            &mut verified_artifacts,
            &mut failures,
        )?;
    } else {
        unverified_declared_artifacts.push(json!({
            "artifact": "source",
            "field": "source_sha256",
            "sha256": manifest.source_sha256,
        }));
    }
    for (idx, entry) in manifest.inputs.iter().enumerate().skip(1) {
        unverified_declared_artifacts.push(json!({
            "artifact": format!("input[{idx}]"),
            "field": format!("inputs[{idx}].sha256"),
            "sha256": entry.sha256,
        }));
    }

    if let Some(ref out_path) = opts.out {
        if let Some(out_entry) = manifest.outputs.first() {
            verify_entry_against_file(
                ArtifactCheck {
                    artifact: "output",
                    field: "outputs[0].sha256",
                    path: out_path,
                    expected_sha: &out_entry.sha256,
                    expected_bytes: out_entry.bytes,
                    bounded: true,
                },
                &mut verified_artifacts,
                &mut failures,
            )?;
        } else {
            failures.push(json!({
                "code": "MISSING_DECLARED_DIGEST",
                "artifact": "output",
                "field": "outputs[0]",
                "path": out_path,
                "message": "--out supplied, but manifest declares no outputs",
            }));
        }
    } else if let Some(out_entry) = manifest.outputs.first() {
        unverified_declared_artifacts.push(json!({
            "artifact": "output",
            "field": "outputs[0].sha256",
            "sha256": out_entry.sha256,
        }));
    }
    for (idx, entry) in manifest.outputs.iter().enumerate().skip(1) {
        unverified_declared_artifacts.push(json!({
            "artifact": format!("output[{idx}]"),
            "field": format!("outputs[{idx}].sha256"),
            "sha256": entry.sha256,
        }));
    }

    for (artifact, flag, field, declared, supplied, bounded) in [
        (
            "model",
            "--model-file",
            "model_sha256",
            &manifest.model_sha256,
            &opts.model_file,
            false,
        ),
        (
            "langpack",
            "--langpack",
            "pack_sha256",
            &manifest.pack_sha256,
            &opts.langpack,
            true,
        ),
        (
            "receipt",
            "--receipt-file",
            "receipt_sha256",
            &manifest.receipt_sha256,
            &opts.receipt_file,
            true,
        ),
    ] {
        match (supplied, declared) {
            (Some(path), Some(expected_sha)) => {
                verify_entry_against_file(
                    ArtifactCheck {
                        artifact,
                        field,
                        path,
                        expected_sha,
                        expected_bytes: None,
                        bounded,
                    },
                    &mut verified_artifacts,
                    &mut failures,
                )?;
            }
            (Some(path), None) => {
                failures.push(json!({
                    "code": "MISSING_DECLARED_DIGEST",
                    "artifact": artifact,
                    "field": field,
                    "path": path,
                    "message": format!("{flag} supplied, but manifest omits '{field}'"),
                }));
            }
            (None, Some(expected_sha)) => {
                unverified_declared_artifacts.push(json!({
                    "artifact": artifact,
                    "field": field,
                    "sha256": expected_sha,
                }));
            }
            (None, None) => {}
        }
    }

    if opts.check_binary {
        if let Some(ref expected_sha) = manifest.binary_sha256 {
            let exe = std::env::current_exe()?;
            let exe_display = exe.display().to_string();
            let prev_failures = failures.len();
            verify_entry_against_file(
                ArtifactCheck {
                    artifact: "binary",
                    field: "binary_sha256",
                    path: &exe_display,
                    expected_sha,
                    expected_bytes: None,
                    // Unstripped debug binaries on Linux can exceed MAX_MANIFEST_FILE_BYTES;
                    // streaming SHA-256 uses O(1) memory while still enforcing regular non-symlink checks.
                    bounded: false,
                },
                &mut verified_artifacts,
                &mut failures,
            )?;
            if failures.len() == prev_failures {
                binary_checked = true;
            }
        } else {
            failures.push(json!({
                "code": "MISSING_DECLARED_DIGEST",
                "artifact": "binary",
                "field": "binary_sha256",
                "message": "--check-binary supplied, but manifest omits 'binary_sha256'",
            }));
        }
    } else if let Some(ref expected_sha) = manifest.binary_sha256 {
        unverified_declared_artifacts.push(json!({
            "artifact": "binary",
            "field": "binary_sha256",
            "sha256": expected_sha,
        }));
    }

    if !failures.is_empty() {
        return emit_manifest_verify_failure(
            &opts.manifest_path,
            json!(manifest.manifest_kind),
            &verified_artifacts,
            &unverified_declared_artifacts,
            binary_checked,
            &failures,
            json_mode,
        );
    }

    if json_mode {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "status": "verified",
                "manifest_path": opts.manifest_path,
                "manifest_kind": manifest.manifest_kind,
                "schema_version": manifest.schema_version,
                "verified_artifacts": verified_artifacts,
                "unverified_declared_artifacts": unverified_declared_artifacts,
                "binary_checked": binary_checked,
            }))?
        );
    } else {
        let verified_names: Vec<&str> = verified_artifacts
            .iter()
            .filter_map(|v| v["artifact"].as_str())
            .collect();
        let unverified_names: Vec<&str> = unverified_declared_artifacts
            .iter()
            .filter_map(|v| v["artifact"].as_str())
            .collect();
        let verified_summary = if verified_names.is_empty() {
            "none".to_string()
        } else {
            verified_names.join(", ")
        };
        let unverified_summary = if unverified_names.is_empty() {
            "none".to_string()
        } else {
            unverified_names.join(", ")
        };
        println!(
            "Verified {} <- {} (verified on disk: {}; declared-only, not checked on disk: {}; binary_checked={})",
            manifest.manifest_kind,
            opts.manifest_path,
            verified_summary,
            unverified_summary,
            binary_checked
        );
    }
    Ok(())
}

fn hash_regular_file(path: &Path) -> UtResult<Value> {
    hash_artifact(path, true)
}

fn hash_artifact(path: &Path, bounded: bool) -> UtResult<Value> {
    let info = hash_artifact_info(path, bounded)?;
    Ok(json!({
        "name": info.name,
        "sha256": info.sha256,
        "bytes": info.bytes
    }))
}

fn hash_artifact_info(path: &Path, bounded: bool) -> UtResult<HashedArtifact> {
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
    if bounded && meta.len() > MAX_MANIFEST_FILE_BYTES {
        return Err(UtError::SecurityRefusal {
            code: "INPUT_FILE_TOO_LARGE".into(),
            message: format!(
                "manifest artifact exceeds {MAX_MANIFEST_FILE_BYTES}-byte safety limit"
            ),
        });
    }
    // Stream even multi-gigabyte weights and reject files that changed size during hashing.
    let mut reader = fs::File::open(path)?.take(meta.len().saturating_add(1));
    let digest = ut_core::sha256_reader(&mut reader)?;
    if reader.limit() != 1 || reader.get_ref().metadata()?.len() != meta.len() {
        return Err(UtError::Usage("Artifact changed during hashing".into()));
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string());
    Ok(HashedArtifact {
        name,
        sha256: digest.to_string(),
        bytes: meta.len(),
    })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_limits_apply_to_payload_and_consume_entire_bad_frames() {
        let engine = ServiceEngine::new(None).expect("service");
        let frame = json!({"jsonrpc":"2.0","id":1,"method":"version"}).to_string();
        let mut lines = vec![b'\n'];
        for (width, ending) in [(65536, "\r\n"), (65537, "\n"), (140000, "\n")] {
            lines.extend_from_slice(frame.as_bytes());
            lines.extend(std::iter::repeat_n(b' ', width - frame.len()));
            lines.extend_from_slice(ending.as_bytes());
        }
        lines.extend_from_slice(b"\xff\n");
        lines.extend_from_slice(frame.as_bytes());
        for capacity in [7, 8192, 200_000] {
            let mut reader = io::BufReader::with_capacity(capacity, lines.as_slice());
            for status in [
                "ok",
                "FRAME_TOO_LARGE",
                "FRAME_TOO_LARGE",
                "PARSE_ERROR",
                "ok",
            ] {
                let raw = read_request(&engine, &mut reader)
                    .expect("read")
                    .expect("frame");
                let reply: Value = serde_json::from_str(&raw).expect("response");
                assert_eq!(reply["error"]["status"].as_str().unwrap_or("ok"), status);
            }
            assert!(read_request(&engine, &mut reader).expect("eof").is_none());
        }
    }

    #[test]
    fn keys_are_scoped_and_bad_params_do_not_consume_them() {
        let engine = ServiceEngine::new(None).expect("service");
        let send = |body: Value| {
            serde_json::from_str::<Value>(&engine.dispatch_str(&body.to_string())).expect("reply")
        };
        let mut request = json!({"jsonrpc":"2.0","id":1,"method":"detect","idempotency_key":"k","project_id":"a","params":{}});
        assert_eq!(send(request.clone())["error"]["status"], "INVALID_PARAMS");
        request["params"] = json!({"text":"hello"});
        assert_eq!(send(request.clone())["idempotency_replay"], false);
        request["project_id"] = json!("b");
        assert_eq!(send(request.clone())["idempotency_replay"], false);
        request["params"] = json!({"text":"changed"});
        assert_eq!(
            send(request.clone())["error"]["status"],
            "IDEMPOTENCY_CONFLICT"
        );
        request["project_id"] = Value::Null;
        assert_eq!(send(request.clone())["idempotency_replay"], false);
        request["id"] = json!(true);
        let bad = send(request);
        assert!(bad["id"].is_null());
        assert_eq!(bad["error"]["status"], "INVALID_REQUEST");
        assert_eq!(
            send(json!({"jsonrpc":"2.0","id":2,"method":"detect","params":[]}))["error"]["status"],
            "INVALID_REQUEST"
        );
        assert_eq!(
            send(
                json!({"jsonrpc":"2.0","id":3,"method":"translate.text","params":{"text":"hi","to":"de","backend":"llama-cli:foo"}})
            )["error"]["status"],
            "BACKEND_NOT_ALLOWED"
        );
    }
}
