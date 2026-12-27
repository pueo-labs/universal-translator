//! Standalone handlers for the linguistic interop commands:
//! `conllu inspect|export`, `tei extract|export`, `jsonl validate|convert`.
//!
//! This module depends only on `ut_core`, `ut_formats` and `serde_json`, so it can be compiled
//! either from `main.rs` (`mod interop_cmd;`) or directly from an integration test via
//! `#[path = "../src/interop_cmd.rs"]`. Wire-up from `main.rs`:
//!
//! ```text
//! "conllu" => interop_cmd::cmd_conllu(&args[1..], json_mode),
//! "tei"    => interop_cmd::cmd_tei(&args[1..], json_mode),
//! "jsonl"  => interop_cmd::cmd_jsonl(&args[1..], json_mode),
//! ```
#![allow(dead_code)]

use std::fs;
use std::io::{Read, Write};
use std::path::Path;

use serde_json::{Value, json};
use ut_core::{UtError, UtResult, sha256_bytes};
use ut_formats::linguistic_interop::{
    BilingualRecord, ConlluLimits, JsonlLimits, TeiLimits, extract_tei_segments, format_conllu,
    parse_conllu, read_bilingual_jsonl, render_igt_text, write_bilingual_jsonl,
    write_bilingual_tei,
};

/// Default per-input byte bound (`--max-bytes` overrides, up to [`HARD_MAX_INPUT_BYTES`]).
pub const DEFAULT_MAX_INPUT_BYTES: u64 = 64 * 1024 * 1024;
/// Absolute ceiling that `--max-bytes` cannot exceed.
pub const HARD_MAX_INPUT_BYTES: u64 = 1024 * 1024 * 1024;

/// Rendered command output. `success == false` means the command ran but found problems
/// (e.g. `jsonl validate` saw malformed lines); callers should print `stdout` and exit non-zero.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InteropOutput {
    pub stdout: String,
    pub success: bool,
}

fn usage(message: impl Into<String>) -> UtError {
    UtError::Usage(message.into())
}

struct Parsed {
    positional: Vec<String>,
    options: Vec<(String, String)>,
}

impl Parsed {
    fn opt(&self, name: &str) -> Option<&str> {
        self.options
            .iter()
            .rev()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

/// Parse `--flag value` options from `allowed` (value options) plus the ignored `--json` switch.
fn parse_args(args: &[String], allowed: &[&str]) -> UtResult<Parsed> {
    let mut positional = Vec::new();
    let mut options = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--json" {
            continue;
        }
        if let Some(name) = arg.strip_prefix("--") {
            if !allowed.contains(&name) {
                return Err(usage(format!("unknown option `{arg}`")));
            }
            let value = iter
                .next()
                .ok_or_else(|| usage(format!("option `{arg}` requires a value")))?;
            options.push((name.to_string(), value.clone()));
        } else {
            positional.push(arg.clone());
        }
    }
    Ok(Parsed {
        positional,
        options,
    })
}

fn one_input<'a>(parsed: &'a Parsed, usage_line: &str) -> UtResult<&'a str> {
    match parsed.positional.as_slice() {
        [one] => Ok(one),
        _ => Err(usage(usage_line.to_string())),
    }
}

fn parse_max_bytes(parsed: &Parsed) -> UtResult<u64> {
    match parsed.opt("max-bytes") {
        None => Ok(DEFAULT_MAX_INPUT_BYTES),
        Some(raw) => {
            let n: u64 = raw
                .parse()
                .map_err(|_| usage(format!("--max-bytes must be an integer, got `{raw}`")))?;
            if n == 0 || n > HARD_MAX_INPUT_BYTES {
                return Err(usage(format!(
                    "--max-bytes must be in 1..={HARD_MAX_INPUT_BYTES}"
                )));
            }
            Ok(n)
        }
    }
}

fn clamp_usize(n: u64) -> usize {
    usize::try_from(n).unwrap_or(usize::MAX)
}

