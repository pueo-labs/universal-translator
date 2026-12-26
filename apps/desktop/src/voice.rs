//! Voice is explicit, short-lived and optional. No discovery of executables from PATH.
use super::*;
use std::{
    cell::RefCell,
    io::{Read, Write},
    process::{Child, Stdio},
    time::{Duration, Instant},
};

use ut_engine::speech::runtime;

pub fn available() -> bool {
    runtime().is_some()
}

/// The event loop owns this session. A detached thread could leave a microphone
/// or playback helper running when the last window closes.
#[derive(Default)]
pub struct Session {
    task: RefCell<Option<(CancelToken, thread::JoinHandle<()>)>>,
}

impl Session {
    pub fn launch(&self, token: CancelToken, work: impl FnOnce() + Send + 'static) {
        self.stop();
        self.task.replace(Some((token, thread::spawn(work))));
    }

    pub fn stop(&self) {
        if let Some((token, handle)) = self.task.take() {
            token.cancel();
            let _ = handle.join();
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
    }
}

fn wait_for_helper(
    child: &mut Child,
    cancel: &CancelToken,
    limit: Duration,
    error: &'static str,
) -> Result<(), &'static str> {
    let start = Instant::now();
    loop {
        if start.elapsed() > limit || cancel.is_cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Stopped.");
        }
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(None) => thread::sleep(Duration::from_millis(40)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
        }
    }
}

pub(crate) fn invoke(
    action: &str,
    lang: &str,
    value: &str,
    cancel: &CancelToken,
) -> Result<String, &'static str> {
    invoke_with_export(action, lang, value, cancel, None, None)
}

