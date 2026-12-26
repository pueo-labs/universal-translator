//! All input methods share one attachment and the same submission path.
use super::*;
use slint::winit_030::{EventResult, WinitWindowAccessor, winit::event::WindowEvent};
use std::{
    cell::RefCell,
    io::{Cursor, Read},
    time::Instant,
};

type Session = Arc<Mutex<QuickSession>>;
type Slot = Arc<Mutex<Option<CancelToken>>>;

/// Monotonic request sequence counter preventing stale async completions from
/// overwriting newer composer inputs, detection choices, or translations.
#[derive(Clone, Default)]
pub(crate) struct RequestSeq(Arc<std::sync::atomic::AtomicU64>);

impl RequestSeq {
    pub(crate) fn advance(&self) -> u64 {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1
    }

    pub(crate) fn is_current(&self, seq: u64) -> bool {
        seq != 0 && self.0.load(std::sync::atomic::Ordering::SeqCst) == seq
    }
}

/// Apply language-identification choices/spans ONLY if `detect_seq` is still current
/// and the composer source/pair still match the input that triggered detection.
pub(crate) fn apply_guarded_detect_outcome(
    ui: &MainWindow,
    detect_seq: &RequestSeq,
    seq: u64,
    input: &str,
    source_lang: &str,
    target_lang: &str,
    outcome: ut_core::UtResult<ut_core::Identification>,
) -> bool {
    if !detect_seq.is_current(seq)
        || ui.get_quick_source().as_str() != input
        || ui.get_source_lang().as_str() != source_lang
        || ui.get_target_lang().as_str() != target_lang
    {
        return false;
    }
    ui.set_span_original(input.into());
    ui.set_span_index(-1);
    ui.set_span_rows(ModelRc::default());
    ui.set_source_choices(ModelRc::default());
    ui.set_source_unknown(false);
    let message = match outcome {
        Ok(r) => {
            if r.spans.len() > 1 {
                let rows =
                    r.spans
                        .iter()
                        .enumerate()
                        .map(|(i, span)| SpanRow {
                            script: format!(
                                "{}   {}",
                                span.script,
                                span.candidate.as_deref().map(language).unwrap_or("Unknown")
                            )
                            .into(),
                            content: {
                                let start = if i == 0 { 0 } else { span.start };
                                let end = r.spans.get(i + 1).map_or(
                                    if r.truncated { span.end } else { input.len() },
                                    |next| next.start,
                                );
                                input[start..end].trim_end().into()
                            },
                        })
                        .collect::<Vec<_>>();
                ui.set_span_rows(ModelRc::new(VecModel::from(rows)));
            }
            use ut_core::IdentificationStatus::*;
            ui.set_source_unknown(r.status == Unknown && !r.truncated);
            let source = language(&r.detection.lang);
            let mut message = match (r.pair_support, r.status) {
                ("missing_pack", _) => format!(
                    "No installed pack for this selection ({source} to {}). Import it in Models or choose another model.",
                    language(target_lang)
                ),
                ("unsupported", _) => format!(
                    "This model has no setup for {source} to {}. Choose another model or language.",
                    language(target_lang)
                ),
                (_, Explicit) => format!("Using {source} as selected."),
                (_, Identified) => format!("The text looks like {source}."),
                (_, Insufficient) => "Choose the source language or add more text.".into(),
                (_, Unknown) => {
                    "Choose the source language or open Explore to study the text.".into()
                }
                (_, Mixed) => {
                    "Select a passage below or choose a language for the whole text.".into()
                }
                (_, Ambiguous) => {
                    let choices = r
                        .candidates
                        .iter()
                        .take(3)
                        .map(|tag| SourceChoice {
                            code: tag.as_str().into(),
                            name: language(tag).into(),
                        })
                        .collect::<Vec<_>>();
                    if !r.truncated {
                        ui.set_source_choices(ModelRc::new(VecModel::from(choices)));
                    }
                    "Choose the source language, or add more context.".into()
                }
            };
            if r.truncated {
                message.push_str(" Only part of the text was checked.");
            }
            message
        }
        Err(e) => e.to_string(),
    };
    ui.set_identification_source(source_lang.into());
    ui.set_identification_target(target_lang.into());
    ui.set_identification_note(message.as_str().into());
    ui.set_quick_status(message.into());
    true
}