/// Read a regular, non-symlink file of at most `max_bytes` bytes.
fn read_bounded(path: &str, max_bytes: u64) -> UtResult<Vec<u8>> {
    let path = Path::new(path);
    let meta = fs::symlink_metadata(path).map_err(|_| UtError::UnsupportedInput {
        code: "FILE_NOT_FOUND".into(),
        message: format!("input does not exist: {}", path.display()),
    })?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(UtError::SecurityRefusal {
            code: "SYMLINK_OR_NON_REGULAR".into(),
            message: "input must be a regular non-symlink file".into(),
        });
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(max_bytes + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max_bytes {
        return Err(UtError::SecurityRefusal {
            code: "INPUT_FILE_TOO_LARGE".into(),
            message: format!("input exceeded {max_bytes}-byte safety limit"),
        });
    }
    Ok(bytes)
}

fn read_text(path: &str, max_bytes: u64) -> UtResult<(String, String)> {
    let bytes = read_bounded(path, max_bytes)?;
    let sha = sha256_bytes(&bytes).to_string();
    let text = String::from_utf8(bytes).map_err(|_| usage("input must be valid UTF-8"))?;
    Ok((text, sha))
}

/// Write `content` to a new file; never overwrites.
fn write_new(path: &str, content: &str) -> UtResult<Value> {
    let target = Path::new(path);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                UtError::OutputCollision(path.to_string())
            } else {
                UtError::Io(e)
            }
        })?;
    file.write_all(content.as_bytes())?;
    file.flush()?;
    Ok(json!({
        "path": path,
        "bytes": content.len(),
        "sha256": sha256_bytes(content.as_bytes()).to_string(),
    }))
}

fn render_json(value: &Value) -> UtResult<String> {
    Ok(format!("{}\n", serde_json::to_string_pretty(value)?))
}

fn ok(stdout: String) -> UtResult<InteropOutput> {
    Ok(InteropOutput {
        stdout,
        success: true,
    })
}

/// Emit content to `--out` (recording the write) or inline.
fn deliver(
    command: &str,
    format: &str,
    content: String,
    out: Option<&str>,
    json_mode: bool,
    mut extra: serde_json::Map<String, Value>,
) -> UtResult<InteropOutput> {
    extra.insert("command".into(), json!(command));
    extra.insert("format".into(), json!(format));
    match out {
        Some(path) => {
            extra.insert("output".into(), write_new(path, &content)?);
            if json_mode {
                ok(render_json(&Value::Object(extra))?)
            } else {
                ok(format!("{command}: wrote {format} to {path}\n"))
            }
        }
        None if json_mode => {
            extra.insert("content".into(), json!(content));
            ok(render_json(&Value::Object(extra))?)
        }
        None => ok(content),
    }
}

// ---------------------------------------------------------------------------------------------
// conllu
// ---------------------------------------------------------------------------------------------

const CONLLU_USAGE: &str = "conllu inspect <file> [--max-bytes N] [--json] | conllu export <file> --format text|igt|igt-json|conllu [--out <path>] [--max-bytes N] [--json]";

pub fn run_conllu(args: &[String], json_mode: bool) -> UtResult<InteropOutput> {
    let (sub, rest) = args.split_first().ok_or_else(|| usage(CONLLU_USAGE))?;
    let parsed = parse_args(rest, &["format", "out", "max-bytes"])?;
    let file = one_input(&parsed, CONLLU_USAGE)?;
    let max_bytes = parse_max_bytes(&parsed)?;
    let (text, sha) = read_text(file, max_bytes)?;
    let limits = ConlluLimits {
        max_bytes: clamp_usize(max_bytes),
        ..ConlluLimits::default()
    };
    let doc = parse_conllu(&text, &limits)?;
    match sub.as_str() {
        "inspect" => {
            let stats = doc.stats();
            if json_mode {
                let sentences: Vec<Value> = doc
                    .sentences
                    .iter()
                    .map(|s| {
                        json!({
                            "sent_id": s.sent_id(),
                            "text": s.text(),
                            "token_lines": s.tokens.len(),
                        })
                    })
                    .collect();
                render_json(&json!({
                    "command": "conllu inspect",
                    "valid": true,
                    "source_sha256": sha,
                    "bytes": text.len(),
                    "stats": stats,
                    "sentences": sentences,
                }))
                .and_then(ok)
            } else {
                ok(format!(
                    "conllu: valid\nsentences: {}\nwords: {}\nmultiword_tokens: {}\nempty_nodes: {}\nsource_sha256: {sha}\n",
                    stats.sentences, stats.words, stats.multiword_tokens, stats.empty_nodes
                ))
            }
        }
        "export" => {
            let format = parsed
                .opt("format")
                .ok_or_else(|| usage("conllu export requires --format"))?;
            let content = match format {
                "text" => doc.to_plain_text(),
                "conllu" => format_conllu(&doc),
                "igt" => render_igt_text(&doc.to_igt()),
                "igt-json" => serde_json::to_string_pretty(&doc.to_igt())? + "\n",
                other => {
                    return Err(usage(format!(
                        "unknown --format `{other}` (text|igt|igt-json|conllu)"
                    )));
                }
            };
            let mut extra = serde_json::Map::new();
            extra.insert("source_sha256".into(), json!(sha));
            extra.insert("stats".into(), json!(doc.stats()));
            deliver(
                "conllu export",
                format,
                content,
                parsed.opt("out"),
                json_mode,
                extra,
            )
        }
        other => Err(usage(format!(
            "unknown conllu subcommand `{other}`; {CONLLU_USAGE}"
        ))),
    }
}

