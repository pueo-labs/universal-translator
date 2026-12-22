//! CLI `translator agent` runner: Pi-style Print (`-p`), interactive REPL, and JSON-RPC (`--rpc`).
//! Also provides `build_runtime` + hardened public-HTTPS fetcher shared with `translator tui`.

use std::io::{self, BufRead, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};
use ut_core::{UtError, UtResult, sanitize_terminal_text};
use ut_engine::default_db_path;
use ut_engine::harness::{HarnessReply, HarnessRuntime, SessionTree, load_ability_packs};
use ut_store::{AvatarStyle, OnlineTier, PrivacyMode, UtStore, normalized_host};

use super::*;

const MAX_RPC_LINE_BYTES: usize = 64 * 1024;
const MAX_RPC_REQUESTS: usize = 4096;
const MAX_FETCH_BYTES: u64 = 1024 * 1024;

fn is_public_ipv4(addr: Ipv4Addr) -> bool {
    let [a, b, c, _] = addr.octets();
    !(addr.is_private()
        || addr.is_loopback()
        || addr.is_link_local()
        || addr.is_documentation()
        || a == 0
        || a >= 224
        || (a == 100 && (64..=127).contains(&b))
        || (a == 192 && ((b == 0 && c == 0) || (b == 88 && c == 99)))
        || (a == 198 && matches!(b, 18 | 19)))
}

