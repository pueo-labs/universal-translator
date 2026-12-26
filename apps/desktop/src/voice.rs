//! Voice is explicit, short-lived and optional. No discovery of executables from PATH.
use super::*;
use std::{
    cell::RefCell,
    io::{Read, Write},
    process::{Child, Stdio},
    time::{Duration, Instant},
};

use ut_engine::live_captions::{
    AsrDecision, EchoSuppressionConfig, SpeechSessionGuard, Spoken, SpokenKind, TtsPlaybackWindow,
};
use ut_engine::speech::runtime;

pub fn available() -> bool {
    runtime().is_some()
}

/// The event loop owns this session. A detached thread could leave a microphone
/// or playback helper running when the last window closes.
pub struct Session {
    task: RefCell<Option<(CancelToken, thread::JoinHandle<()>)>>,
    guard: RefCell<Arc<Mutex<SpeechSessionGuard>>>,
    origin: Instant,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            task: RefCell::new(None),
            guard: RefCell::new(Arc::new(Mutex::new(SpeechSessionGuard::new(
                EchoSuppressionConfig::default(),
            )))),
            origin: Instant::now(),
        }
    }
}

impl Session {
    pub(crate) fn elapsed_ms(&self) -> u64 {
        self.origin.elapsed().as_millis() as u64
    }

    #[cfg(test)]
    pub(crate) fn current_guard(&self) -> Arc<Mutex<SpeechSessionGuard>> {
        Arc::clone(&self.guard.borrow())
    }

