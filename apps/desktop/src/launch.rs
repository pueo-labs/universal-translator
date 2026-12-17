//! Only the explicit startup prefix written by the optional installer is
//! interpreted here. Never read a profile from a document or working directory.
use std::path::Path;

fn setting(field: &str) -> Option<(&'static str, &str)> {
    let (name, value) = field.split_once('=')?;
    let key = match name {
        "chat" if value.starts_with("ollama:") => return Some(("UT_CHAT_BACKEND", value)),
        "index" => "UT_INDEX_DIR",
        "hy" => "UT_HY_DIR",
        "server" => "UT_LLAMA_SERVER",
        "speech" => "UT_VOICE_MODELS",
        "python" => "UT_VOICE_PYTHON",
        _ => return None,
    };
    Path::new(value).is_absolute().then_some((key, value))
}

pub fn configure(args: &[String]) {
    if args.first().is_none_or(|a| a != "--installed") {
        return;
    }
    for (key, value) in args.iter().skip(1).map_while(|a| setting(a)) {
        // SAFETY: This module is Windows-only. Rust guarantees set_var is
        // safe on Windows. Run before Slint or any worker is started.
        unsafe { std::env::set_var(key, value) };
    }
}

#[cfg(test)]
mod tests {
    use super::setting;

    #[test]
    fn launch_settings_are_explicit_and_local_to_the_app() {
        assert_eq!(
            setting(r"server=C:\My Models\llama-server.exe"),
            Some(("UT_LLAMA_SERVER", r"C:\My Models\llama-server.exe"))
        );
        assert_eq!(
            setting("chat=ollama:local"),
            Some(("UT_CHAT_BACKEND", "ollama:local"))
        );
        for value in [
            "server=app.exe",
            "PATH=foo",
            "--text",
            "chat=https://example.org",
            "--backend",
            "python=..\\app",
        ] {
            assert!(setting(value).is_none());
        }
    }
}
