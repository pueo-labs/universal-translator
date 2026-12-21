//! One explicit HTTPS request. Link previews, redirects and subresources stay off.
use super::*;
use html5gum::{Token, Tokenizer};
use std::io::Read;
use std::net::{Ipv4Addr, SocketAddr, ToSocketAddrs};
use url::Url;

const BAD_LINK: &str = "Use a public HTTPS link without a login or custom port.";
const FAILED: &str = "Could not load this page. Paste its text instead.";
const LIMIT: usize = 1024 * 1024;

fn parse(input: &str) -> Result<Url, &'static str> {
    let raw = input.trim();
    if raw.len() > 4096
        || !raw.starts_with("https://")
        || raw.contains(['\\', '\r', '\n', '\t', ' '])
    {
        return Err(BAD_LINK);
    }
    let mut url = Url::parse(raw).map_err(|_| BAD_LINK)?;
    let domain = url.domain().ok_or(BAD_LINK)?;
    if url.scheme() != "https"
        || url.port().is_some()
        || url.password().is_some()
        || !url.username().is_empty()
        || !domain.contains('.')
        || domain.ends_with(".local")
        || domain.ends_with(".localhost")
        || domain.split('.').any(|s| {
            s.is_empty()
                || s.len() > 63
                || s.starts_with('-')
                || s.ends_with('-')
                || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return Err(BAD_LINK);
    }
    url.set_fragment(None);
    Ok(url)
}

pub fn shortcut(path: &Path) -> Result<String, &'static str> {
    let mut body = String::new();
    File::open(path)
        .and_then(|f| f.take(8193).read_to_string(&mut body))
        .map_err(|_| BAD_LINK)?;
    if body.len() > 8192 {
        return Err(BAD_LINK);
    }
    let mut lines = body.trim_start_matches('\u{feff}').lines();
    if lines.next() != Some("[InternetShortcut]") {
        return Err(BAD_LINK);
    }
    let target = lines
        .take_while(|l| !l.starts_with('['))
        .find_map(|l| l.strip_prefix("URL="))
        .ok_or(BAD_LINK)?;
    Ok(parse(target)?.to_string())
}

fn public(addr: Ipv4Addr) -> bool {
    let [a, b, c, _] = addr.octets();
    !(addr.is_private()
        || addr.is_loopback()
        || addr.is_link_local()
        || addr.is_documentation()
        || a == 0
        || a >= 224
        || (a == 100 && (64..=127).contains(&b))
        || (a == 192 && (b == 0 && c == 0 || b == 88 && c == 99))
        || (a == 198 && matches!(b, 18 | 19)))
}

fn extract(html: &str) -> String {
    let mut result = String::new();
    let mut skip = None;
    for token in Tokenizer::new(html).flatten() {
        match token {
            Token::EndTag(t) if Some(&t.name) == skip.as_ref() => skip = None,
            _ if skip.is_some() => (),
            Token::StartTag(t) => match t.name.as_ref() {
                b"script" | b"style" | b"head" | b"template" | b"noscript" | b"svg" => {
                    skip = Some(t.name)
                }
                b"li" | b"br" | b"div" | b"p" | b"h1" | b"h2" | b"h3" | b"tr" => result.push('\n'),
                _ => (),
            },
            Token::EndTag(t)
                if matches!(
                    t.name.as_ref(),
                    b"li" | b"p" | b"h1" | b"h2" | b"h3" | b"div" | b"tr"
                ) =>
            {
                result.push('\n')
            }
            Token::String(t) => result.push_str(&String::from_utf8_lossy(&t.value)),
            _ => (),
        }
    }
    result
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn decode(data: &[u8]) -> Result<String, &'static str> {
    let response = std::str::from_utf8(data).map_err(|_| "Choose a UTF-8 page.")?;
    let (body, meta) = response.rsplit_once('\n').ok_or(FAILED)?;
    let mime = meta
        .strip_prefix("200 ")
        .ok_or("Use the final page address. Redirects are disabled.")?
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let text = match mime.as_str() {
        "text/plain" => body.trim().to_owned(),
        "text/html" => extract(body),
        _ => return Err("Only text or HTML pages are supported."),
    };
    if body.len() > LIMIT || text.len() > 40 * 1024 {
        return Err("Page too large. Paste a shorter passage.");
    }
    if text.is_empty() || text.contains('\0') {
        return Err(FAILED);
    }
    Ok(text)
}