/// Apply a finished quick-translation result ONLY if `req_seq` is still current
/// and none of the composer inputs/settings have changed since dispatch.
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_guarded_translate_outcome(
    ui: &MainWindow,
    req_seq: &RequestSeq,
    seq: u64,
    cancel: &CancelToken,
    whole: &str,
    selected: &str,
    previous: &str,
    src_lang: &str,
    tgt_lang: &str,
    formality: &str,
    backend: &str,
    project: &str,
    gloss_path: &str,
    elapsed_ms: u128,
    queue_ms: u128,
    res: ut_core::UtResult<ut_engine::QuickResult>,
) -> bool {
    if !req_seq.is_current(seq) {
        return false;
    }
    ui.set_is_busy(false);
    if cancel.is_cancelled()
        || ui.get_quick_target().as_str() != previous
        || ui.get_quick_source().as_str() != whole
        || ui.get_span_text().as_str() != selected
        || ui.get_source_lang().as_str() != src_lang
        || ui.get_target_lang().as_str() != tgt_lang
        || ui.get_formality().as_str() != formality
        || ui.get_backend_spec().as_str() != backend
        || ui.get_project_id().as_str() != project
        || ui.get_glossary_file().as_str() != gloss_path
    {
        ui.set_quick_status("Canceled or input changed. Previous result kept.".into());
        return false;
    }
    let src = if selected.is_empty() { whole } else { selected };
    apply_quick_translate_result(
        ui, src, selected, src_lang, tgt_lang, backend, elapsed_ms, queue_ms, res,
    );
    true
}

pub(super) fn choices() -> Vec<String> {
    let mut values = vec!["fake".to_string()];
    if let Ok(spec) = std::env::var("UT_CHAT_BACKEND")
        && spec.starts_with("ollama:")
    {
        values.push(spec);
    }
    if let Some(root) = std::env::var_os("UT_INDEX_DIR").map(PathBuf::from) {
        for q in ["q4", "q6"] {
            if let Ok((name, _)) = ut_core::index::weights(q)
                && root.join(name).is_file()
            {
                values.push(format!("index:{q}"));
            }
        }
    }
    if std::env::var_os("UT_HY_DIR")
        .is_some_and(|d| Path::new(&d).join(ut_core::index::HY_FILE).is_file())
    {
        values.push("hy-mt3:7b".into());
    }
    values
}

fn sync(ui: &MainWindow, models: &[String]) {
    let current = ui.get_backend_spec();
    let selected = ui
        .get_tutor_specs()
        .row_data(ui.get_tutor_index() as usize)
        .unwrap_or_default();
    let mut specs = vec![SharedString::default()];
    let mut tutors = vec![SharedString::from("Same as tutor")];
    for spec in models {
        let policy = ut_engine::assistant::TutorTools {
            translator: Some(spec.clone()),
            ..Default::default()
        };
        if spec != current.as_str()
            && policy
                .validate(ut_engine::assistant::Purpose::Tutor)
                .is_ok()
        {
            specs.push(spec.as_str().into());
            tutors.push(ui.invoke_friendly_model(spec.as_str().into()));
        }
    }
    let chosen = specs
        .iter()
        .position(|s| s == &selected)
        .unwrap_or_default();
    ui.set_tutor_specs(ModelRc::new(VecModel::from(specs)));
    ui.set_tutor_labels(ModelRc::new(VecModel::from(tutors)));
    ui.set_tutor_index(chosen as i32);
    let mut labels: Vec<_> = models
        .iter()
        .map(|m| ui.invoke_friendly_model(m.as_str().into()))
        .collect();
    let index = models
        .iter()
        .position(|m| m == current.as_str())
        .unwrap_or_else(|| {
            labels.push(ui.invoke_friendly_model(current));
            models.len()
        });
    labels.push("Find models…".into());
    ui.set_model_labels(ModelRc::new(VecModel::from(labels)));
    ui.set_model_index(index as i32);
    // The list box goes back to its first row when its rows change. Put the
    // selection back once it has done so.
    let weak = ui.as_weak();
    slint::Timer::single_shot(std::time::Duration::from_millis(40), move || {
        if let Some(ui) = weak.upgrade() {
            let rows = ui.get_model_labels().row_count() as i32;
            if index as i32 != ui.get_model_index() && (index as i32) < rows - 1 {
                ui.set_model_index(index as i32);
            }
        }
    });
}

