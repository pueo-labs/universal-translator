use std::collections::HashSet;
use std::io::{self, BufRead, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::{Value, json};
use ut_core::{CancelToken, CollisionPolicy, Glossary, StyleProfile, UtError, UtResult};
use ut_engine::{
    TranslateJobOptions, inspect_file, load_review_rows, resume_job, translate_file, translate_text,
};
use ut_ooxml::OoxmlPolicy;
use ut_store::UtStore;

const MAX_MCP_LINE_BYTES: usize = 4 * 1024 * 1024;
const MAX_MCP_TEXT_BYTES: usize = 64 * 1024;
const MAX_MCP_GLOSSARY_BYTES: u64 = 4 * 1024 * 1024;
const MAX_MCP_TEXT_RESPONSE_BYTES: usize = 20_000;
const MIN_MCP_BUDGET_MS: u64 = 100;
const MAX_MCP_BUDGET_MS: u64 = 300_000;
const MCP_DISCOVER_TTL_MS: u64 = 300_000;

fn read_bounded_utf8_file(path: &Path, max_bytes: u64, label: &str) -> UtResult<String> {
    use std::io::Read;
    let file = std::fs::File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(UtError::SecurityRefusal {
            code: "PATH_CONFINEMENT_DENIED".into(),
            message: format!("{label} must be a regular confined file"),
        });
    }
    let mut buf = Vec::new();
    file.take(max_bytes + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > max_bytes {
        return Err(UtError::SecurityRefusal {
            code: "INPUT_FILE_TOO_LARGE".into(),
            message: format!("{label} exceeded {max_bytes}-byte safety cap"),
        });
    }
    String::from_utf8(buf).map_err(|_| UtError::Usage(format!("{label} must be valid UTF-8")))
}

/// Reject Windows UNC/device paths, NTFS alternate data streams, drive-relative paths,
/// control characters, parent traversals, and DOS reserved device names BEFORE calling
/// `std::fs::canonicalize` (which on Windows could otherwise trigger outbound SMB/NTLM!).
pub fn reject_unsafe_raw_path(raw: &str) -> UtResult<()> {
    if raw.trim().is_empty() {
        return Err(UtError::SecurityRefusal {
            code: "PATH_CONFINEMENT_DENIED".into(),
            message: "Empty path refused".into(),
        });
    }
    if raw.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err(UtError::SecurityRefusal {
            code: "PATH_CONFINEMENT_DENIED".into(),
            message: "Control character in path refused".into(),
        });
    }
    let bytes = raw.as_bytes();
    let mixed_unc_or_device =
        (bytes.len() >= 2 && matches!(bytes[0], b'\\' | b'/') && matches!(bytes[1], b'\\' | b'/'))
            || raw.starts_with(r"\?\")
            || raw.starts_with(r"\.\")
            || (cfg!(windows) && raw.starts_with('\\'));
    if mixed_unc_or_device {
        return Err(UtError::SecurityRefusal {
            code: "PATH_CONFINEMENT_DENIED".into(),
            message: format!("UNC or device path '{raw}' refused"),
        });
    }
    let colon_scan_start = if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
    {
        if !matches!(bytes.get(2), Some(b'\\' | b'/')) {
            return Err(UtError::SecurityRefusal {
                code: "PATH_CONFINEMENT_DENIED".into(),
                message: format!("Drive-relative path '{raw}' refused"),
            });
        }
        2
    } else {
        0
    };
    if raw[colon_scan_start..].contains(':') {
        return Err(UtError::SecurityRefusal {
            code: "PATH_CONFINEMENT_DENIED".into(),
            message: format!("Alternate data stream or colon syntax in '{raw}' refused"),
        });
    }
    for segment in raw[colon_scan_start..].split(['/', '\\']) {
        if segment == ".." {
            return Err(UtError::SecurityRefusal {
                code: "PATH_CONFINEMENT_DENIED".into(),
                message: format!("Parent directory traversal ('..') refused in path '{raw}'"),
            });
        }
        let stem = segment
            .split('.')
            .next()
            .unwrap_or("")
            .trim_end_matches(' ');
        let upper = stem.to_ascii_uppercase();
        if matches!(
            upper.as_str(),
            "CON"
                | "PRN"
                | "AUX"
                | "NUL"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        ) {
            return Err(UtError::SecurityRefusal {
                code: "PATH_CONFINEMENT_DENIED".into(),
                message: format!("Reserved DOS device name in path '{raw}' refused"),
            });
        }
    }
    Ok(())
}

/// Resolve and strictly confine an existing path inside `root_canon`.
/// Blocks `..` traversal, UNC/ADS/device paths, alternate roots, and symlinks pointing outside `root_canon`.
pub fn confine_existing_path(root_canon: &Path, raw: &str) -> UtResult<PathBuf> {
    reject_unsafe_raw_path(raw)?;
    let candidate = Path::new(raw);
    let joined = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        root_canon.join(candidate)
    };
    let canon = std::fs::canonicalize(&joined).map_err(|e| UtError::SecurityRefusal {
        code: "PATH_CONFINEMENT_DENIED".into(),
        message: format!("Cannot resolve confined path '{}': {e}", raw),
    })?;
    if !canon.starts_with(root_canon) || !canon.is_file() {
        return Err(UtError::SecurityRefusal {
            code: "PATH_CONFINEMENT_DENIED".into(),
            message: format!(
                "Path '{}' does not resolve to a regular file inside --allow-root '{}'",
                raw,
                root_canon.display()
            ),
        });
    }
    Ok(canon)
}

/// Resolve and strictly confine a target output/DB file path (which may not exist yet) inside `root_canon`.
pub fn confine_target_path(root_canon: &Path, raw: &str) -> UtResult<PathBuf> {
    reject_unsafe_raw_path(raw)?;
    let candidate = Path::new(raw);
    for comp in candidate.components() {
        if matches!(comp, Component::ParentDir) {
            return Err(UtError::SecurityRefusal {
                code: "PATH_CONFINEMENT_DENIED".into(),
                message: format!(
                    "Parent directory traversal ('..') refused in target path '{raw}'"
                ),
            });
        }
    }
    let joined = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        root_canon.join(candidate)
    };
    let parent = joined.parent().ok_or_else(|| UtError::SecurityRefusal {
        code: "PATH_CONFINEMENT_DENIED".into(),
        message: format!("Invalid target path '{raw}'"),
    })?;
    let file_name = joined.file_name().ok_or_else(|| UtError::SecurityRefusal {
        code: "PATH_CONFINEMENT_DENIED".into(),
        message: format!("Missing file name in target path '{raw}'"),
    })?;
    let parent_canon = std::fs::canonicalize(parent).map_err(|e| UtError::SecurityRefusal {
        code: "PATH_CONFINEMENT_DENIED".into(),
        message: format!(
            "Parent directory for '{}' does not exist inside allow-root: {e}",
            raw
        ),
    })?;
    if !parent_canon.starts_with(root_canon) {
        return Err(UtError::SecurityRefusal {
            code: "PATH_CONFINEMENT_DENIED".into(),
            message: format!(
                "Target path '{}' resolves outside --allow-root '{}'",
                raw,
                root_canon.display()
            ),
        });
    }
    let final_path = parent_canon.join(file_name);
    if let Ok(meta) = std::fs::symlink_metadata(&final_path) {
        if meta.file_type().is_symlink() {
            return Err(UtError::SecurityRefusal {
                code: "PATH_CONFINEMENT_DENIED".into(),
                message: format!("Refusing symlink leaf target path '{raw}'"),
            });
        }
    }
    Ok(final_path)
}