fn invoke_with_export(
    action: &str,
    lang: &str,
    value: &str,
    cancel: &CancelToken,
    export: Option<&Path>,
    practice: Option<&str>,
) -> Result<String, &'static str> {
    let (exe, dir, script) = runtime().ok_or("Set up the voice helper first.")?;
    let mut cmd = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.args(["-I", "-B"]).arg(script).arg("--models").arg(dir);
    let playing = matches!(action, "play" | "rehearse");
    let error = match action {
        "record" => {
            cmd.arg("--record");
            "Check microphone access and the speech model."
        }
        "hear" => {
            cmd.arg("--hear").arg(value);
            "Choose mono PCM16 WAV at 16 kHz, up to 30 seconds."
        }
        "play" | "rehearse" => {
            if action == "rehearse" {
                cmd.arg("--rehearse");
                if let Some(part) = practice {
                    cmd.args(["--practice", part]);
                }
            }
            let code = lang.split(['-', '_']).next().unwrap_or_default();
            if !matches!(code, "en" | "de" | "fr" | "ja") {
                return Err("Choose English, German, French or Japanese for this voice pack.");
            }
            if value.trim().is_empty() || value.len() > 32000 {
                return Err("Choose a passage up to 32,000 UTF-8 bytes.");
            }
            if let Some(folder) = export {
                cmd.arg("--bundle").arg(folder);
            } else {
                cmd.arg("--play");
            }
            cmd.args(["--lang", code]);
            if code == "ja" {
                "Check pyopenjtalk-plus and the audio output in the configured voice environment."
            } else {
                "Check the selected voice and audio output."
            }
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
    let mut stdin = child.stdin.take().ok_or(error)?;
    let writer = if playing {
        let text = value.to_owned();
        Some(thread::spawn(move || {
            let _ = stdin.write_all(text.as_bytes());
        }))
    } else {
        drop(stdin);
        None
    };
    let reader = child.stdout.take().ok_or(error)?;
    let output = thread::spawn(move || {
        let mut out = String::new();
        reader.take(65537).read_to_string(&mut out).map(|_| out)
    });
    let wait_res = wait_for_helper(&mut child, cancel, Duration::from_secs(limit), error);
    if let Some(w) = writer {
        let _ = w.join();
    }
    wait_res?;
    let out = output.join().map_err(|_| error)?.map_err(|_| error)?;
    if playing && export.is_none() {
        return Ok(if action == "rehearse" {
            "Rehearsal finished.".to_string()
        } else {
            "Finished reading aloud.".to_string()
        });
    }
    let reply: serde_json::Value = serde_json::from_str(&out).map_err(|_| error)?;
    if export.is_some() {
        let seconds = reply["seconds"].as_f64().ok_or(error)?;
        return Ok(format!(
            "Saved script, captions, cues and {seconds:.2} s of audio."
        ));
    }
    let text = reply["transcript"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or("No speech recognized.")?;
    Ok(text.to_string())
}

pub fn start(ui: &MainWindow, op: &str, slot: Arc<Mutex<Option<CancelToken>>>, session: &Session) {
    start_with_availability(ui, op, slot, session, runtime().is_some());
}

pub(crate) fn start_with_availability(
    ui: &MainWindow,
    op: &str,
    slot: Arc<Mutex<Option<CancelToken>>>,
    session: &Session,
    voice_available: bool,
) {
    if !voice_available {
        if op == "reference" {
            ui.set_cue_error("Set up the voice helper first.".into());
        } else {
            ui.set_quick_status("Set up the voice helper first.".into());
        }
        return;
    }
    let export = if op == "bundle" {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Choose a new rehearsal folder name")
            .set_file_name("rehearsal")
            .save_file()
        else {
            return;
        };
        if path.exists() {
            ui.set_quick_status("Choose a new folder name.".into());
            return;
        }
        Some(path)
    } else {
        None
    };
    let follow =
        op == "record" && !ui.get_quick_target().is_empty() && ui.get_task_mode() != "Translate";
    let reference = op == "reference";
    let action = if matches!(op, "listen" | "bundle") && ui.get_task_mode() == "Comedy" {
        "rehearse"
    } else if matches!(op, "listen" | "original" | "reference") {
        "play"
    } else {
        op
    }
    .to_string();
    let (lang, input) = match op {
        "original" => (ui.get_source_lang(), ui.get_quick_source()),
        "hear" => (ui.get_source_lang(), ui.get_attached_path()),
        "reference" => {
            let Some(row) = ui.get_caption_rows().row_data(ui.get_cue_index() as usize) else {
                return;
            };
            (ui.get_target_lang(), row.target)
        }
        "listen" | "bundle" => (ui.get_target_lang(), ui.get_quick_target()),
        _ => (SharedString::default(), SharedString::default()),
    };
    if !matches!(action.as_str(), "play" | "rehearse")
        && !follow
        && !ui.get_quick_source().is_empty()
    {
        ui.set_quick_status("Start a new draft before transcribing over existing text.".into());
        return;
    }
    let lang = if lang == "auto" {
        ut_core::identify_text(input.as_str()).detection.lang
    } else {
        lang.to_string()
    };
    let practice = if action == "rehearse" && export.is_none() && ui.get_comedy_format() == 2 {
        match ui.get_rehearsal_part() {
            1 => Some("A"),
            2 => Some("B"),
            _ => None,
        }
    } else {
        None
    };
    let value = input.to_string();
    let token = register_cancel_token(&slot);
    ui.set_is_busy(true);
    if reference {
        ui.set_cue_error("".into());
    } else {
        ui.set_quick_status(
            match action.as_str() {
                "play" => "Reading aloud…",
                "rehearse" => "Preparing rehearsal…",
                "record" => "Listening for five seconds, then transcribing…",
                _ => "Transcribing…",
            }
            .into(),
        );
    }
    let weak = ui.as_weak();
    session.launch(token.clone(), move || {
        let result =
            invoke_with_export(&action, &lang, &value, &token, export.as_deref(), practice);
        clear_cancel_token(&slot);
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            ui.set_is_busy(false);
            if reference {
                if let Err(e) = result {
                    ui.set_cue_error(e.into());
                }
                return;
            }
            if token.is_cancelled() {
                ui.set_quick_status("Stopped.".into());
                return;
            }
            match result {
                Ok(text) if !matches!(action.as_str(), "play" | "rehearse") => {
                    if follow {
                        ui.set_feedback(text.into());
                    } else {
                        ui.invoke_compose_action("detach".into());
                        ui.set_quick_source(text.into());
                    }
                    ui.set_quick_status("Check the transcript before sending.".into());
                }
                Ok(status) => ui.set_quick_status(status.into()),
                Err(msg) => ui.set_quick_status(msg.into()),
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mock_recorder() {
        if std::env::var_os("UT_TEST_RECORDING_CHILD").is_some() {
            thread::sleep(Duration::from_secs(10));
        }
    }

    #[test]
    fn closing_session_reaps_active_helper_without_audio_access() {
        let session = Session::default();
        let token = CancelToken::new();
        let (tx, rx) = mpsc::channel();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "voice::tests::mock_recorder"])
            .env("UT_TEST_RECORDING_CHILD", "1")
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        assert!(child.try_wait().unwrap().is_none());
        session.launch(token.clone(), move || {
            let result = wait_for_helper(&mut child, &token, Duration::from_secs(20), "failed");
            tx.send((result, child.try_wait().unwrap())).unwrap();
        });
        drop(session);
        let (result, status) = rx.try_recv().unwrap();
        assert_eq!(result, Err("Stopped."));
        assert!(!status.unwrap().success());
    }

    #[test]
    fn missing_voice_rehearsal_returns_setup_error_without_spawning() {
        if runtime().is_none() {
            let cancel = CancelToken::new();
            let err = invoke_with_export(
                "rehearse",
                "ja",
                "A: {10分|じゅっぷん}ごとに手を振る。\n[600] B: スイッチ買えよ。",
                &cancel,
                None,
                None,
            )
            .expect_err("missing voice helper must fail cleanly");
            assert_eq!(err, "Set up the voice helper first.");
        }
    }
}