fn reset_result(ui: &MainWindow) {
    ui.set_quick_target("".into());
    ui.set_previous_script("".into());
    ui.set_comedy_dirty(false);
    ui.set_rehearsal_part(0);
    ui.set_quick_result_label("".into());
    ui.set_quick_status("".into());
    ui.set_quick_warnings_summary("".into());
    ui.set_quick_details("".into());
    ui.set_feedback("".into());
    ui.set_span_index(-1);
}

fn detach(ui: &MainWindow, image: &RefCell<Vec<u8>>) {
    *image.borrow_mut() = vec![];
    ui.set_attachment_picture(Default::default());
    ui.set_attachment("".into());
    ui.set_attachment_kind("".into());
    ui.set_attached_path("".into());
    ui.set_attachment_info("".into());
    reset_result(ui);
}

fn picture(path: &Path) -> Result<(Vec<u8>, slint::Image, String), &'static str> {
    let size = "Choose a still image up to 8 MiB and 12 megapixels.";
    let invalid = "Cannot read this image. Try PNG, JPEG or WebP.";
    let mut bytes = vec![];
    let limit = ut_engine::vision::MAX_PNG;
    File::open(path)
        .and_then(|f| f.take(limit as u64 + 1).read_to_end(&mut bytes))
        .map_err(|_| invalid)?;
    if bytes.len() > limit {
        return Err(size);
    }
    let reader = image::ImageReader::new(Cursor::new(&bytes))
        .with_guessed_format()
        .map_err(|_| invalid)?;
    let kind = reader.format().ok_or(invalid)?;
    let (w, h) = reader.into_dimensions().map_err(|_| invalid)?;
    if w == 0 || h == 0 || w > 8192 || h > 8192 || w * h > 12_000_000 {
        return Err(size);
    }
    if kind == image::ImageFormat::Png {
        ut_engine::vision::validate_png(&bytes).map_err(|_| invalid)?;
    }
    let pixels = image::load_from_memory_with_format(&bytes, kind).map_err(|_| invalid)?;
    // Preview and worker see the same still, without the original metadata.
    let mut png = Cursor::new(Vec::new());
    pixels
        .to_rgba8()
        .write_to(&mut png, image::ImageFormat::Png)
        .map_err(|_| invalid)?;
    if png.get_ref().len() > limit {
        return Err("Image too large after conversion. Try cropping it.");
    }
    let thumb = pixels.thumbnail(900, 450).into_rgba8();
    let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
        thumb.as_raw(),
        thumb.width(),
        thumb.height(),
    );
    Ok((
        png.into_inner(),
        slint::Image::from_rgba8(buffer),
        format!("{w} × {h} pixels"),
    ))
}

fn attach(ui: &MainWindow, path: &Path, image: &RefCell<Vec<u8>>) -> Result<(), &'static str> {
    if !path.is_file() || path.to_str().is_none() {
        return Err("Choose a readable file.");
    }
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    let (kind, info) = match ext.as_str() {
        "url" => {
            let link = super::page::shortcut(path)?;
            if !ui.get_quick_source().is_empty() {
                return Err("Start a new translation before opening a shortcut.");
            }
            detach(ui, image);
            ui.set_quick_source(link.into());
            return Ok(());
        }
        "json"
            if path
                .to_string_lossy()
                .to_ascii_lowercase()
                .ends_with(".ut-transcript.json") =>
        {
            let (tr, _) = ut_engine::captions::load(path)
                .map_err(|_| "Check the file size, timing and contents of this transcript.")?;
            let count = tr
                .units
                .iter()
                .filter(|u| u.kind != ut_audio::asr::TranscriptUnitKind::Silence)
                .count();
            detach(ui, image);
            (
                "transcript",
                format!("{count} captions · Review the original words and translation."),
            )
        }
        "png" | "jpg" | "jpeg" | "webp" => {
            let (bytes, view, dims) = picture(path)?;
            detach(ui, image);
            *image.borrow_mut() = bytes;
            ui.set_attachment_picture(view);
            ("image", dims)
        }
        "wav" if ui.get_voice_ready() && ut_audio::ingest::is_voice_clip(path) => {
            detach(ui, image);
            (
                "speech",
                "Parakeet · up to 30 seconds · mono 16 kHz WAV".to_string(),
            )
        }
        "wav" | "flac" | "mp3" | "m4a" | "ogg" | "mp4" | "webm" | "mkv" | "opus" | "aac" => {
            detach(ui, image);
            (
                "audio",
                "Choose speech recognition or a timed transcript in Media.".to_string(),
            )
        }
        _ => {
            detach(ui, image);
            ui.set_selected_file(path.to_string_lossy().as_ref().into());
            ui.set_last_output_path("".into());
            ui.set_status_line("".into());
            let res = inspect_file(path, &OoxmlPolicy::default());
            let summary = match &res {
                Ok(report) if report.supported && report.blockers.is_empty() => (
                    "document",
                    format!(
                        "{} · {} passages\nSaves a new copy beside the original.",
                        ext.to_uppercase(),
                        report.translatable_segments
                    ),
                ),
                Ok(report) => (
                    "unsupported",
                    report
                        .blockers
                        .first()
                        .map(|w| w.message.clone())
                        .unwrap_or_else(|| {
                            "This format is available for inspection only.".to_string()
                        }),
                ),
                Err(_) => (
                    "unsupported",
                    "Cannot translate this file. See Files for details.".to_string(),
                ),
            };
            apply_inspect_result(ui, res);
            summary
        }
    };
    ui.set_attachment_kind(kind.into());
    ui.set_attachment_info(info.into());
    ui.set_attached_path(path.to_string_lossy().as_ref().into());
    ui.set_attachment(
        path.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .as_ref()
            .into(),
    );
    Ok(())
}