pub fn cmd_conllu(args: &[String], json_mode: bool) -> UtResult<()> {
    finish(run_conllu(args, json_mode)?)
}

// ---------------------------------------------------------------------------------------------
// tei
// ---------------------------------------------------------------------------------------------

const TEI_USAGE: &str = "tei extract <file.xml> [--out <path>] [--max-bytes N] [--json] | tei export <file.jsonl> --out <file.xml> [--title T] [--max-bytes N] [--json]";

fn tei_limits(max_bytes: u64) -> TeiLimits {
    TeiLimits {
        max_bytes: clamp_usize(max_bytes),
        ..TeiLimits::default()
    }
}

pub fn run_tei(args: &[String], json_mode: bool) -> UtResult<InteropOutput> {
    let (sub, rest) = args.split_first().ok_or_else(|| usage(TEI_USAGE))?;
    let parsed = parse_args(rest, &["out", "title", "max-bytes"])?;
    let file = one_input(&parsed, TEI_USAGE)?;
    let max_bytes = parse_max_bytes(&parsed)?;
    let (text, sha) = read_text(file, max_bytes)?;
    match sub.as_str() {
        "extract" => {
            let extraction = extract_tei_segments(&text, &tei_limits(max_bytes))?;
            if json_mode && parsed.opt("out").is_none() {
                return render_json(&json!({
                    "command": "tei extract",
                    "source_sha256": sha,
                    "title": extraction.title,
                    "lang": extraction.lang,
                    "segment_count": extraction.segments.len(),
                    "segments": extraction.segments,
                }))
                .and_then(ok);
            }
            let mut tsv = String::new();
            for seg in &extraction.segments {
                tsv.push_str(&format!(
                    "{}\t{}\t{}\n",
                    seg.id,
                    seg.lang.as_deref().unwrap_or("-"),
                    seg.text.replace(['\t', '\n', '\r'], " ")
                ));
            }
            let mut extra = serde_json::Map::new();
            extra.insert("source_sha256".into(), json!(sha));
            extra.insert("segment_count".into(), json!(extraction.segments.len()));
            deliver(
                "tei extract",
                "tsv",
                tsv,
                parsed.opt("out"),
                json_mode,
                extra,
            )
        }
        "export" => {
            let out = parsed
                .opt("out")
                .ok_or_else(|| usage("tei export requires --out"))?;
            let records = strict_records(&text, max_bytes)?;
            let title = parsed.opt("title").unwrap_or("Parallel corpus");
            let xml = write_bilingual_tei(&records, title)?;
            let mut extra = serde_json::Map::new();
            extra.insert("source_sha256".into(), json!(sha));
            extra.insert("records".into(), json!(records.len()));
            deliver("tei export", "tei-xml", xml, Some(out), json_mode, extra)
        }
        other => Err(usage(format!(
            "unknown tei subcommand `{other}`; {TEI_USAGE}"
        ))),
    }
}

pub fn cmd_tei(args: &[String], json_mode: bool) -> UtResult<()> {
    finish(run_tei(args, json_mode)?)
}

