use super::*;
use transcript::{prefix, visible_text};
use ut_audio::asr::TranscriptUnitKind as Kind;
use ut_core::{UtError, UtResult};
use ut_engine::captions::{self, Review, Settings};

#[derive(Default)]
struct State {
    original: Option<Transcript>,
    review: Review,
}
type Shared = Arc<Mutex<State>>;
type Slot = Arc<Mutex<Option<CancelToken>>>;

fn discard(ui: &MainWindow) -> bool {
    !ui.get_audio_dirty() || confirm_removal("Discard unsaved caption corrections?".into())
}

fn replace(
    ui: &MainWindow,
    shared: &Shared,
    original: Option<Transcript>,
    title: String,
    recording: SharedString,
) {
    let mut rows = vec![];
    if let Some(tr) = &original {
        for (i, u) in tr
            .units
            .iter()
            .enumerate()
            .filter(|(_, u)| u.kind != Kind::Silence)
        {
            let stamp = prefix(u) + u.speaker.as_deref().unwrap_or_default();
            rows.push(CaptionRow {
                idx: i as i32,
                stamp: stamp.into(),
                source: visible_text(u).into(),
                editable: u.kind == Kind::Speech,
                ..Default::default()
            });
        }
    }
    let title = if original.as_ref().is_some_and(|tr| tr.demo) {
        format!("Demo · {title}")
    } else {
        title
    };
    ui.set_audio_title(title.into());
    ui.set_can_link(
        recording.is_empty()
            && original
                .as_ref()
                .is_some_and(|t| t.recording_sha256.is_some()),
    );
    ui.set_audio_file(recording);
    ui.set_audio_dirty(false);
    ui.set_had_preview(false);
    ui.set_scope_valid(false);
    ui.set_caption_ready(false);
    ui.set_caption_rows(ModelRc::new(VecModel::from(rows)));
    if let Ok(mut s) = shared.lock() {
        *s = State {
            original,
            ..Default::default()
        };
    }
}

fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn snapshot(ui: &MainWindow, shared: &Shared) -> UtResult<Transcript> {
    let mut tr = shared
        .lock()
        .ok()
        .and_then(|s| s.original.clone())
        .ok_or_else(|| UtError::Usage("Open a transcript first.".into()))?;
    let rows = ui
        .get_caption_rows()
        .iter()
        .map(|r| prefix(&tr.units[r.idx as usize]) + r.source.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    apply_transcript_edits(&mut tr, &rows).map_err(UtError::Usage)?;
    tr.validate()?;
    Ok(tr)
}

fn scope(ui: &MainWindow) -> [String; 6] {
    [
        ui.get_source_lang(),
        ui.get_target_lang(),
        ui.get_backend_spec(),
        ui.get_project_id(),
        ui.get_formality(),
        ui.get_glossary_file(),
    ]
    .map(|v| v.to_string())
}

fn settings([source, target, backend, project, tone, path]: [String; 6]) -> UtResult<Settings> {
    let glossary = load_glossary_auto(&path, &source, &target);
    if !path.is_empty() && glossary.is_none() {
        return Err(UtError::Usage("Cannot read the selected glossary.".into()));
    }
    let style = style_from_ui(&target, &tone);
    Ok(Settings {
        source,
        target,
        backend,
        project,
        glossary,
        style,
    })
}

fn save(ui: &MainWindow, shared: &Shared, path: &Path, json: bool) -> UtResult<String> {
    let tr = snapshot(ui, shared)?;
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    if json {
        if ext != "json" {
            return Err(UtError::Usage(
                "Save the transcript as a .ut-transcript.json file.".into(),
            ));
        }
        save_new_file(path, &captions::encode(&tr)?)?;
        ui.set_audio_dirty(false);
        return Ok(format!("Saved {}", name(path)));
    }
    let mode = if ui.get_audio_subtitle_mode().as_str() == "Split long lines" {
        SubtitleMode::ResegmentTurns
    } else {
        SubtitleMode::PreserveCues
    };
    let (out, warnings) = if ui.get_audio_export().as_str() == "Original" {
        captions::original(&tr, mode, &ext)?
    } else {
        let opts = settings(scope(ui))?;
        shared
            .lock()
            .map_err(|_| UtError::Internal("Review unavailable.".into()))?
            .review
            .export(
                &tr,
                &opts,
                ui.get_audio_export().as_str() == "Both languages",
                mode,
                &ext,
            )?
    };
    save_new_file(path, out.as_bytes())?;
    Ok(format!(
        "Saved {} · {} warnings",
        name(path),
        warnings.len()
    ))
}

fn pick_audio() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .add_filter(
            "Recording",
            &[
                "wav", "flac", "mp3", "m4a", "ogg", "mp4", "mkv", "webm", "opus", "aac",
            ],
        )
        .pick_file()
}

