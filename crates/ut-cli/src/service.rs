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
    if sub != "create" {
        return Err(UtError::Usage(
            "translator manifest create <in_file> [--out <out_file>] --manifest <manifest.json> [--model-file <file>] [--langpack <pack>] [--receipt-file <file>] [--seed N] [--json]"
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

fn hash_regular_file(path: &Path) -> UtResult<Value> {
    hash_artifact(path, true)
}

fn hash_artifact(path: &Path, bounded: bool) -> UtResult<Value> {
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
    Ok(json!({
        "name": name,
        "sha256": digest.to_string(),
        "bytes": meta.len()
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