/// Strictly validate an MCP client-requested backend spec against the server's pinned backend
/// and safe deterministic test backends (`fake`, `fake:glossary`, `fake:expand`).
/// Blocks arbitrary binary execution (`llama-cli:`, `llama-server-gguf:`, `ollama:`) and DoS specs (`fake:slow:`).
fn resolve_mcp_backend(
    requested: Option<&str>,
    pinned_backend: Option<&str>,
    default_safe: &str,
) -> UtResult<String> {
    let spec = match requested {
        Some(s) if !s.trim().is_empty() => s.trim(),
        _ => return Ok(pinned_backend.unwrap_or(default_safe).to_string()),
    };
    if let Some(pinned) = pinned_backend {
        if spec == pinned {
            return Ok(spec.to_string());
        }
    }
    if matches!(spec, "fake" | "fake:glossary" | "fake:expand") {
        return Ok(spec.to_string());
    }
    Err(UtError::SecurityRefusal {
        code: "BACKEND_NOT_ALLOWED".into(),
        message: format!(
            "MCP client may not select arbitrary backend '{spec}'. Pin a local backend on the server via `translator mcp-serve --allow-root <dir> --backend <spec>`."
        ),
    })
}

fn read_bounded_mcp_line<R: BufRead>(reader: &mut R, max_bytes: usize) -> UtResult<Option<String>> {
    let mut buf = Vec::new();
    let mut total = 0usize;
    loop {
        let avail = reader.fill_buf()?;
        if avail.is_empty() {
            if buf.is_empty() {
                return Ok(None);
            }
            break;
        }
        if let Some(nl) = avail.iter().position(|&b| b == b'\n') {
            let take = nl + 1;
            if total + take > max_bytes {
                reader.consume(take);
                return Err(UtError::SecurityRefusal {
                    code: "MCP_MESSAGE_TOO_LARGE".into(),
                    message: format!("MCP JSON-RPC line exceeded {max_bytes}-byte safety cap"),
                });
            }
            buf.extend_from_slice(&avail[..take]);
            reader.consume(take);
            break;
        }
        let len = avail.len();
        if total + len > max_bytes {
            // Drain until newline or EOF so stream remains framed.
            reader.consume(len);
            loop {
                let rest = reader.fill_buf()?;
                if rest.is_empty() {
                    break;
                }
                if let Some(nl) = rest.iter().position(|&b| b == b'\n') {
                    reader.consume(nl + 1);
                    break;
                }
                let rlen = rest.len();
                reader.consume(rlen);
            }
            return Err(UtError::SecurityRefusal {
                code: "MCP_MESSAGE_TOO_LARGE".into(),
                message: format!("MCP JSON-RPC line exceeded {max_bytes}-byte safety cap"),
            });
        }
        buf.extend_from_slice(avail);
        total += len;
        reader.consume(len);
    }
    String::from_utf8(buf)
        .map(Some)
        .map_err(|_| UtError::Usage("Invalid UTF-8 in MCP JSON-RPC stream".into()))
}