fn handle(ui: &MainWindow, shared: &Shared, action: &str) -> UtResult<Option<String>> {
    if matches!(action, "load" | "attachment") {
        let selected = if action == "attachment" {
            Some(PathBuf::from(ui.get_attached_path().as_str()))
        } else {
            rfd::FileDialog::new()
                .add_filter("Transcript", &["json"])
                .pick_file()
        };
        let Some(path) = selected else {
            return Ok(None);
        };
        let (tr, _) = captions::load(&path)?;
        if !discard(ui) {
            return Ok(None);
        }
        let label = if tr.demo {
            "Demo transcript"
        } else {
            "Transcript"
        };
        let count = tr.units.iter().filter(|u| u.kind != Kind::Silence).count();
        let mut recording = ui.get_audio_file();
        if ut_engine::speech::verify_recording(Path::new(recording.as_str()), &tr).is_err() {
            recording = SharedString::default();
        }
        let message = if tr.recording_sha256.is_none() {
            "Text only. No recording fingerprint."
        } else if recording.is_empty() {
            "Link the original to listen."
        } else {
            "Recording verified."
        };
        replace(ui, shared, Some(tr), name(&path), recording);
        return Ok(Some(format!("{label} · {count} captions. {message}")));
    }
    if action == "link" {
        let Some(path) = pick_audio() else {
            return Ok(None);
        };
        ut_engine::speech::verify_recording(&path, &snapshot(ui, shared)?)?;
        ui.set_audio_file(path.display().to_string().into());
        ui.set_can_link(false);
        return Ok(Some(format!("Linked {}", name(&path))));
    }
    if action == "use" {
        if !ui.get_quick_source().is_empty()
            || !ui.get_quick_target().is_empty()
            || !matches!(
                ui.get_attachment_kind().as_str(),
                "" | "audio" | "speech" | "transcript"
            )
        {
            return Ok(Some("Choose New in Translate to clear the current draft first. Your transcript will stay here.".into()));
        }
        let tr = snapshot(ui, shared)?;
        let text = tr
            .units
            .iter()
            .filter(|s| s.kind != Kind::Silence)
            .map(visible_text)
            .collect::<Vec<_>>()
            .join("\n");
        ui.invoke_compose_action("detach".into());
        ui.set_quick_source(text.into());
        ui.set_quick_status(
            if tr.demo {
                "Demo transcript. These are sample words."
            } else {
                "Review the transcript, then choose a task."
            }
            .into(),
        );
        return Ok(None);
    }
    let json = action == "save";
    let dialog = rfd::FileDialog::new();
    let selected = if json {
        dialog
            .add_filter("Transcript", &["json"])
            .set_file_name("transcript.ut-transcript.json")
    } else {
        dialog
            .add_filter("WebVTT or SubRip", &["vtt", "srt"])
            .set_file_name("subtitles.vtt")
    };
    selected
        .save_file()
        .map(|path| save(ui, shared, &path, json))
        .transpose()
}

fn publish(ui: &MainWindow, shared: &Shared, review: Review) {
    let rows = ui.get_caption_rows();
    let mut warnings = 0;
    for i in 0..rows.row_count() {
        if let Some(mut row) = rows.row_data(i)
            && let Some(line) = review.line(row.idx as usize)
        {
            row.target = line.text.clone().into();
            row.changed = false;
            warnings += line.warnings.len();
            row.warning = line
                .warnings
                .first()
                .map(|w| w.message.clone())
                .unwrap_or_default()
                .into();
            rows.set_row_data(i, row);
        }
    }
    let label = if ui.get_backend_spec().starts_with("fake") {
        "Demo"
    } else {
        "Translation"
    };
    ui.set_audio_status(
        format!(
            "{label} · {} updated · {} unchanged · {warnings} warnings",
            review.updated, review.reused
        )
        .into(),
    );
    if let Ok(mut s) = shared.lock() {
        s.review = review;
    }
    ui.set_had_preview(true);
    ui.set_scope_valid(true);
    ui.set_caption_ready(true);
}