fn strip_html_tags(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(40 * 1024));
    let mut in_tag = false;
    let mut skip_script = false;
    let lower = raw.to_ascii_lowercase();
    let bytes = raw.as_bytes();
    let lbytes = lower.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if !in_tag && lbytes[i..].starts_with(b"<script") {
            skip_script = true;
        }
        if !in_tag && lbytes[i..].starts_with(b"<style") {
            skip_script = true;
        }
        if skip_script {
            if let Some(pos) = lbytes[i..].windows(9).position(|w| w == b"</script>") {
                i += pos + 9;
                skip_script = false;
                continue;
            }
            if let Some(pos) = lbytes[i..].windows(8).position(|w| w == b"</style>") {
                i += pos + 8;
                skip_script = false;
                continue;
            }
            break;
        }
        match bytes[i] {
            b'<' => in_tag = true,
            b'>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => {
                if let Some(ch) = raw[i..].chars().next() {
                    out.push(ch);
                    i += ch.len_utf8();
                    continue;
                }
            }
            _ => {}
        }
        i += 1;
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Hardened HTTPS-only, IPv4-pinned, no-redirect, bounded text fetch via system `curl`.
pub(super) fn hardened_https_fetch(input: &str) -> UtResult<String> {
    let trimmed = input.trim();
    if trimmed.len() > 2048
        || !trimmed.starts_with("https://")
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
        || trimmed.contains('@')
    {
        return Err(UtError::SecurityRefusal {
            code: "UNSAFE_URL".into(),
            message: "Use a public HTTPS URL without credentials or whitespace.".into(),
        });
    }
    let after_scheme = &trimmed["https://".len()..];
    let authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains(':') {
        return Err(UtError::SecurityRefusal {
            code: "UNSAFE_PORT".into(),
            message: "Custom HTTPS ports are refused.".into(),
        });
    }
    let host = normalized_host(trimmed).ok_or_else(|| UtError::SecurityRefusal {
        code: "UNSAFE_HOST".into(),
        message: "Target host is invalid or non-public.".into(),
    })?;
    let ip = (host.as_str(), 443)
        .to_socket_addrs()
        .map_err(|_| UtError::Worker("DNS resolution failed for lookup target.".into()))?
        .find_map(|addr| match addr {
            SocketAddr::V4(v4) if is_public_ipv4(*v4.ip()) => Some(*v4.ip()),
            _ => None,
        })
        .ok_or_else(|| UtError::SecurityRefusal {
            code: "NON_PUBLIC_IP".into(),
            message: format!("Host `{host}` did not resolve to a public IPv4 address."),
        })?;

    #[cfg(windows)]
    let curl = PathBuf::from(
        std::env::var_os("SystemRoot")
            .ok_or_else(|| UtError::Worker("SystemRoot not set.".into()))?,
    )
    .join("System32/curl.exe");
    #[cfg(not(windows))]
    let curl = PathBuf::from("/usr/bin/curl");

    let mut cmd = Command::new(curl);
    cmd.args([
        "--disable",
        "--proto",
        "=https",
        "--max-time",
        "12",
        "--connect-timeout",
        "5",
        "--max-filesize",
        "1048576",
        "--noproxy",
        "*",
        "--silent",
        "--fail",
        "--globoff",
        "--write-out",
        "\n%{http_code} %{content_type}",
        "--resolve",
        &format!("{host}:443:{ip}"),
        "--url",
        trimmed,
    ])
    .env_remove("SSLKEYLOGFILE")
    .stdin(std::process::Stdio::null())
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::null());

    let mut child = cmd
        .spawn()
        .map_err(|e| UtError::Worker(format!("Online helper failed to start: {e}")))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| UtError::Worker("Missing stdout from curl.".into()))?;
    let mut data = Vec::new();
    stdout.take(MAX_FETCH_BYTES + 512).read_to_end(&mut data)?;
    if data.len() as u64 >= MAX_FETCH_BYTES + 512 {
        let _ = child.kill();
        let _ = child.wait();
        return Err(UtError::SecurityRefusal {
            code: "RESPONSE_TOO_LARGE".into(),
            message: "Online lookup exceeded 1 MiB safety limit.".into(),
        });
    }
    let status = child.wait()?;
    if !status.success() {
        return Err(UtError::Worker(
            "Online lookup failed or exceeded 1 MiB.".into(),
        ));
    }
    let text = std::str::from_utf8(&data).map_err(|_| UtError::UnsupportedInput {
        code: "INVALID_UTF8".into(),
        message: "Remote response must be UTF-8 text or HTML.".into(),
    })?;
    let (body, meta) = text
        .rsplit_once('\n')
        .ok_or_else(|| UtError::Worker("Malformed lookup metadata.".into()))?;
    let mime = meta
        .strip_prefix("200 ")
        .ok_or_else(|| UtError::Worker("Lookup refused redirects or non-200 status.".into()))?
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let mut extracted = match mime.as_str() {
        "text/plain" => body.trim().to_string(),
        "text/html" => strip_html_tags(body),
        _ => {
            return Err(UtError::UnsupportedInput {
                code: "UNSUPPORTED_MIME".into(),
                message: "Only plain text or HTML pages are supported.".into(),
            });
        }
    };
    if extracted.is_empty() {
        return Err(UtError::Worker("Extracted page was empty.".into()));
    }
    const MAX_EXTRACTED_BYTES: usize = 16 * 1024;
    if extracted.len() > MAX_EXTRACTED_BYTES {
        let mut cut = MAX_EXTRACTED_BYTES;
        while cut > 0 && !extracted.is_char_boundary(cut) {
            cut -= 1;
        }
        extracted.truncate(cut);
        extracted.push_str(" [truncated]");
    }
    Ok(extracted)
}