// ---------------------------------------------------------------------------------------------
// jsonl
// ---------------------------------------------------------------------------------------------

const JSONL_USAGE: &str = "jsonl validate <file> [--max-malformed N] [--max-bytes N] [--json] | jsonl convert <file> --to jsonl|tei [--out <path>] [--title T] [--max-bytes N] [--json]";

fn jsonl_limits(max_bytes: u64, max_malformed: usize) -> JsonlLimits {
    JsonlLimits {
        max_bytes: clamp_usize(max_bytes),
        max_malformed,
        ..JsonlLimits::default()
    }
}

/// Read records and refuse if there is any malformed line.
fn strict_records(text: &str, max_bytes: u64) -> UtResult<Vec<BilingualRecord>> {
    let report = read_bilingual_jsonl(text, &jsonl_limits(max_bytes, 0))?;
    Ok(report.records)
}

pub fn run_jsonl(args: &[String], json_mode: bool) -> UtResult<InteropOutput> {
    let (sub, rest) = args.split_first().ok_or_else(|| usage(JSONL_USAGE))?;
    let parsed = parse_args(rest, &["max-malformed", "to", "out", "title", "max-bytes"])?;
    let file = one_input(&parsed, JSONL_USAGE)?;
    let max_bytes = parse_max_bytes(&parsed)?;
    let (text, sha) = read_text(file, max_bytes)?;
    match sub.as_str() {
        "validate" => {
            let max_malformed = match parsed.opt("max-malformed") {
                None => JsonlLimits::default().max_malformed,
                Some(raw) => raw.parse().map_err(|_| {
                    usage(format!("--max-malformed must be an integer, got `{raw}`"))
                })?,
            };
            let report = read_bilingual_jsonl(&text, &jsonl_limits(max_bytes, max_malformed))?;
            let valid = report.issues.is_empty();
            let stdout = if json_mode {
                render_json(&json!({
                    "command": "jsonl validate",
                    "valid": valid,
                    "source_sha256": sha,
                    "records": report.records.len(),
                    "lines_read": report.lines_read,
                    "blank_lines": report.blank_lines,
                    "issues": report.issues,
                }))?
            } else {
                let mut s = format!(
                    "jsonl: {}\nrecords: {}\nmalformed: {}\nsource_sha256: {sha}\n",
                    if valid { "valid" } else { "INVALID" },
                    report.records.len(),
                    report.issues.len()
                );
                for issue in &report.issues {
                    s.push_str(&format!(
                        "  line {}: {} ({})\n",
                        issue.line, issue.code, issue.message
                    ));
                }
                s
            };
            Ok(InteropOutput {
                stdout,
                success: valid,
            })
        }
        "convert" => {
            let to = parsed
                .opt("to")
                .ok_or_else(|| usage("jsonl convert requires --to jsonl|tei"))?;
            let records = strict_records(&text, max_bytes)?;
            let content = match to {
                "jsonl" => write_bilingual_jsonl(&records)?,
                "tei" => {
                    write_bilingual_tei(&records, parsed.opt("title").unwrap_or("Parallel corpus"))?
                }
                other => return Err(usage(format!("unknown --to `{other}` (jsonl|tei)"))),
            };
            let mut extra = serde_json::Map::new();
            extra.insert("source_sha256".into(), json!(sha));
            extra.insert("records".into(), json!(records.len()));
            deliver(
                "jsonl convert",
                to,
                content,
                parsed.opt("out"),
                json_mode,
                extra,
            )
        }
        other => Err(usage(format!(
            "unknown jsonl subcommand `{other}`; {JSONL_USAGE}"
        ))),
    }
}

pub fn cmd_jsonl(args: &[String], json_mode: bool) -> UtResult<()> {
    finish(run_jsonl(args, json_mode)?)
}

/// Print and convert a failed validation into a non-zero exit via `UtError`.
fn finish(output: InteropOutput) -> UtResult<()> {
    print!("{}", output.stdout);
    if output.success {
        Ok(())
    } else {
        Err(UtError::UnsupportedInput {
            code: "INTEROP_VALIDATION_FAILED".into(),
            message: "input has malformed records (see report above)".into(),
        })
    }
}
