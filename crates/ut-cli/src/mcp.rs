use std::io::{self, BufRead, Write};
use std::path::{Component, Path, PathBuf};

use serde_json::{Value, json};
use ut_core::{CancelToken, CollisionPolicy, Glossary, StyleProfile, UtError, UtResult};
use ut_engine::{
    TranslateJobOptions, detect_file_language, inspect_file, load_review_rows, translate_file,
    translate_text,
};
use ut_ooxml::OoxmlPolicy;

/// Resolve and strictly confine an existing path inside `root_canon`.
/// Blocks `..` traversal, alternate roots, and symlinks pointing outside `root_canon`.
pub fn confine_existing_path(root_canon: &Path, raw: &str) -> UtResult<PathBuf> {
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
    if !canon.starts_with(root_canon) {
        return Err(UtError::SecurityRefusal {
            code: "PATH_CONFINEMENT_DENIED".into(),
            message: format!(
                "Path '{}' resolves outside --allow-root '{}'",
                raw,
                root_canon.display()
            ),
        });
    }
    Ok(canon)
}

/// Resolve and strictly confine a target output/DB file path (which may not exist yet) inside `root_canon`.
pub fn confine_target_path(root_canon: &Path, raw: &str) -> UtResult<PathBuf> {
    let candidate = Path::new(raw);
    for comp in candidate.components() {
        if matches!(comp, Component::ParentDir) {
            return Err(UtError::SecurityRefusal {
                code: "PATH_CONFINEMENT_DENIED".into(),
                message: format!("Parent directory traversal ('..') refused in target path '{raw}'"),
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
        message: format!("Parent directory for '{}' does not exist inside allow-root: {e}", raw),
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
    Ok(parent_canon.join(file_name))
}

/// Run a thin, zero-network, path-confined Model Context Protocol (`2024-11-05`) JSON-RPC 2.0 server over stdio.
pub fn run_mcp_stdio_server(allow_root: &Path) -> UtResult<()> {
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
    let stdout = io::stdout();
    let mut out = stdout.lock();

    for line_res in stdin.lock().lines() {
        let Ok(line) = line_res else {
            break;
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
                match dispatch_tool(&root_canon, tool_name, &args) {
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
                    "path": { "type": "string" }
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

fn dispatch_tool(root_canon: &Path, name: &str, args: &Value) -> UtResult<Value> {
    match name {
        "ut_inspect_file" => {
            let raw = req_str(args, "path")?;
            let path = confine_existing_path(root_canon, raw)?;
            let rep = inspect_file(&path, &OoxmlPolicy::default())?;
            Ok(serde_json::to_value(rep)?)
        }
        "ut_detect_language" => {
            if let Some(raw_path) = args.get("path").and_then(Value::as_str) {
                let path = confine_existing_path(root_canon, raw_path)?;
                Ok(serde_json::to_value(detect_file_language(&path)?)?)
            } else {
                let text = req_str(args, "text")?;
                Ok(serde_json::to_value(ut_core::detect_language(text))?)
            }
        }
        "ut_translate_text" => {
            let text = req_str(args, "text")?;
            let to = req_str(args, "to")?;
            let from = args.get("from").and_then(Value::as_str).unwrap_or("auto");
            let backend = args.get("backend").and_then(Value::as_str).unwrap_or("fake");
            let (tx, warns, model) = translate_text(
                text,
                from,
                to,
                backend,
                &TranslateJobOptions::default_worker_exe(),
                None,
                &StyleProfile::default_for(to),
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
            let backend = args.get("backend").and_then(Value::as_str).unwrap_or("fake");
            let project = args.get("project").and_then(Value::as_str).unwrap_or("mcp");
            let in_path = confine_existing_path(root_canon, raw_in)?;
            let out_path = match args.get("out_path").and_then(Value::as_str) {
                Some(raw_out) => Some(confine_target_path(root_canon, raw_out)?),
                None => None,
            };
            let db_path = match args.get("db_path").and_then(Value::as_str) {
                Some(raw_db) => Some(confine_target_path(root_canon, raw_db)?),
                None => Some(root_canon.join(".ut-mcp-jobs.utdb")),
            };
            let glossary = match args.get("glossary_path").and_then(Value::as_str) {
                Some(raw_g) => {
                    let gp = confine_existing_path(root_canon, raw_g)?;
                    let raw = std::fs::read_to_string(&gp)?;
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
                backend_spec: backend.into(),
                asr_spec: "fake".into(),
                worker_exe: TranslateJobOptions::default_worker_exe(),
                project_id: project.into(),
                db_path,
                glossary,
                style: StyleProfile::default_for(to),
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
            let backend = args
                .get("backend")
                .and_then(Value::as_str)
                .unwrap_or("fake:glossary");
            let card = ut_eval::run_eval_suite(
                backend,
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