fn translate_image(
    ui: &MainWindow,
    png: Vec<u8>,
    slot: Slot,
    session: Session,
    req_seq: &RequestSeq,
) {
    let backend = ui.get_backend_spec().to_string();
    if !(backend.starts_with("index:") || backend.starts_with("ollama:")) {
        ui.set_show_options(true);
        ui.set_quick_status(
            "Choose Index with its vision projector or a vision model in Ollama.".into(),
        );
        return;
    }
    let from = ui.get_source_lang().to_string();
    let to = ui.get_target_lang().to_string();
    let seq = req_seq.advance();
    let req_seq = req_seq.clone();
    let token = register_cancel_token(&slot);
    let weak = ui.as_weak();
    ui.set_is_busy(true);
    reset_result(ui);
    ui.set_quick_status("Reading the image…".into());
    thread::spawn(move || {
        let started = Instant::now();
        if let Ok(mut s) = session.lock() {
            s.clear();
        }
        let result = ut_engine::vision::translate_image(
            &png,
            &from,
            &to,
            &backend,
            &TranslateJobOptions::default_worker_exe(),
            &token,
        );
        clear_cancel_token(&slot);
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            if !req_seq.is_current(seq) {
                return;
            }
            ui.set_is_busy(false);
            if token.is_cancelled()
                || ui.get_source_lang().as_str() != from
                || ui.get_target_lang().as_str() != to
                || ui.get_backend_spec().as_str() != backend
            {
                ui.set_quick_status("Stopped. Translate again with the current settings.".into());
                return;
            }
            match result {
                Ok((translation, model)) => {
                    ui.set_quick_result_label(format!("Image to {}", language(&to)).into());
                    ui.set_quick_target(translation.into());
                    ui.set_quick_status(
                        format!("Translated in {:.2} s", started.elapsed().as_secs_f64()).into(),
                    );
                    ui.set_quick_details(model.model_id.into());
                    ui.set_quick_warnings_summary(
                        "Check names and numbers against the picture.".into(),
                    );
                }
                Err(e) => ui.set_quick_status(e.to_string().into()),
            }
        });
    });
}