/// Run a thin, zero-network, path-confined Model Context Protocol (`2026-07-28` + `2024-11-05`) JSON-RPC 2.0 server over stdio.
pub fn run_mcp_stdio_server(allow_root: &Path, pinned_backend: Option<&str>) -> UtResult<()> {
    let root_canon = std::fs::canonicalize(allow_root).map_err(|e| {
        UtError::Usage(format!(
            "Invalid --allow-root '{}': {e}",
            allow_root.display()
        ))
    })?;
    if !root_canon.is_dir() {
        return Err(UtError::Usage(format!(
            "--allow-root '{}' must be an existing directory",
            allow_root.display()
        )));
    }

    let stdin = io::stdin();
    let mut reader = stdin.lock();
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let mut modern_protocol = false;

    loop {
        let line = match read_bounded_mcp_line(&mut reader, MAX_MCP_LINE_BYTES) {
            Ok(Some(l)) => l,
            Ok(None) => break,
            Err(e) => {
                let err = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32600, "message": e.to_string() }
                });
                write_json_line(&mut out, &err)?;
                continue;
            }
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                let err = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("Parse error: {e}") }
                });
                write_json_line(&mut out, &err)?;
                continue;
            }
        };

        // JSON-RPC notifications have no `id` and expect no reply
        let Some(id) = req.get("id").cloned() else {
            continue;
        };
        let method = req.get("method").and_then(Value::as_str).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or_else(|| json!({}));
        let meta_version = req
            .get("_meta")
            .and_then(|m| m.get("protocolVersion"))
            .and_then(Value::as_str)
            .or_else(|| {
                params
                    .get("_meta")
                    .and_then(|m| m.get("protocolVersion"))
                    .and_then(Value::as_str)
            });
        let use_modern = modern_protocol || meta_version == Some("2026-07-28");

        let resp = match method {
            "server/discover" => {
                modern_protocol = true;
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": "2026-07-28",
                        "resultType": "complete",
                        "ttlMs": MCP_DISCOVER_TTL_MS,
                        "cacheScope": "session",
                        "capabilities": { "tools": {} },
                        "serverInfo": {
                            "name": "universal-translator-mcp",
                            "version": env!("CARGO_PKG_VERSION")
                        }
                    }
                })
            }
            "initialize" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": { "tools": {} },
                    "serverInfo": {
                        "name": "universal-translator-mcp",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }
            }),
            "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
            "tools/list" => {
                let mut result = json!({ "tools": tool_definitions() });
                if use_modern && let Some(obj) = result.as_object_mut() {
                    obj.insert("resultType".into(), json!("complete"));
                    obj.insert("ttlMs".into(), json!(MCP_DISCOVER_TTL_MS));
                    obj.insert("cacheScope".into(), json!("session"));
                }
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": result
                })
            }
            "tools/call" => {
                let tool_name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let args = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                let mut result = match dispatch_tool(&root_canon, pinned_backend, tool_name, &args)
                {
                    Ok(payload) => json!({
                        "content": [{ "type": "text", "text": build_bounded_text(&payload) }],
                        "structuredContent": payload,
                        "isError": false
                    }),
                    Err(e) => json!({
                        "content": [{ "type": "text", "text": json!({"error": e.to_string(), "exit_code": e.exit_code()}).to_string() }],
                        "isError": true
                    }),
                };
                if use_modern && let Some(obj) = result.as_object_mut() {
                    obj.insert("resultType".into(), json!("complete"));
                }
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": result
                })
            }
            other => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("Method not found: {other}") }
            }),
        };

        write_json_line(&mut out, &resp)?;
    }

    Ok(())
}