pub(super) fn build_runtime(args: &[String]) -> UtResult<(HarnessRuntime, Option<PathBuf>)> {
    let ephemeral = has_flag(args, "--ephemeral");
    let project = flag_value(args, "--project").unwrap_or_else(|| "default".into());
    let from = flag_value(args, "--from").unwrap_or_else(|| "auto".into());
    let to = flag_value(args, "--to").unwrap_or_else(|| "de".into());
    let backend = flag_value(args, "--backend").unwrap_or_default();

    let store = if ephemeral {
        None
    } else {
        let db_path = flag_value(args, "--db")
            .map(PathBuf::from)
            .unwrap_or_else(default_db_path);
        Some(UtStore::open(&db_path)?)
    };

    let worker_exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("translator"));
    let mut rt = HarnessRuntime::new(project, from, to, backend, worker_exe, store)?;

    if ephemeral {
        rt.profile.privacy_mode = PrivacyMode::Ephemeral;
        rt.profile.online_tier = OnlineTier::Offline;
    }

    if let Some(online_raw) = flag_value(args, "--allow-online") {
        let tier = match online_raw.to_ascii_lowercase().as_str() {
            "offline" => OnlineTier::Offline,
            "ask" => OnlineTier::Ask,
            "allowlist" => OnlineTier::Allowlist,
            _ => {
                return Err(UtError::Usage(
                    "Use `--allow-online offline|ask|allowlist`.".into(),
                ));
            }
        };
        if ephemeral && tier != OnlineTier::Offline {
            return Err(UtError::SecurityRefusal {
                code: "EPHEMERAL_LOCKED_OFFLINE".into(),
                message: "Cannot enable online lookup with `--ephemeral`.".into(),
            });
        }
        rt.profile.online_tier = tier;
        rt.set_profile(rt.profile.clone())?;
    }

    if let Some(name) = flag_value(args, "--name") {
        rt.profile.display_name = name;
        rt.set_profile(rt.profile.clone())?;
    }

    if let Some(avatar) = flag_value(args, "--avatar") {
        rt.profile.avatar_style = AvatarStyle::from_name(&avatar).ok_or_else(|| {
            UtError::Usage("Use `--avatar ink|ocean|amber|jade|custom|off`.".into())
        })?;
        rt.set_profile(rt.profile.clone())?;
    }

    if let Some(packs_dir) = flag_value(args, "--packs") {
        rt.packs = load_ability_packs(Path::new(&packs_dir))?;
    }

    let session_path = if ephemeral {
        None
    } else {
        flag_value(args, "--session").map(PathBuf::from)
    };
    if let Some(path) = &session_path
        && path.exists()
    {
        rt.session_tree = SessionTree::load_jsonl(path)?;
    }

    if !ephemeral {
        rt = rt.with_online_fetcher(Box::new(hardened_https_fetch));
    }

    Ok((rt, session_path))
}

fn persist_session_if_configured(
    rt: &HarnessRuntime,
    session_path: Option<&PathBuf>,
) -> UtResult<()> {
    if rt.profile.privacy_mode != PrivacyMode::Ephemeral
        && let Some(path) = session_path
    {
        rt.session_tree.save_jsonl(path, rt.profile.privacy_mode)?;
    }
    Ok(())
}

fn print_reply(reply: &HarnessReply, json_mode: bool) -> UtResult<()> {
    if json_mode {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "schema_version": ut_core::SCHEMA_VERSION,
                "reply": reply.reply,
                "visual_state": reply.visual_state,
                "active_node_id": reply.active_node_id,
                "pending_approval": reply.pending_approval,
                "suggested_tab": reply.suggested_tab,
                "receipts": reply.receipts,
            }))?
        );
    } else {
        println!("{}", sanitize_terminal_text(&reply.reply));
        if let Some(p) = &reply.pending_approval {
            println!(
                "[Approval required: {}] {} ({})",
                sanitize_terminal_text(&p.approval_id),
                sanitize_terminal_text(&p.summary),
                sanitize_terminal_text(&p.reason)
            );
        }
    }
    Ok(())
}