    /// Snapshot prior playback windows (for echo suppression across consecutive turns),
    /// stop any active helper cleanly, and install a fresh session guard for a new turn.
    pub(crate) fn launch_guarded(
        &self,
        token: CancelToken,
        work: impl FnOnce(Arc<Mutex<SpeechSessionGuard>>, u64) + Send + 'static,
    ) {
        self.stop();
        let now_ms = self.elapsed_ms();
        let prior_windows: Vec<TtsPlaybackWindow> = self
            .guard
            .borrow()
            .lock()
            .ok()
            .map(|g| {
                let tail = g.config().tail_margin_ms;
                g.playback_windows()
                    .iter()
                    .filter(|w| w.end_ms.saturating_add(tail) >= now_ms)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let mut next_guard = SpeechSessionGuard::new(EchoSuppressionConfig::default());
        for w in prior_windows {
            let _ = next_guard.record_playback_window(
                w.cue_id,
                w.revision,
                w.start_ms,
                w.end_ms,
                &w.normalized_text,
            );
        }
        let guard_arc = Arc::new(Mutex::new(next_guard));
        self.guard.replace(Arc::clone(&guard_arc));
        let handle = thread::spawn(move || work(guard_arc, now_ms));
        self.task.replace(Some((token, handle)));
    }

    pub fn launch(&self, token: CancelToken, work: impl FnOnce() + Send + 'static) {
        self.launch_guarded(token, move |_, _| work());
    }

    pub fn stop(&self) {
        if let Ok(mut guard) = self.guard.borrow().lock() {
            guard.stop_on_close();
        }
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

pub(crate) fn invoke_guarded(
    action: &str,
    lang: &str,
    value: &str,
    cancel: &CancelToken,
    guard: &Mutex<SpeechSessionGuard>,
    start_ms: u64,
) -> Result<String, &'static str> {
    invoke_with_export_guarded(
        action,
        lang,
        value,
        cancel,
        None,
        None,
        Some(guard),
        start_ms,
    )
}

fn invoke_with_export(
    action: &str,
    lang: &str,
    value: &str,
    cancel: &CancelToken,
    export: Option<&Path>,
    practice: Option<&str>,
) -> Result<String, &'static str> {
    invoke_with_export_guarded(action, lang, value, cancel, export, practice, None, 0)
}

#[allow(clippy::too_many_arguments)]
fn invoke_with_export_guarded(
    action: &str,
    lang: &str,
    value: &str,
    cancel: &CancelToken,
    export: Option<&Path>,
    practice: Option<&str>,
    guard: Option<&Mutex<SpeechSessionGuard>>,
    start_ms: u64,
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
        if let Some(g) = guard
            && let Ok(mut g) = g.lock()
        {
            g.sync_cancel_token(cancel);
        }
        return Err("Stopped.");
    }
    let est_ms = (value.chars().count() as u64)
        .saturating_mul(75)
        .clamp(800, 120_000);
    if playing
        && export.is_none()
        && let Some(g) = guard
        && let Ok(mut g) = g.lock()
    {
        if g.sync_cancel_token(cancel) || g.is_stopped() {
            return Err("Stopped.");
        }
        let spoken = Spoken {
            kind: SpokenKind::Cue,
            cue_id: format!("voice-{start_ms}"),
            revision: 1,
            text: value.to_owned(),
        };
        if !g.begin_tts_playback(spoken, start_ms, start_ms.saturating_add(est_ms)) {
            return Err("Stopped.");
        }
    }
    let call_started = Instant::now();
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| {
            if let Some(g) = guard
                && let Ok(mut g) = g.lock()
            {
                g.stop_on_device_loss();
            }
            error
        })?;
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
    if let Err(wait_err) = wait_res {
        if let Some(g) = guard
            && let Ok(mut g) = g.lock()
        {
            if cancel.is_cancelled() {
                g.sync_cancel_token(cancel);
            } else {
                g.stop_on_device_loss();
            }
        }
        return Err(wait_err);
    }
    let end_ms = start_ms.saturating_add((call_started.elapsed().as_millis() as u64).max(1));
    let out = output.join().map_err(|_| error)?.map_err(|_| error)?;
    if playing && export.is_none() {
        if let Some(g) = guard
            && let Ok(mut g) = g.lock()
        {
            if g.is_stopped() {
                return Err("Stopped.");
            }
            let _ = g.finish_active_playback(end_ms.max(start_ms.saturating_add(est_ms)));
            let _ = g.record_playback_window(
                format!("voice-actual-{start_ms}"),
                1,
                start_ms,
                end_ms,
                value,
            );
        }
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
    if action == "record"
        && let Some(g) = guard
        && let Ok(mut g) = g.lock()
    {
        match g.handle_asr_pass(start_ms, end_ms, text) {
            AsrDecision::IgnoredStopped => return Err("Stopped."),
            AsrDecision::SuppressedEcho => {
                return Err("Ignored speaker echo. Try listening again.");
            }
            AsrDecision::BargeInInterruptedPlayback | AsrDecision::Accepted => {}
        }
    }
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

    #[test]
    fn speech_session_guard_tracks_echo_and_blocks_post_stop_playback() {
        use ut_engine::live_captions::SessionStopReason;

        let mut guard = SpeechSessionGuard::new(EchoSuppressionConfig::default());
        let spoken = Spoken {
            kind: SpokenKind::Cue,
            cue_id: "turn-1".into(),
            revision: 1,
            text: "Gleis sieben.".into(),
        };
        assert!(guard.begin_tts_playback(spoken.clone(), 1000, 2200));
        // Echo inside playback window + tail margin is suppressed cleanly.
        assert_eq!(
            guard.handle_asr_pass(1100, 2400, "Gleis sieben."),
            AsrDecision::SuppressedEcho
        );
        assert_eq!(guard.suppressed_echo_count(), 1);
        // Distinct speaker barge-in interrupts active playback cleanly.
        assert_eq!(
            guard.handle_asr_pass(1500, 1900, "Wait, platform four instead."),
            AsrDecision::BargeInInterruptedPlayback
        );
        assert!(guard.active_playback().is_none());

        // Stopping via cancel, device loss, or close blocks all post-stop playback.
        for (reason, expected) in [
            ("cancel", SessionStopReason::Cancelled),
            ("device_loss", SessionStopReason::DeviceLost),
            ("close", SessionStopReason::Closed),
        ] {
            let mut g = SpeechSessionGuard::new(EchoSuppressionConfig::default());
            match reason {
                "cancel" => {
                    let c = CancelToken::new();
                    c.cancel();
                    assert!(g.sync_cancel_token(&c));
                }
                "device_loss" => g.stop_on_device_loss(),
                _ => g.stop_on_close(),
            }
            assert_eq!(g.stopped_reason(), Some(expected));
            assert!(!g.begin_tts_playback(spoken.clone(), 100, 500));
            assert!(!g.record_playback_window("turn-2", 1, 100, 500, "Post stop"));
            assert_eq!(
                g.handle_asr_pass(200, 400, "Hello"),
                AsrDecision::IgnoredStopped
            );
            assert!(g.emitted_spoken().is_empty());
            assert_eq!(g.blocked_post_stop_attempts(), 2);
        }

        // Session::stop transitions active guard to Closed.
        let session = Session::default();
        let active = session.current_guard();
        session.stop();
        assert_eq!(
            active.lock().expect("guard").stopped_reason(),
            Some(SessionStopReason::Closed)
        );
    }
}