fn write_json_line(out: &mut impl Write, val: &Value) -> UtResult<()> {
    let s = serde_json::to_string(val)?;
    out.write_all(s.as_bytes())?;
    out.write_all(b"\n")?;
    out.flush()?;
    Ok(())
}

fn build_bounded_text(payload: &Value) -> String {
    let pretty = serde_json::to_string_pretty(payload).unwrap_or_default();
    if pretty.len() <= MAX_MCP_TEXT_RESPONSE_BYTES {
        return pretty;
    }
    let warnings_arr = payload.get("warnings").and_then(Value::as_array);
    let sample_warnings: Vec<&Value> = warnings_arr
        .map(|a| a.iter().take(5).collect())
        .unwrap_or_default();
    let summary = json!({
        "truncated_text": true,
        "structured_content_available": true,
        "status": payload.get("status").cloned().unwrap_or(Value::Null),
        "job_id": payload.get("job_id").cloned().unwrap_or(Value::Null),
        "backend": payload.get("backend").cloned().unwrap_or(Value::Null),
        "execution_mode": payload.get("execution_mode").cloned().unwrap_or(Value::Null),
        "output_path": payload.get("output_path").cloned().unwrap_or(Value::Null),
        "coverage": payload.get("coverage").cloned().unwrap_or(Value::Null),
        "warnings_count": warnings_arr.map_or(0, Vec::len),
        "warnings_sample": sample_warnings,
    });
    let compact = serde_json::to_string(&summary).unwrap_or_default();
    if compact.len() <= MAX_MCP_TEXT_RESPONSE_BYTES {
        return compact;
    }
    let mut end = MAX_MCP_TEXT_RESPONSE_BYTES.min(compact.len());
    while end > 0 && !compact.is_char_boundary(end) {
        end -= 1;
    }
    compact[..end].to_string()
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "ut_cancel_job",
            "description": "Cancel a paused or active translation job in a confined SQLite WAL store.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "job_id": { "type": "string" },
                    "db_path": { "type": "string" }
                },
                "required": ["job_id"]
            },
            "outputSchema": {
                "type": "object",
                "properties": {
                    "job_id": { "type": "string" },
                    "status": { "type": "string" }
                },
                "required": ["job_id", "status"]
            }
        },
        {
            "name": "ut_detect_language",
            "description": "Detect dominant language of a text string or file inside --allow-root locally with zero network egress.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "text": { "type": "string" },
                    "path": { "type": "string" },
                    "from": { "type": "string" },
                    "to": { "type": "string" }
                }
            },
            "outputSchema": {
                "type": "object",
                "properties": {
                    "lang": { "type": "string" },
                    "status": { "type": "string" },
                    "pair_support": { "type": "string" }
                },
                "required": ["lang", "status"]
            }
        },
        {
            "name": "ut_eval_run",
            "description": "Run the offline 6-category synthetic stress & adversarial evaluation suite against a local backend.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "backend": { "type": "string", "default": "fake:glossary" }
                }
            },
            "outputSchema": {
                "type": "object",
                "properties": {
                    "schema_version": { "type": "integer" }
                },
                "required": ["schema_version"]
            }
        },
        {
            "name": "ut_inspect_file",
            "description": "Inspect a local document or audio file inside --allow-root without running any model worker or network call.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "File path inside --allow-root" }
                },
                "required": ["path"]
            },
            "outputSchema": {
                "type": "object",
                "properties": {
                    "schema_version": { "type": "integer" },
                    "format": { "type": "string" },
                    "supported": { "type": "boolean" },
                    "translatable_segments": { "type": "integer" }
                },
                "required": ["schema_version", "format", "supported"]
            }
        },
        {
            "name": "ut_resume_job",
            "description": "Resume an interrupted or budget-paused translation job from SQLite segment checkpoints without changing its original settings.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "job_id": { "type": "string" },
                    "db_path": { "type": "string" },
                    "time_budget_ms": { "type": "integer", "minimum": 100, "maximum": 300000 }
                },
                "required": ["job_id"]
            },
            "outputSchema": {
                "type": "object",
                "properties": {
                    "status": { "type": "string" },
                    "job_id": { "type": "string" },
                    "backend": { "type": "string" },
                    "execution_mode": { "type": "string" },
                    "warnings": { "type": "array" }
                },
                "required": ["status", "job_id", "backend", "execution_mode", "warnings"]
            }
        },
        {
            "name": "ut_review_list",
            "description": "List stored segments and provenance badges for a document revision in a confined SQLite WAL store.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "doc_rev_id": { "type": "string" },
                    "db_path": { "type": "string" }
                },
                "required": ["doc_rev_id", "db_path"]
            },
            "outputSchema": {
                "type": "array",
                "items": { "type": "object" }
            }
        },
        {
            "name": "ut_translate_file",
            "description": "Translate a document or subtitle file inside --allow-root into a non-destructive copy (overwrite forbidden in MCP mode), optionally bounded by time_budget_ms.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "to": { "type": "string" },
                    "from": { "type": "string", "default": "auto" },
                    "out_path": { "type": "string" },
                    "formality": { "type": "string", "default": "default" },
                    "backend": { "type": "string", "default": "fake" },
                    "glossary_path": { "type": "string" },
                    "project": { "type": "string", "default": "mcp" },
                    "db_path": { "type": "string" },
                    "revise_from": { "type": "string" },
                    "time_budget_ms": { "type": "integer", "minimum": 100, "maximum": 300000 }
                },
                "required": ["path", "to"]
            },
            "outputSchema": {
                "type": "object",
                "properties": {
                    "status": { "type": "string" },
                    "job_id": { "type": "string" },
                    "backend": { "type": "string" },
                    "execution_mode": { "type": "string" },
                    "warnings": { "type": "array" }
                },
                "required": ["status", "job_id", "backend", "execution_mode", "warnings"]
            }
        },
        {
            "name": "ut_translate_text",
            "description": "Translate plain text locally via an isolated out-of-process worker with deterministic QA.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "text": { "type": "string" },
                    "from": { "type": "string", "default": "auto" },
                    "to": { "type": "string" },
                    "formality": { "type": "string", "default": "default" },
                    "backend": { "type": "string", "default": "fake" }
                },
                "required": ["text", "to"]
            },
            "outputSchema": {
                "type": "object",
                "properties": {
                    "schema_version": { "type": "integer" },
                    "translation": { "type": "string" },
                    "backend": { "type": "string" },
                    "execution_mode": { "type": "string" },
                    "warnings": { "type": "array" }
                },
                "required": ["schema_version", "translation", "backend", "execution_mode", "warnings"]
            }
        }
    ])
}