pub fn install(
    ui: &MainWindow,
    slot: Slot,
    session: Session,
    voice: Rc<super::voice::Session>,
    native: bool,
    req_seq: RequestSeq,
    detect_seq: RequestSeq,
) {
    ui.set_voice_ready(super::voice::available());
    let translation_model = RefCell::new(String::new());
    let image = Rc::new(RefCell::new(Vec::new()));
    let models = Rc::new(RefCell::new(choices()));
    models.borrow_mut().extend(
        ui.get_model_packs()
            .iter()
            .map(|p| format!("pack:{}", p.pack_id)),
    );
    sync(ui, &models.borrow());
    let weak = ui.as_weak();
    let choices = models.clone();
    ui.on_sync_model(move || {
        if let Some(ui) = weak.upgrade() {
            sync(&ui, &choices.borrow());
        }
    });
    let weak = ui.as_weak();
    let values = models.clone();
    ui.on_compose_model(move |i| {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        if i == ui.get_model_labels().row_count() as i32 - 1 {
            ui.invoke_compose_action("models".into());
        } else if let Some(spec) = values.borrow().get(i as usize) {
            ui.set_backend_spec(spec.as_str().into());
            ui.set_model_index(i);
            if native && !ui.get_agent_privacy_ephemeral() {
                super::startup_model::save(spec);
            }
        }
    });
    let weak = ui.as_weak();
    let bytes = image.clone();
    let attach_req_seq = req_seq.clone();
    let attach_detect_seq = detect_seq.clone();
    ui.on_compose_attach(move |file| {
        let Some(ui) = weak.upgrade().filter(|u| !u.get_is_busy()) else {
            return;
        };
        attach_req_seq.advance();
        attach_detect_seq.advance();
        ui.set_active_tab(3);
        if let Err(e) = attach(&ui, Path::new(file.as_str()), &bytes) {
            ui.set_quick_status(e.into());
        }
    });
    let weak = ui.as_weak();
    let action_req_seq = req_seq.clone();
    let action_detect_seq = detect_seq.clone();
    ui.on_compose_action(move |action| {
        if action == "comedy-edited" {
            if let Some(ui) = weak.upgrade().filter(|u| !u.get_is_busy())
                && native
                && ui.get_task_mode() == "Comedy"
                && !ui.get_agent_privacy_ephemeral()
            {
                let _ = super::assistant::save_autosave(&ui);
            }
            return;
        }
        let Some(ui) = weak.upgrade().filter(|u| !u.get_is_busy()) else {
            return;
        };
        match action.as_str() {
            "compare-script"
                if ui.get_task_mode() == "Comedy" && !ui.get_previous_script().is_empty() =>
            {
                let other = ui.get_previous_script();
                ui.set_previous_script(ui.get_quick_target());
                ui.set_quick_target(other);
                let _ = super::assistant::check_script(&ui);
                if native && !ui.get_agent_privacy_ephemeral() {
                    let _ = super::assistant::save_autosave(&ui);
                }
                ui.set_quick_status("Swapped drafts. Compare again to switch back.".into());
            }
            "check-script" if ui.get_task_mode() == "Comedy" => {
                let status = super::assistant::check_script(&ui);
                ui.set_quick_status(status.into());
            }
            "comedy-project" if ui.get_task_mode() == "Comedy" => {
                if let Err(e) = super::assistant::project(&ui) {
                    ui.set_quick_status(e.into());
                }
            }
            "mode" => {
                action_req_seq.advance();
                action_detect_seq.advance();
                if ui.get_task_mode() == "Translate" {
                    let previous = translation_model.take();
                    if !previous.is_empty() {
                        ui.set_backend_spec(previous.into());
                    }
                } else if !ui.get_backend_spec().starts_with("ollama:")
                    && let Ok(chat) = std::env::var("UT_CHAT_BACKEND")
                    && chat.starts_with("ollama:")
                {
                    *translation_model.borrow_mut() = ui.get_backend_spec().to_string();
                    ui.set_backend_spec(chat.into());
                }

                reset_result(&ui);
                ui.set_comedy_keep("".into());
                ui.set_audience("".into());
                super::assistant::DesktopComedyBrief::clear_ui(&ui);
            }
            "original" | "listen" | "record" | "bundle" => {
                super::voice::start(&ui, action.as_str(), slot.clone(), &voice)
            }
            "new" | "detach" => {
                if action == "new"
                    && native
                    && ui.get_task_mode() == "Comedy"
                    && ui.get_comedy_dirty()
                    && !confirm_removal("Discard unsaved comedy edits?".into())
                {
                    return;
                }
                action_req_seq.advance();
                action_detect_seq.advance();
                detach(&ui, &image);
                ui.set_active_tab(3);
                if action == "new" {
                    ui.set_quick_source("".into());
                    ui.set_comedy_keep("".into());
                    ui.set_audience("".into());
                    super::assistant::DesktopComedyBrief::clear_ui(&ui);
                    if native {
                        super::assistant::clear_autosave();
                    }
                    ui.set_show_options(false);
                    ui.set_restore_composer_focus(false);
                }
            }
            "pick" => {
                if let Some(p) = rfd::FileDialog::new().pick_file()
                    && let Some(file) = p.to_str()
                {
                    ui.invoke_compose_attach(file.into());
                }
            }
            "models" => {
                ui.set_is_busy(true);
                ui.set_quick_status("Checking installed models…".into());
                let weak = ui.as_weak();
                let port = std::env::var("UT_OLLAMA_PORT")
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(11434);
                thread::spawn(move || {
                    let installed = ut_engine::doctor::probe_loopback_ollama_models(port);
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = weak.upgrade() {
                            ui.set_is_busy(false);
                            ui.invoke_found_models(ModelRc::new(VecModel::from(
                                installed
                                    .into_iter()
                                    .map(SharedString::from)
                                    .collect::<Vec<_>>(),
                            )));
                        }
                    });
                });
            }
            "captions" => {
                ui.invoke_open_recording(ui.get_attached_path());
                ui.set_track_mode(false);
                ui.set_active_tab(2);
            }
            "link" => super::page::load(&ui, slot.clone()),
            "submit" => match ui.get_attachment_kind().as_str() {
                "speech" => super::voice::start(&ui, "hear", slot.clone(), &voice),
                "" | "document" | "image" if ui.get_task_mode() != "Translate" => {
                    super::assistant::submit(
                        &ui,
                        image.borrow().clone(),
                        slot.clone(),
                        session.clone(),
                    )
                }
                "" => ui.invoke_translate_text_clicked(),
                "transcript" => {
                    ui.set_active_tab(2);
                    ui.set_track_mode(false);
                    ui.invoke_caption_action("attachment".into());
                }
                "audio" => {
                    ui.invoke_open_recording(ui.get_attached_path());
                    ui.set_track_media(ui.get_attached_path());
                    ui.set_track_mode(false);
                    ui.set_active_tab(2);
                }
                "image" => translate_image(
                    &ui,
                    image.borrow().clone(),
                    slot.clone(),
                    session.clone(),
                    &action_req_seq,
                ),
                "document" => {
                    if let Ok(mut s) = session.try_lock() {
                        s.clear();
                    }
                    ui.set_selected_file(ui.get_attached_path());
                    ui.set_revise_from_rev("".into());
                    ui.set_last_output_path("".into());
                    ui.invoke_translate_file_clicked();
                }
                _ => {
                    ui.set_selected_file(ui.get_attached_path());
                    ui.set_active_tab(0);
                }
            },
            _ => {}
        }
    });
    let weak = ui.as_weak();
    ui.on_found_models(move |list| {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        populate_models_ui(&ui);
        let mut items = self::choices();
        items.extend(
            ui.get_model_packs()
                .iter()
                .map(|p| format!("pack:{}", p.pack_id)),
        );
        items.extend(list.iter().map(|m| format!("ollama:{m}")));
        let mut seen = std::collections::HashSet::new();
        items.retain(|s| seen.insert(s.clone()));
        // The demo backend is a test fixture. A person sees it only when the
        // app was started on it.
        let demo = ui.get_backend_spec() == "fake";
        if !demo {
            items.retain(|s| s != "fake");
        }
        let count = items.iter().filter(|s| *s != "fake").count();
        // With nothing chosen yet, start on the best model that is here.
        let picked = if ui.get_backend_spec().is_empty() {
            let installed: Vec<String> = list.iter().map(|m| m.to_string()).collect();
            let ready: Vec<String> = items
                .iter()
                .filter(|s| !s.starts_with("ollama:"))
                .cloned()
                .collect();
            super::startup_model::choose(super::startup_model::saved(), &ready, &installed)
        } else {
            None
        };
        *models.borrow_mut() = items;
        if let Some(spec) = &picked {
            ui.set_backend_spec(spec.as_str().into());
        }
        sync(&ui, &models.borrow());
        ui.set_quick_status(if let Some(spec) = picked {
            format!(
                "Using {} on this computer.",
                ui.invoke_friendly_model(spec.as_str().into())
            )
            .into()
        } else if count == 0 {
            "No translation model found on this computer.".into()
        } else {
            format!("Found {count} local models. Choose one from the list.").into()
        });
    });
    if native {
        let weak = ui.as_weak();
        ui.window().on_winit_window_event(move |_, event| {
            if let Some(ui) = weak.upgrade() {
                match event {
                    WindowEvent::HoveredFile(_) if !ui.get_is_busy() => ui.set_dragging(true),
                    WindowEvent::HoveredFileCancelled => ui.set_dragging(false),
                    WindowEvent::DroppedFile(file) => {
                        ui.set_dragging(false);
                        if let Some(s) = file.to_str() {
                            ui.invoke_compose_attach(s.into());
                        }
                    }
                    _ => (),
                }
            }
            EventResult::Propagate
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start_platform() {
        thread_local!(static READY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
        if !READY.replace(true) {
            i_slint_backend_testing::init_no_event_loop();
        }
    }

    fn fake_result(text: &str) -> ut_core::UtResult<ut_engine::QuickResult> {
        Ok(ut_engine::QuickResult {
            translation: text.into(),
            model: ut_core::ModelExecutionInfo {
                backend_id: "fake".into(),
                model_id: "fake".into(),
                model_sha256: None,
                execution_mode: "deterministic_fake".into(),
                network_egress: "denied".into(),
            },
            warnings: vec![],
            timing: ut_engine::QuickTiming {
                reused: false,
                startup_ms: 0,
                compute_ms: 1,
                total_ms: 1,
            },
        })
    }

    #[test]
    fn request_seq_drops_stale_translation_and_detection_completions() {
        start_platform();
        let ui = MainWindow::new().expect("window");
        let req_seq = RequestSeq::default();
        let detect_seq = RequestSeq::default();
        let cancel = CancelToken::new();

        // 1. Dispatch request 1 for input A, then supersede with request 2 for input B.
        let seq1 = req_seq.advance();
        ui.set_quick_source("Second sentence.".into());
        ui.set_source_lang("en".into());
        ui.set_target_lang("de".into());
        ui.set_backend_spec("fake".into());
        ui.set_quick_target("Zweiter Satz.".into());
        ui.set_is_busy(true);
        let seq2 = req_seq.advance();
        assert_ne!(seq1, seq2);

        // Late completion from seq1 MUST NOT overwrite newer target or clear seq2's `is_busy`.
        let applied_stale = apply_guarded_translate_outcome(
            &ui,
            &req_seq,
            seq1,
            &cancel,
            "First sentence.",
            "",
            "",
            "en",
            "de",
            "default",
            "fake",
            "desktop",
            "",
            12,
            1,
            fake_result("Erster Satz."),
        );
        assert!(!applied_stale);
        assert!(
            ui.get_is_busy(),
            "stale completion must not clear active busy state"
        );
        assert_eq!(ui.get_quick_target(), "Zweiter Satz.");

        // Current seq2 completion applies cleanly.
        let applied_fresh = apply_guarded_translate_outcome(
            &ui,
            &req_seq,
            seq2,
            &cancel,
            "Second sentence.",
            "",
            "Zweiter Satz.",
            "en",
            "de",
            "default",
            "fake",
            "desktop",
            "",
            10,
            1,
            fake_result("Neuer Satz."),
        );
        assert!(applied_fresh);
        assert!(!ui.get_is_busy());
        assert_eq!(ui.get_quick_target(), "Neuer Satz.");

        // 2. Late detection completion from older seq must never overwrite newer choices/source.
        let d_seq1 = detect_seq.advance();
        let d_seq2 = detect_seq.advance();
        ui.set_quick_source("Bonjour tout le monde.".into());
        ui.set_source_lang("fr".into());
        ui.set_target_lang("en".into());

        let old_nordic = ut_core::identify_text("Vi har en god dag i dag.").with_source("auto");
        assert!(!apply_guarded_detect_outcome(
            &ui,
            &detect_seq,
            d_seq1,
            "Vi har en god dag i dag.",
            "auto",
            "en",
            old_nordic,
        ));
        assert_eq!(ui.get_source_lang(), "fr");
        assert_eq!(ui.get_source_choices().row_count(), 0);

        let fresh_fr = ut_core::identify_text("Bonjour tout le monde.").with_source("fr");
        assert!(apply_guarded_detect_outcome(
            &ui,
            &detect_seq,
            d_seq2,
            "Bonjour tout le monde.",
            "fr",
            "en",
            fresh_fr,
        ));
        assert!(ui.get_quick_status().contains("French"));
    }
}