pub fn install(
    ui: &MainWindow,
    slot: Slot,
    session: Arc<Mutex<QuickSession>>,
    voice: Rc<voice::Session>,
) {
    let state = Shared::default();
    let weak = ui.as_weak();
    ui.window().on_close_requested(move || {
        if weak.upgrade().is_some_and(|ui| !discard(&ui)) {
            slint::CloseRequestResponse::KeepWindowShown
        } else {
            slint::CloseRequestResponse::HideWindow
        }
    });
    let weak = ui.as_weak();
    ui.on_choose_audio_file(move || {
        if let Some(ui) = weak.upgrade().filter(|u| !u.get_is_busy())
            && let Some(path) = pick_audio()
        {
            ui.invoke_open_recording(path.display().to_string().into());
        }
    });
    let weak = ui.as_weak();
    let shared = state.clone();
    ui.on_open_recording(move |file| {
        if let Some(ui) = weak
            .upgrade()
            .filter(|u| !u.get_is_busy() && u.get_audio_file() != file && discard(u))
        {
            replace(&ui, &shared, None, name(Path::new(file.as_str())), file);
            ui.set_audio_status("Choose Transcribe to review the recording.".into());
        }
    });
    let weak = ui.as_weak();
    let shared = state.clone();
    ui.on_export_preview(move |path| {
        if let Some(ui) = weak.upgrade().filter(|u| u.get_caption_ready()) {
            match save(&ui, &shared, Path::new(path.as_str()), false) {
                Ok(_) => ui.set_last_output_path(path),
                Err(e) => ui.set_audio_status(e.to_string().into()),
            }
        }
    });
    let weak = ui.as_weak();
    let shared = state.clone();
    ui.on_caption_action(move |action| {
        if let Some(ui) = weak.upgrade().filter(|u| !u.get_is_busy()) {
            match handle(&ui, &shared, action.as_str()) {
                Ok(Some(message)) => ui.set_audio_status(message.into()),
                Err(e) => ui.set_audio_status(e.to_string().into()),
                _ => (),
            }
        }
    });
    let weak = ui.as_weak();
    ui.on_load_transcript_clicked(move || {
        if let Some(ui) = weak.upgrade() {
            ui.invoke_caption_action("load".into());
        }
    });
    let weak = ui.as_weak();
    ui.on_save_transcript_clicked(move || {
        if let Some(ui) = weak.upgrade() {
            ui.invoke_caption_action("save".into());
        }
    });
    let weak = ui.as_weak();
    ui.on_use_transcript(move || {
        if let Some(ui) = weak.upgrade() {
            ui.invoke_caption_action("use".into());
        }
    });
    let weak = ui.as_weak();
    ui.on_edit_caption(move |index, value| {
        let Some(ui) = weak.upgrade().filter(|u| !u.get_is_busy()) else {
            return;
        };
        let rows = ui.get_caption_rows();
        if let Some(mut row) = rows
            .row_data(index as usize)
            .filter(|r| r.editable && r.source != value)
        {
            row.source = value;
            row.changed = true;
            row.target = SharedString::default();
            rows.set_row_data(index as usize, row);
            ui.set_audio_dirty(true);
            ui.set_caption_ready(false);
            ui.set_audio_status(
                "Correction pending. Update captions to review it, or save the edited transcript."
                    .into(),
            );
        }
    });
    let weak = ui.as_weak();
    let shared = state.clone();
    let active = slot.clone();
    let audio = voice.clone();
    ui.on_play_caption(move |index| {
        let Some(ui) = weak.upgrade().filter(|u| !u.get_is_busy()) else {
            return;
        };
        let Some(row) = ui.get_caption_rows().row_data(index as usize) else {
            return;
        };
        let Some(tr) = shared.lock().ok().and_then(|s| s.original.clone()) else {
            return;
        };
        let path = PathBuf::from(ui.get_audio_file().as_str());
        let ffmpeg = ui.get_audio_allow_ffmpeg();
        let token = register_cancel_token(&active);
        ui.set_is_busy(true);
        ui.set_audio_status(format!("Playing {}", row.stamp).into());
        let end = active.clone();
        let cb = ui.as_weak();
        let idx = row.idx as usize;
        audio.launch(token.clone(), move || {
            let result = ut_engine::speech::play_cue(&path, &tr, idx, ffmpeg, &token);
            clear_cancel_token(&end);
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = cb.upgrade() {
                    ui.set_is_busy(false);
                    ui.set_audio_status(
                        result
                            .map(|_| "Played the original caption.".to_string())
                            .unwrap_or_else(|e| e.to_string())
                            .into(),
                    );
                }
            });
        });
    });

    let weak = ui.as_weak();
    let shared = state.clone();
    let active = slot.clone();
    ui.on_translate_audio_subtitles_clicked(move || {
        let Some(ui) = weak.upgrade().filter(|u| !u.get_is_busy()) else {
            return;
        };
        let tr = match snapshot(&ui, &shared) {
            Ok(tr) => tr,
            Err(e) => {
                ui.set_audio_status(e.to_string().into());
                return;
            }
        };
        let Some(previous) = shared.lock().ok().map(|s| s.review.clone()) else {
            return;
        };
        let key = scope(&ui);
        let engine = session.clone();
        let token = register_cancel_token(&active);
        let end = active.clone();
        let cb = ui.as_weak();
        let done = shared.clone();
        ui.set_is_busy(true);
        ui.set_audio_status("Translating captions…".into());
        thread::spawn(move || {
            let result = settings(key.clone()).and_then(|opts| {
                let mut worker = engine
                    .lock()
                    .map_err(|_| UtError::Internal("Translator unavailable.".into()))?;
                previous.translate(&tr, &opts, &mut worker, &token)
            });
            clear_cancel_token(&end);
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = cb.upgrade() else {
                    return;
                };
                ui.set_is_busy(false);
                if token.is_cancelled() || scope(&ui) != key {
                    ui.set_audio_status("Stopped. Your corrections are still here.".into());
                    return;
                }
                match result {
                    Ok(review) => publish(&ui, &done, review),
                    Err(e) => ui.set_audio_status(e.to_string().into()),
                }
            });
        });
    });
    {
        let ui_weak = ui.as_weak();
        let tr_slot = state;

        ui.on_transcribe_audio_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let audio_path = PathBuf::from(ui.get_audio_file().as_str());
            let src_lang = ui.get_source_lang().to_string();
            if ui.get_is_busy() || !discard(&ui) { return; }
            let asr_spec = ui.get_audio_asr_spec().trim().to_owned();
            let allow_ff = ui.get_audio_allow_ffmpeg();
            let token = register_cancel_token(&slot);
            let session_token=token.clone();
            let done = slot.clone();
            ui.set_is_busy(true);
            ui.set_audio_status(if asr_spec=="fake" { "Preparing demo captions…" } else { "Finding speech and transcribing…" }.into());
            let ui_cb = ui_weak.clone();
            let tr_done = Arc::clone(&tr_slot);
            let task = move || {
                let result = ut_engine::speech::recognize(&audio_path, &src_lang, &asr_spec, allow_ff, &token);
                clear_cancel_token(&done);
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = ui_cb.upgrade() else {return;};
                    ui.set_is_busy(false);
                    if token.is_cancelled() || Path::new(ui.get_audio_file().as_str()) != audio_path {
                        ui.set_audio_status("Stopped. Previous captions are unchanged.".into());
                        return;
                    }
                    match result {
                        Ok(tr) => {
                            let warn_cnt = tr.warnings.len();
                            replace(&ui,&tr_done,Some(tr),name(&audio_path),ui.get_audio_file());
                            let count=ui.get_caption_rows().row_count();
                            let label=if asr_spec=="fake" { "Demo" } else { "Transcript" };
                            let status=if count==0 { "No speech detected.".to_string() } else {
                                format!("{label} · {count} captions · {warn_cnt} warnings. Check names and amounts before exporting.")
                            };
                            ui.set_audio_status(status.into());
                        }
                        Err(e) => ui.set_audio_status(format!("Could not transcribe. {e} Previous captions are unchanged.").into()),
                    }
                });
            };
            if ui.get_audio_recognizer()=="Parakeet" && !allow_ff {
                voice.launch(session_token,task);
            } else {
                thread::spawn(task);
            }
        });
    }
}