fn synthetic_warning_json() -> Value {
    json!({
        "code": "SYNTHETIC_BACKEND",
        "severity": "warning",
        "locator": Value::Null,
        "message": "Synthetic deterministic fake backend used; output is for offline demo/testing only, not a real model translation."
    })
}

fn finalize_translation_payload(
    mut payload: Value,
    backend_id: &str,
    execution_mode: &str,
) -> Value {
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("backend".into(), json!(backend_id));
        obj.insert("execution_mode".into(), json!(execution_mode));
        if execution_mode == "deterministic_fake" {
            let warns = obj.entry("warnings").or_insert_with(|| json!([]));
            if let Some(arr) = warns.as_array_mut() {
                arr.push(synthetic_warning_json());
            }
        }
    }
    payload
}

fn parse_budget_ms(args: &Value) -> UtResult<Option<u64>> {
    let Some(raw) = args.get("time_budget_ms") else {
        return Ok(None);
    };
    if raw.is_null() {
        return Ok(None);
    }
    let ms = raw
        .as_u64()
        .filter(|ms| (MIN_MCP_BUDGET_MS..=MAX_MCP_BUDGET_MS).contains(ms))
        .ok_or_else(|| {
            UtError::Usage(format!(
                "time_budget_ms must be an integer between {MIN_MCP_BUDGET_MS} and {MAX_MCP_BUDGET_MS}"
            ))
        })?;
    Ok(Some(ms))
}