fn run_rpc(rt: &mut HarnessRuntime, session_path: Option<&PathBuf>) -> UtResult<()> {
    let stdin = io::stdin();
    let mut reader = io::BufReader::new(stdin.lock());
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());

    for _ in 0..MAX_RPC_REQUESTS {
        let mut buf = String::new();
        let read = reader.read_line(&mut buf)?;
        if read == 0 {
            break;
        }
        if buf.len() > MAX_RPC_LINE_BYTES {
            let err = json!({"ok": false, "error": "RPC line exceeded 64 KiB."});
            writeln!(out, "{err}")?;
            out.flush()?;
            continue;
        }
        let trimmed = buf.trim();
        if trimmed.is_empty() {
            continue;
        }
        let parsed: Result<Value, _> = serde_json::from_str(trimmed);
        let req = match parsed {
            Ok(v) => v,
            Err(e) => {
                writeln!(out, "{}", json!({"ok": false, "error": e.to_string()}))?;
                out.flush()?;
                continue;
            }
        };
        let method = req.get("method").and_then(Value::as_str).unwrap_or("");
        match method {
            "submit" => {
                let text = req.get("text").and_then(Value::as_str).unwrap_or("");
                match rt.submit_user_input(text) {
                    Ok(reply) => {
                        let _ = persist_session_if_configured(rt, session_path);
                        writeln!(out, "{}", json!({"ok": true, "result": reply}))?;
                    }
                    Err(e) => {
                        writeln!(out, "{}", json!({"ok": false, "error": e.to_string()}))?;
                    }
                }
            }
            "approve" => {
                let id = req.get("id").and_then(Value::as_str).unwrap_or("");
                let allow = req.get("allow").and_then(Value::as_bool).unwrap_or(false);
                match rt.resolve_approval(id, allow) {
                    Ok(reply) => {
                        let _ = persist_session_if_configured(rt, session_path);
                        writeln!(out, "{}", json!({"ok": true, "result": reply}))?;
                    }
                    Err(e) => {
                        writeln!(out, "{}", json!({"ok": false, "error": e.to_string()}))?;
                    }
                }
            }
            "state" => {
                writeln!(
                    out,
                    "{}",
                    json!({
                        "ok": true,
                        "visual_state": rt.visual_state,
                        "profile": rt.profile,
                        "active_node_id": rt.session_tree.active_tip,
                        "pending_approval": rt.pending_approval,
                    })
                )?;
            }
            "tree" => {
                writeln!(
                    out,
                    "{}",
                    json!({
                        "ok": true,
                        "tree": rt.session_tree.tree_outline(),
                        "active_tip": rt.session_tree.active_tip,
                    })
                )?;
            }
            "quit" => {
                let _ = persist_session_if_configured(rt, session_path);
                writeln!(out, "{}", json!({"ok": true, "quit": true}))?;
                out.flush()?;
                break;
            }
            other => {
                writeln!(
                    out,
                    "{}",
                    json!({"ok": false, "error": format!("Unknown RPC method `{other}`.")})
                )?;
            }
        }
        out.flush()?;
    }
    Ok(())
}

pub(super) fn run(args: &[String], json_mode: bool) -> UtResult<()> {
    let (mut rt, session_path) = build_runtime(args)?;
    if has_flag(args, "--rpc") {
        return run_rpc(&mut rt, session_path.as_ref());
    }
    if let Some(prompt) = flag_value(args, "-p") {
        let reply = rt.submit_user_input(&prompt)?;
        persist_session_if_configured(&rt, session_path.as_ref())?;
        return print_reply(&reply, json_mode);
    }

    // Interactive synchronous REPL
    let stdin = io::stdin();
    let mut reader = io::BufReader::new(stdin.lock());
    loop {
        let prompt_prefix = if rt.pending_approval.is_some() {
            format!(
                "[{} | approve y/N] > ",
                sanitize_terminal_text(rt.profile.effective_name())
            )
        } else {
            format!(
                "[{} | {:?}/{:?}] > ",
                sanitize_terminal_text(rt.profile.effective_name()),
                rt.profile.privacy_mode,
                rt.profile.online_tier
            )
        };
        print!("{prompt_prefix}");
        let _ = io::stdout().flush();

        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        let trimmed = line.trim();
        if matches!(trimmed, "/quit" | "/exit" | "quit" | "exit") {
            break;
        }
        if trimmed.is_empty() {
            continue;
        }
        let res = if let Some(pending) = rt.pending_approval.clone() {
            let allow = matches!(trimmed.to_ascii_lowercase().as_str(), "y" | "yes" | "allow");
            rt.resolve_approval(&pending.approval_id, allow)
        } else {
            rt.submit_user_input(trimmed)
        };
        match res {
            Ok(reply) => {
                persist_session_if_configured(&rt, session_path.as_ref())?;
                print_reply(&reply, json_mode)?;
            }
            Err(err) => {
                eprintln!("error: {}", sanitize_terminal_text(&err.to_string()));
            }
        }
    }
    Ok(())
}
