use std::io::{self, BufRead, Write};
use std::path::{Component, Path, PathBuf};

use serde_json::{Value, json};
use ut_core::{CancelToken, CollisionPolicy, Glossary, StyleProfile, UtError, UtResult};
use ut_engine::{
    TranslateJobOptions, inspect_file, load_review_rows, translate_file, translate_text,
};
use ut_ooxml::OoxmlPolicy;

const MAX_MCP_LINE_BYTES: usize = 4 * 1024 * 1024;
const MAX_MCP_TEXT_BYTES: usize = 64 * 1024;
const MAX_MCP_GLOSSARY_BYTES: u64 = 4 * 1024 * 1024;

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

/// Run a thin, zero-network, path-confined Model Context Protocol (`2024-11-05`) JSON-RPC 2.0 server over stdio.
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

        let resp = match method {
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
            "tools/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "tools": tool_definitions() }
            }),
            "tools/call" => {
                let tool_name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let args = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                match dispatch_tool(&root_canon, pinned_backend, tool_name, &args) {
                    Ok(payload) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{ "type": "text", "text": serde_json::to_string_pretty(&payload).unwrap_or_default() }],
                            "isError": false
                        }
                    }),
                    Err(e) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{ "type": "text", "text": json!({"error": e.to_string(), "exit_code": e.exit_code()}).to_string() }],
                            "isError": true
                        }
                    }),
                }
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

fn tool_definitions() -> Value {
    json!([
        {
            "name": "ut_inspect_file",
            "description": "Inspect a local document or audio file inside --allow-root without running any model worker or network call.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "File path inside --allow-root" }
                },
                "required": ["path"]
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
            }
        },
        {
            "name": "ut_translate_file",
            "description": "Translate a document or subtitle file inside --allow-root into a non-destructive copy (overwrite forbidden in MCP mode).",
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
                    "revise_from": { "type": "string" }
                },
                "required": ["path", "to"]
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
            }
        }
    ])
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
            Ok(json!({
                "schema_version": ut_core::SCHEMA_VERSION,
                "translation": tx,
                "warnings": warns,
                "model": model
            }))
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
            let db_path = match args.get("db_path").and_then(Value::as_str) {
                Some(raw_db) => Some(confine_target_path(root_canon, raw_db)?),
                None => Some(confine_target_path(root_canon, ".ut-mcp-jobs.utdb")?),
            };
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

            let opts = TranslateJobOptions {
                input_path: in_path,
                output_path: out_path,
                source_lang: from.into(),
                target_lang: to.into(),
                backend_spec: backend,
                asr_spec: "fake".into(),
                worker_exe: TranslateJobOptions::default_worker_exe(),
                project_id: project.into(),
                db_path,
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
            };
            let receipt = translate_file(&opts, &CancelToken::new())?;
            Ok(serde_json::to_value(receipt)?)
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