fn run_with_time_budget<T, F>(budget_ms: Option<u64>, f: F) -> (UtResult<T>, bool)
where
    F: FnOnce(&CancelToken) -> UtResult<T>,
{
    let cancel = CancelToken::new();
    let Some(ms) = budget_ms else {
        return (f(&cancel), false);
    };
    let hit = Arc::new(AtomicBool::new(false));
    let hit_bg = Arc::clone(&hit);
    let cancel_bg = cancel.clone();
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    let timer = std::thread::spawn(move || {
        if let Err(std::sync::mpsc::RecvTimeoutError::Timeout) =
            done_rx.recv_timeout(Duration::from_millis(ms))
        {
            hit_bg.store(true, Ordering::SeqCst);
            cancel_bg.cancel();
        }
    });
    let res = f(&cancel);
    let _ = done_tx.send(());
    let _ = timer.join();
    (res, hit.load(Ordering::SeqCst))
}

fn build_budget_paused_payload(
    db_path: &Path,
    db_label: &str,
    target_job_id: Option<&str>,
    prev_ids: &HashSet<String>,
    backend_spec: &str,
) -> UtResult<Value> {
    let store = UtStore::open(db_path)?;
    let job = if let Some(jid) = target_job_id {
        store.get_job(jid)?
    } else {
        store
            .list_jobs(50)?
            .into_iter()
            .find(|j| !prev_ids.contains(&j.job_id.0))
    }
    .ok_or(UtError::Cancelled)?;

    let doc_rev_id = format!("rev:{}", job.job_id.0);
    let (total_segments, completed_segments) = match store.load_doc_segments(&doc_rev_id) {
        Ok(segs) => {
            let mut done = 0usize;
            for seg in &segs {
                if store.load_active_revision(&seg.seg_id)?.is_some() {
                    done += 1;
                }
            }
            (segs.len(), done)
        }
        Err(_) => (0, 0),
    };
    let is_fake = backend_spec == "fake" || backend_spec.starts_with("fake:");
    let backend_id = if is_fake { "fake" } else { backend_spec };
    let exec_mode = if is_fake {
        "deterministic_fake"
    } else {
        "local_isolated_worker"
    };
    let payload = json!({
        "schema_version": ut_core::SCHEMA_VERSION,
        "status": "budget_paused",
        "resumable": true,
        "job_id": job.job_id.0,
        "db_path": db_label,
        "completed_segments": completed_segments,
        "total_segments": total_segments,
        "warnings": [],
        "next_action": "Call ut_resume_job with job_id and db_path to continue from saved checkpoints."
    });
    Ok(finalize_translation_payload(payload, backend_id, exec_mode))
}