fn fetch(input: &str, cancel: &CancelToken) -> Result<String, &'static str> {
    let url = parse(input)?;
    let host = url.domain().ok_or(BAD_LINK)?;
    let ip = (host, 443)
        .to_socket_addrs()
        .map_err(|_| FAILED)?
        .find_map(|a| match a {
            SocketAddr::V4(v) if public(*v.ip()) => Some(*v.ip()),
            _ => None,
        })
        .ok_or(BAD_LINK)?;
    if cancel.is_cancelled() {
        return Err("Stopped.");
    }
    #[cfg(windows)]
    let curl =
        PathBuf::from(std::env::var_os("SystemRoot").ok_or(FAILED)?).join("System32/curl.exe");
    #[cfg(not(windows))]
    let curl = "/usr/bin/curl";
    let mut cmd = Command::new(curl);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd
        .args([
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
            url.as_str(),
        ])
        .env_remove("SSLKEYLOGFILE")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .map_err(|_| FAILED)?;
    let stdout = child.stdout.take().ok_or(FAILED)?;
    let reader = thread::spawn(move || -> std::io::Result<Vec<u8>> {
        let mut data = vec![];
        stdout.take((LIMIT + 512) as u64).read_to_end(&mut data)?;
        Ok(data)
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    let status = loop {
        if cancel.is_cancelled() || std::time::Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            let _ = reader.join();
            return Err(if cancel.is_cancelled() {
                "Stopped."
            } else {
                FAILED
            });
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => thread::sleep(std::time::Duration::from_millis(25)),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return Err(FAILED);
            }
        }
    };
    let data = reader.join().map_err(|_| FAILED)?.map_err(|_| FAILED)?;
    if !status.success() || data.len() >= LIMIT + 512 {
        return Err(FAILED);
    }
    decode(&data)
}

pub fn fetch_public_https(input: &str, cancel: &CancelToken) -> ut_core::UtResult<String> {
    fetch(input, cancel).map_err(|msg| ut_core::UtError::Worker(msg.into()))
}

pub fn load(ui: &MainWindow, slot: Arc<Mutex<Option<CancelToken>>>) {
    let input = ui.get_quick_source().to_string();
    let token = register_cancel_token(&slot);
    ui.set_is_busy(true);
    ui.set_quick_status("Loading page…".into());
    let weak = ui.as_weak();
    thread::spawn(move || {
        let res = fetch(&input, &token);
        clear_cancel_token(&slot);
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            ui.set_is_busy(false);
            if token.is_cancelled() || ui.get_quick_source().as_str() != input {
                ui.set_quick_status("Stopped.".into());
                return;
            }
            match res {
                Ok(text) => {
                    ui.set_quick_source(text.into());
                    ui.set_quick_target("".into());
                    ui.set_quick_warnings_summary("".into());
                    ui.set_quick_details("".into());
                    ui.set_quick_status("Check the page text before translating.".into());
                }
                Err(msg) => ui.set_quick_status(msg.into()),
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restricted_requests() {
        for raw in [
            "file:///tmp/x",
            "https://user@example.com/",
            "https://127.0.0.1",
            "https://[::1]",
            "https://127.1",
            "http://example.org",
            "https://example.org:9091",
            "https://x.local",
            "https://example.org\n--config",
            "https://evil,site.org",
        ] {
            assert!(parse(raw).is_err(), "{raw}");
        }
        for ip in [
            "100.64.0.1",
            "127.1.2.3",
            "172.18.0.5",
            "169.254.169.254",
            "198.18.1.4",
            "192.168.0.1",
            "240.0.0.5",
            "224.0.0.1",
            "0.0.0.0",
        ] {
            assert!(!public(ip.parse().unwrap()));
        }
        assert!(public(Ipv4Addr::new(93, 184, 216, 34)));
        assert_eq!(
            parse("https://example.org/story#part").unwrap().as_str(),
            "https://example.org/story"
        );
    }
    #[test]
    fn page_is_inert_and_bounded() {
        assert_eq!(decode(b"<head><title>Skip</title></head><p>A &amp; <b>B</b>.</p><script>test()</script><p>Two</p>\n200 text/html; charset=utf-8").unwrap(),"A & B.\nTwo");
        assert_eq!(
            decode(b"<p>Hi</p>\n200 TEXT/HTML; charset=UTF-8").unwrap(),
            "Hi"
        );
        assert_eq!(decode(b"Hello\n200 Text/Plain").unwrap(), "Hello");
        assert!(decode(b"image\n200 image/jpeg").is_err());
        assert!(decode(b"redirect\n301 text/html").is_err());
        assert!(decode(format!("{}\n200 text/plain", "a".repeat(41000)).as_bytes()).is_err());
    }
    #[test]
    #[ignore = "explicit online smoke test"]
    fn load_example() {
        assert!(
            fetch("https://example.org/", &CancelToken::new())
                .unwrap()
                .contains("documentation examples")
        );
    }
}
