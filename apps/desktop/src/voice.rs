//! Voice is explicit, short-lived and optional. No discovery of executables from PATH.
use super::*;
use std::{
    io::{Read, Write},
    process::Stdio,
    time::{Duration, Instant},
};

fn runtime() -> Option<(PathBuf, PathBuf, PathBuf)> {
    let py = PathBuf::from(std::env::var_os("UT_VOICE_PYTHON")?);
    let dir = PathBuf::from(std::env::var_os("UT_VOICE_MODELS")?);
    let script = std::env::var_os("UT_VOICE_SCRIPT")
        .map(PathBuf::from)
        .or_else(|| {
            Some(
                std::env::current_exe()
                    .ok()?
                    .parent()?
                    .parent()?
                    .join("scripts/local_voice.py"),
            )
        })?;
    (py.is_absolute()
        && py.is_file()
        && dir.is_absolute()
        && dir.is_dir()
        && script.is_absolute()
        && script.is_file())
    .then_some((py, dir, script))
}

pub fn available() -> bool {
    runtime().is_some()
}

fn invoke(
    action: &str,
    lang: &str,
    value: &str,
    cancel: &CancelToken,
) -> Result<String, &'static str> {
    let (exe, dir, script) = runtime().ok_or("Set up the voice helper first.")?;
    let mut cmd = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.args(["-I", "-B"]).arg(script).arg("--models").arg(dir);
    let playing = action == "play";
    let error = match action {
        "record" => {
            cmd.arg("--record");
            "Check microphone access and the speech model."
        }
        "hear" => {
            cmd.arg("--hear").arg(value);
            "Choose mono PCM16 WAV at 16 kHz, up to 30 seconds."
        }
        "play" => {
            let code = lang.split(['-', '_']).next().unwrap_or_default();
            if !matches!(code, "en" | "de" | "fr") {
                return Err("Choose English, German or French for this voice pack.");
            }
            if value.trim().is_empty() || value.len() > 32000 {
                return Err("Choose a passage up to 32,000 UTF-8 bytes.");
            }
            cmd.args(["--play", "--lang", code]);
            "Check the selected voice and audio output."
        }
        _ => return Err("Unknown voice action."),
    };
    if cancel.is_cancelled() {
        return Err("Stopped.");
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| error)?;
    let limit = if playing { 1800 } else { 90 };
    let start = Instant::now();
    let mut stdin = child.stdin.take().ok_or(error)?;
    if playing {
        let text = value.to_owned();
        thread::spawn(move || {
            let _ = stdin.write_all(text.as_bytes());
        });
    } else {
        drop(stdin);
    }
    let reader = child.stdout.take().ok_or(error)?;
    let output = thread::spawn(move || {
        let mut out = String::new();
        reader.take(65537).read_to_string(&mut out).map(|_| out)
    });
    loop {
        if start.elapsed() > Duration::from_secs(limit) || cancel.is_cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Stopped.");
        }
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(None) => thread::sleep(Duration::from_millis(40)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
        }
    }
    if playing {
        return Ok(String::new());
    }
    let out = output.join().map_err(|_| error)?.map_err(|_| error)?;
    let reply: serde_json::Value = serde_json::from_str(&out).map_err(|_| error)?;
    let text = reply["transcript"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or("No speech recognized.")?;
    Ok(text.to_string())
}

pub fn start(ui: &MainWindow, op: &str, slot: Arc<Mutex<Option<CancelToken>>>) {
    let follow =
        op == "record" && !ui.get_quick_target().is_empty() && ui.get_task_mode() != "Translate";
    let action = if op == "listen" || op == "original" {
        "play"
    } else {
        op
    }
    .to_string();
    let (lang, input) = match op {
        "original" => (ui.get_source_lang(), ui.get_quick_source()),
        "hear" => (ui.get_source_lang(), ui.get_attached_path()),
        "listen" => (ui.get_target_lang(), ui.get_quick_target()),
        _ => (SharedString::default(), SharedString::default()),
    };
    if action != "play" && !follow && !ui.get_quick_source().is_empty() {
        ui.set_quick_status("Start a new draft before transcribing over existing text.".into());
        return;
    }
    let lang = if lang == "auto" {
        ut_core::identify_text(input.as_str()).detection.lang
    } else {
        lang.to_string()
    };
    let value = input.to_string();
    let token = register_cancel_token(&slot);
    ui.set_is_busy(true);
    ui.set_quick_status(
        match action.as_str() {
            "play" => "Reading aloud…",
            "record" => "Listening for five seconds, then transcribing…",
            _ => "Transcribing…",
        }
        .into(),
    );
    let weak = ui.as_weak();
    thread::spawn(move || {
        let result = invoke(&action, &lang, &value, &token);
        clear_cancel_token(&slot);
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            ui.set_is_busy(false);
            if token.is_cancelled() {
                ui.set_quick_status("Stopped.".into());
                return;
            }
            match result {
                Ok(text) if action != "play" => {
                    if follow {
                        ui.set_feedback(text.into());
                    } else {
                        ui.invoke_compose_action("detach".into());
                        ui.set_quick_source(text.into());
                    }
                    ui.set_quick_status("Check the transcript before sending.".into());
                }
                Ok(_) => ui.set_quick_status("".into()),
                Err(msg) => ui.set_quick_status(msg.into()),
            }
        });
    });
}