fn dispatch_tool(
    root_canon: &Path,
    pinned_backend: Option<&str>,
    name: &str,
    args: &Value,
) -> UtResult<Value> {
    match name {
        "ut_inspect_file" => {
            let raw = req_str(args, "path")?;
            let path = confine_existing_path(root_canon, raw)?;
            let rep = inspect_file(&path, &OoxmlPolicy::default())?;
            Ok(serde_json::to_value(rep)?)
        }
        "ut_detect_language" => {
            let report = if let Some(raw_path) = args.get("path").and_then(Value::as_str) {
                let path = confine_existing_path(root_canon, raw_path)?;
                ut_engine::identify_file(&path)?
            } else {
                ut_core::identify_text(req_str(args, "text")?)
            };
            Ok(serde_json::to_value(ut_engine::identify_route(
                report,
                args.get("from").and_then(Value::as_str).unwrap_or("auto"),
                args.get("to").and_then(Value::as_str),
                pinned_backend.unwrap_or("fake"),
            )?)?)
        }
        "ut_translate_text" => {
            let text = req_str(args, "text")?;
            if text.len() > MAX_MCP_TEXT_BYTES {
                return Err(UtError::SecurityRefusal {
                    code: "TEXT_TOO_LARGE".into(),
                    message: format!(
                        "Input text exceeded {MAX_MCP_TEXT_BYTES}-byte MCP safety limit"
                    ),
                });
            }
            let to = req_str(args, "to")?;
            let from = args.get("from").and_then(Value::as_str).unwrap_or("auto");
            let formality = args
                .get("formality")
                .and_then(Value::as_str)
                .unwrap_or("default");
            ut_core::validate_lang_code(from, true)?;
            ut_core::validate_lang_code(to, false)?;
            ut_core::validate_formality(formality)?;
            let mut style = StyleProfile::default_for(to);
            style.formality = formality.trim().to_ascii_lowercase();
            let backend = resolve_mcp_backend(
                args.get("backend").and_then(Value::as_str),
                pinned_backend,
                "fake",
            )?;
            let (tx, warns, model) = translate_text(
                text,
                from,
                to,
                &backend,
                &TranslateJobOptions::default_worker_exe(),
                None,
                &style,
                &CancelToken::new(),
            )?;
            let backend_id = model.backend_id.clone();
            let exec_mode = model.execution_mode.clone();
            let payload = json!({
                "schema_version": ut_core::SCHEMA_VERSION,
                "translation": tx,
                "warnings": warns,
                "model": model
            });
            Ok(finalize_translation_payload(
                payload,
                &backend_id,
                &exec_mode,
            ))
        }
        "ut_translate_file" => {
            let raw_in = req_str(args, "path")?;
            let to = req_str(args, "to")?;
            let from = args.get("from").and_then(Value::as_str).unwrap_or("auto");
            let formality = args
                .get("formality")
                .and_then(Value::as_str)
                .unwrap_or("default");
            ut_core::validate_lang_code(from, true)?;
            ut_core::validate_lang_code(to, false)?;
            ut_core::validate_formality(formality)?;
            let budget_ms = parse_budget_ms(args)?;
            let mut style = StyleProfile::default_for(to);
            style.formality = formality.trim().to_ascii_lowercase();
            let backend = resolve_mcp_backend(
                args.get("backend").and_then(Value::as_str),
                pinned_backend,
                "fake",
            )?;
            let project = args.get("project").and_then(Value::as_str).unwrap_or("mcp");
            let in_path = confine_existing_path(root_canon, raw_in)?;
            let out_path = match args.get("out_path").and_then(Value::as_str) {
                Some(raw_out) => Some(confine_target_path(root_canon, raw_out)?),
                None => {
                    let derived = ut_store::derive_output_path(&in_path, to);
                    let rel =
                        derived
                            .strip_prefix(root_canon)
                            .map_err(|_| UtError::SecurityRefusal {
                                code: "PATH_CONFINEMENT_DENIED".into(),
                                message: "Derived default output path escaped --allow-root".into(),
                            })?;
                    Some(confine_target_path(root_canon, &rel.to_string_lossy())?)
                }
            };
            let db_label = args
                .get("db_path")
                .and_then(Value::as_str)
                .unwrap_or(".ut-mcp-jobs.utdb")
                .to_string();
            let db_path = confine_target_path(root_canon, &db_label)?;
            let glossary = match args.get("glossary_path").and_then(Value::as_str) {
                Some(raw_g) => {
                    let gp = confine_existing_path(root_canon, raw_g)?;
                    let raw = read_bounded_utf8_file(&gp, MAX_MCP_GLOSSARY_BYTES, "Glossary")?;
                    let g = if raw.contains("<tbx") {
                        Glossary::from_tbx(raw_g, &raw)
                    } else {
                        Glossary::from_delimited(raw_g, &raw, from, to)
                    };
                    Some(g)
                }
                None => None,
            };

            let prev_ids: HashSet<String> = if budget_ms.is_some() && db_path.exists() {
                UtStore::open(&db_path)?
                    .list_jobs(50)?
                    .into_iter()
                    .map(|j| j.job_id.0)
                    .collect()
            } else {
                HashSet::new()
            };

            let opts = TranslateJobOptions {
                input_path: in_path,
                output_path: out_path,
                source_lang: from.into(),
                target_lang: to.into(),
                backend_spec: backend.clone(),
                asr_spec: "fake".into(),
                worker_exe: TranslateJobOptions::default_worker_exe(),
                project_id: project.into(),
                db_path: Some(db_path.clone()),
                glossary,
                style,
                // Hard safety boundary: MCP mode NEVER allows overwrite!
                collision: CollisionPolicy::NextAvailable,
                allow_ffmpeg: false,
                bilingual_subtitles: false,
                subtitle_mode: ut_engine::SubtitleMode::PreserveCues,
                write_receipt_file: false,
                ooxml_policy: OoxmlPolicy::default(),
                revise_from_doc_rev_id: args
                    .get("revise_from")
                    .and_then(Value::as_str)
                    .map(ToString::to_string),
                concurrency: 1,
            };
            let (res, budget_hit) =
                run_with_time_budget(budget_ms, |cancel| translate_file(&opts, cancel));
            match res {
                Ok(receipt) => {
                    let backend_id = receipt.model.backend_id.clone();
                    let exec_mode = receipt.model.execution_mode.clone();
                    let val = serde_json::to_value(receipt)?;
                    Ok(finalize_translation_payload(val, &backend_id, &exec_mode))
                }
                Err(UtError::Cancelled) if budget_hit => {
                    build_budget_paused_payload(&db_path, &db_label, None, &prev_ids, &backend)
                }
                Err(e) => Err(e),
            }
        }
        "ut_resume_job" => {
            let job_id = req_str(args, "job_id")?;
            let db_label = args
                .get("db_path")
                .and_then(Value::as_str)
                .unwrap_or(".ut-mcp-jobs.utdb")
                .to_string();
            let db_path = confine_existing_path(root_canon, &db_label)?;
            let budget_ms = parse_budget_ms(args)?;
            let job = UtStore::open(&db_path)?
                .get_job(job_id)?
                .ok_or_else(|| UtError::Usage(format!("Job '{job_id}' not found")))?;
            let validated_backend =
                resolve_mcp_backend(Some(&job.model_id), pinned_backend, "fake")?;
            let prev_ids = HashSet::new();
            let (res, budget_hit) = run_with_time_budget(budget_ms, |cancel| {
                resume_job(
                    job_id,
                    &db_path,
                    &TranslateJobOptions::default_worker_exe(),
                    None,
                    None,
                    CollisionPolicy::NextAvailable,
                    cancel,
                )
            });
            match res {
                Ok(receipt) => {
                    let backend_id = receipt.model.backend_id.clone();
                    let exec_mode = receipt.model.execution_mode.clone();
                    let val = serde_json::to_value(receipt)?;
                    Ok(finalize_translation_payload(val, &backend_id, &exec_mode))
                }
                Err(UtError::Cancelled) if budget_hit => build_budget_paused_payload(
                    &db_path,
                    &db_label,
                    Some(job_id),
                    &prev_ids,
                    &validated_backend,
                ),
                Err(e) => Err(e),
            }
        }
        "ut_cancel_job" => {
            let job_id = req_str(args, "job_id")?;
            let db_label = args
                .get("db_path")
                .and_then(Value::as_str)
                .unwrap_or(".ut-mcp-jobs.utdb");
            let db_path = confine_existing_path(root_canon, db_label)?;
            let mut store = UtStore::open(&db_path)?;
            let job = store
                .get_job(job_id)?
                .ok_or_else(|| UtError::Usage(format!("Job '{job_id}' not found")))?;
            if job.staged_path.is_some()
                || matches!(
                    job.state.as_str(),
                    "completed" | "completed_with_warnings" | "partial"
                )
            {
                return Err(UtError::Usage(
                    "Cannot cancel a job that already produced output".into(),
                ));
            }
            if job.state != "cancelled" {
                store.update_job_state(&job.job_id, "cancelled", None, None, None)?;
            }
            Ok(json!({
                "job_id": job.job_id.0,
                "status": "cancelled"
            }))
        }
        "ut_review_list" => {
            let rev_id = req_str(args, "doc_rev_id")?;
            let raw_db = req_str(args, "db_path")?;
            let db = confine_existing_path(root_canon, raw_db)?;
            let rows = load_review_rows(&db, rev_id)?;
            Ok(serde_json::to_value(rows)?)
        }
        "ut_eval_run" => {
            let backend = resolve_mcp_backend(
                args.get("backend").and_then(Value::as_str),
                pinned_backend,
                "fake:glossary",
            )?;
            let card = ut_eval::run_eval_suite(
                &backend,
                &TranslateJobOptions::default_worker_exe(),
                &CancelToken::new(),
            )?;
            Ok(serde_json::to_value(card)?)
        }
        other => Err(UtError::Usage(format!("Unknown MCP tool '{other}'"))),
    }
}

fn req_str<'a>(args: &'a Value, key: &str) -> UtResult<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| UtError::Usage(format!("Missing required string parameter '{key}'")))
}
