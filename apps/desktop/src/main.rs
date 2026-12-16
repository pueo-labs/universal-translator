use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::thread;

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::{Model, ModelRc, PhysicalSize, Rgb8Pixel, SharedString, VecModel};
use ut_audio::Transcript;
use ut_core::{CancelToken, CollisionPolicy, Glossary, ProjectPreset, StyleProfile};
use ut_engine::{
    DeviceDoctorReport, QuickSession, ReviewRow, SubtitleMode, TranslateJobOptions,
    approve_review_segment, default_db_path, export_review_xliff, export_reviewed_document,
    inspect_file, load_review_rows, polish_review_segment, preview_revision_impact,
    reject_polish_segment, resume_job, retry_review_segment, retry_save_job, run_doctor,
    transcribe_audio_file, translate_file,
};
use ut_ooxml::OoxmlPolicy;
use ut_registry::ModelRegistry;
use ut_store::{SegmentProvenance, UtStore};

slint::include_modules!();

fn confirm_removal(description: String) -> bool {
    rfd::MessageDialog::new()
        .set_title("Confirm removal")
        .set_description(description)
        .set_level(rfd::MessageLevel::Warning)
        .set_buttons(rfd::MessageButtons::YesNo)
        .show()
        == rfd::MessageDialogResult::Yes
}

fn save_new_file(path: &Path, data: &[u8]) -> ut_core::UtResult<PathBuf> {
    let staged = ut_store::StagedOutput::write_bytes(path, &ut_core::JobId::new(), data)?;
    ut_store::commit_staged_file(&staged.staged_path, path, CollisionPolicy::Fail)
}

fn provenance_badge(p: &SegmentProvenance) -> &'static str {
    match p {
        SegmentProvenance::LockedIce => "[LOCKED · ICE]",
        SegmentProvenance::HumanApproved => "[APPROVED]",
        SegmentProvenance::HumanEdited => "[HUMAN EDITED]",
        SegmentProvenance::PolishedDraft => "[POLISH DIFF]",
        SegmentProvenance::FuzzyRepaired => "[FUZZY REPAIR]",
        SegmentProvenance::ImportedExternal => "[IMPORTED TM]",
        SegmentProvenance::FreshMt => "[FRESH MT]",
        SegmentProvenance::Untranslated => "[UNTRANSLATED]",
    }
}

fn load_glossary_auto(path: &str, src_lang: &str, tgt_lang: &str) -> Option<Glossary> {
    if path.is_empty() {
        return None;
    }
    let raw = std::fs::read_to_string(path).ok()?;
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".json") {
        return serde_json::from_str::<ProjectPreset>(&raw)
            .ok()?
            .inline_glossary;
    }
    if lower.ends_with(".tbx")
        || lower.ends_with(".xml")
        || raw.trim_start().starts_with("<?xml")
        || raw.contains("<tbx")
    {
        Some(Glossary::from_tbx(path, &raw))
    } else {
        Some(Glossary::from_delimited(path, &raw, src_lang, tgt_lang))
    }
}

fn apply_filter_to_review_ui(ui: &MainWindow, all_rows: &[ReviewSegmentRow]) {
    let q = ui.get_review_filter_query().to_string().to_lowercase();
    let badge = ui.get_review_filter_badge().to_string();
    let filtered: Vec<ReviewSegmentRow> = all_rows
        .iter()
        .filter(|r| {
            let badge_ok = badge == "All" || r.badge.as_str() == badge;
            let query_ok = q.is_empty()
                || r.source_wire.to_lowercase().contains(&q)
                || r.target_wire.to_lowercase().contains(&q)
                || r.locator.to_lowercase().contains(&q);
            badge_ok && query_ok
        })
        .cloned()
        .collect();
    let shown = filtered.len();
    ui.set_review_rows(ModelRc::new(VecModel::from(filtered)));
    ui.set_review_status(SharedString::from(format!(
        "Showing {shown} of {} segment(s)",
        all_rows.len()
    )));
}

fn style_from_ui(target_lang: &str, formality: &str) -> StyleProfile {
    let mut s = StyleProfile::default_for(target_lang);
    let f = formality.trim().to_ascii_lowercase();
    if matches!(f.as_str(), "default" | "formal" | "informal" | "polite") {
        s.formality = f;
    }
    s
}

fn format_transcript_text(tr: &Transcript) -> String {
    let mut lines = Vec::new();
    for u in &tr.units {
        match u.kind {
            ut_audio::asr::TranscriptUnitKind::Silence => {}
            ut_audio::asr::TranscriptUnitKind::Inaudible => {
                lines.push(format!(
                    "[{} - {}] [inaudible]",
                    format_ms(u.start_ms),
                    format_ms(u.end_ms)
                ));
            }
            ut_audio::asr::TranscriptUnitKind::Speech => {
                lines.push(format!(
                    "[{} - {}] {}",
                    format_ms(u.start_ms),
                    format_ms(u.end_ms),
                    u.text
                ));
            }
        }
    }
    lines.join("\n")
}

fn apply_transcript_edits(tr: &mut Transcript, edited_text: &str) {
    let edited_lines: Vec<String> = edited_text
        .lines()
        .map(|l| {
            l.find("] ")
                .map(|p| l[p + 2..].trim().to_string())
                .unwrap_or_else(|| l.trim().to_string())
        })
        .filter(|l| !l.is_empty())
        .collect();
    let mut line_idx = 0usize;
    for u in &mut tr.units {
        if u.kind != ut_audio::asr::TranscriptUnitKind::Silence {
            if let Some(new_txt) = edited_lines.get(line_idx)
                && u.kind == ut_audio::asr::TranscriptUnitKind::Speech
            {
                u.text = new_txt.clone();
            }
            line_idx += 1;
        }
    }
}

fn format_doctor_report(rep: &DeviceDoctorReport) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "Device: {}/{} · {} threads · {:.1} GiB RAM · network={}\nRecommended Tier: {}\nSQLite WAL DB: {} (writable={})\n",
        rep.os,
        rep.arch,
        rep.cpu_threads,
        rep.total_ram_gib,
        rep.network_egress,
        rep.recommended_tier,
        rep.db_path,
        rep.db_writable
    ));
    out.push_str("Local Runtimes:\n");
    for rt in &rep.runtimes {
        out.push_str(&format!(
            "  - {:16} available={:<5} {} ({})\n",
            rt.name,
            rt.available,
            rt.path_or_endpoint.as_deref().unwrap_or("-"),
            rt.detail
        ));
    }
    if !rep.ollama_local_models.is_empty() {
        out.push_str(&format!(
            "Loopback Ollama Models: {}\n",
            rep.ollama_local_models.join(", ")
        ));
    }
    out.push_str(&format!(
        "Audio Codecs: Tier-1 [{}] | Tier-2 FFmpeg available={}\nBuilt-in Formats: {}\n",
        rep.tier1_audio_codecs.join(", "),
        rep.tier2_ffmpeg_available,
        rep.builtin_formats.join(", ")
    ));
    out
}

fn sync_selected_segment_with_rows(ui: &MainWindow, all_rows: &[ReviewSegmentRow]) {
    let selected_id = ui.get_selected_seg_id();
    if selected_id.is_empty() {
        return;
    }
    if let Some(updated) = all_rows.iter().find(|r| r.seg_id == selected_id) {
        ui.set_selected_seg_source(updated.source_wire.clone());
        ui.set_selected_seg_target(updated.target_wire.clone());
        ui.set_selected_seg_badge(updated.badge.clone());
        ui.set_selected_seg_base(updated.base_target_wire.clone());
    } else {
        ui.set_selected_seg_id(SharedString::default());
        ui.set_selected_seg_source(SharedString::default());
        ui.set_selected_seg_target(SharedString::default());
        ui.set_selected_seg_badge(SharedString::default());
        ui.set_selected_seg_base(SharedString::default());
    }
}

fn populate_review_ui(
    ui: &MainWindow,
    doc_rev_id: &str,
    cache: &Arc<Mutex<Vec<ReviewSegmentRow>>>,
) {
    let db = default_db_path();
    match load_review_rows(&db, doc_rev_id) {
        Ok(rows) => {
            let count = rows.len();
            let ui_rows: Vec<ReviewSegmentRow> = rows
                .into_iter()
                .map(|r: ReviewRow| ReviewSegmentRow {
                    seg_id: SharedString::from(r.seg_id),
                    locator: SharedString::from(r.locator_display),
                    badge: SharedString::from(provenance_badge(&r.provenance)),
                    source_wire: SharedString::from(r.source_wire),
                    target_wire: SharedString::from(r.target_wire),
                    base_target_wire: SharedString::from(r.base_target_wire.unwrap_or_default()),
                })
                .collect();
            if let Ok(mut guard) = cache.lock() {
                *guard = ui_rows.clone();
            }
            sync_selected_segment_with_rows(ui, &ui_rows);
            apply_filter_to_review_ui(ui, &ui_rows);
            ui.set_review_status(SharedString::from(format!(
                "Loaded {count} segment(s) from {doc_rev_id} (shared SQLite WAL)"
            )));
        }
        Err(e) => {
            if let Ok(mut guard) = cache.lock() {
                guard.clear();
            }
            ui.set_review_rows(ModelRc::new(VecModel::from(Vec::new())));
            ui.set_selected_seg_id(SharedString::default());
            ui.set_selected_seg_source(SharedString::default());
            ui.set_selected_seg_target(SharedString::default());
            ui.set_selected_seg_base(SharedString::default());
            ui.set_selected_seg_badge(SharedString::default());
            ui.set_review_status(SharedString::from(format!("Failed to load revision: {e}")));
        }
    }
}

fn apply_inspect_result(ui: &MainWindow, res: ut_core::UtResult<ut_core::InspectReport>) {
    ui.set_warning_revision(SharedString::default());
    ui.set_warnings(ModelRc::new(VecModel::from(Vec::new())));
    match res {
        Ok(rep) => {
            ui.set_inspect_summary(SharedString::from(format!(
                "Format: {} | Supported: {} | Segments: {} | Parts: {} | Blockers: {} | Warnings: {}",
                rep.format,
                rep.supported,
                rep.translatable_segments,
                rep.parts_inspected,
                rep.blockers.len(),
                rep.warnings.len()
            )));
            let mut rows = Vec::new();
            for w in rep.blockers.iter().chain(rep.warnings.iter()) {
                rows.push(WarningRow {
                    code: SharedString::from(format!("{:?}", w.code)),
                    severity: SharedString::from(format!("{:?}", w.severity)),
                    locator: SharedString::from(
                        w.locator
                            .as_ref()
                            .map(|l| l.display.clone())
                            .unwrap_or_default(),
                    ),
                    message: SharedString::from(w.message.clone()),
                });
            }
            ui.set_warnings(ModelRc::new(VecModel::from(rows)));
        }
        Err(e) => {
            ui.set_inspect_summary(SharedString::from(format!("Inspect failed: {e}")));
        }
    }
}

fn derive_reviewed_export_name(doc_rev_id: &str) -> (String, String) {
    if let Ok(store) = UtStore::open(&default_db_path())
        && let Ok(Some(doc_rev)) = store.get_doc_revision(doc_rev_id)
    {
        let p = Path::new(&doc_rev.source_path);
        let stem = p
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("reviewed-copy");
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .filter(|e| matches!(e.as_str(), "docx" | "pptx" | "xlsx"))
            .unwrap_or_else(|| "docx".into());
        return (format!("{stem}.reviewed.{ext}"), ext);
    }
    ("reviewed-copy.docx".into(), "docx".into())
}

fn register_cancel_token(slot: &Arc<Mutex<Option<CancelToken>>>) -> CancelToken {
    let cancel = CancelToken::new();
    if let Ok(mut guard) = slot.lock() {
        *guard = Some(cancel.clone());
    }
    cancel
}

fn clear_cancel_token(slot: &Arc<Mutex<Option<CancelToken>>>) {
    if let Ok(mut guard) = slot.lock() {
        *guard = None;
    }
}

fn populate_models_ui(ui: &MainWindow) {
    match ModelRegistry::open(ModelRegistry::default_root()) {
        Ok(reg) => match reg.list_packs() {
            Ok(packs) => {
                let n = packs.len();
                let rows: Vec<ModelPackRow> = packs
                    .into_iter()
                    .map(|p| ModelPackRow {
                        pack_id: SharedString::from(p.pack_id),
                        version: SharedString::from(p.version),
                        backend: SharedString::from(p.backend),
                        license: SharedString::from(p.license_spdx),
                        sha_short: SharedString::from(
                            p.files.first().map(|f| f.sha256.short()).unwrap_or("none"),
                        ),
                    })
                    .collect();
                ui.set_model_packs(ModelRc::new(VecModel::from(rows)));
                ui.set_models_status(SharedString::from(format!(
                    "{n} verified local CAS pack(s) in {}",
                    ModelRegistry::default_root().display()
                )));
            }
            Err(e) => ui.set_models_status(SharedString::from(format!("Registry list error: {e}"))),
        },
        Err(e) => ui.set_models_status(SharedString::from(format!("Registry open error: {e}"))),
    }
}

fn format_ms(ms: u64) -> String {
    let total_secs = ms / 1000;
    let mins = total_secs / 60;
    let secs = total_secs % 60;
    let rem = ms % 1000;
    format!("{mins:02}:{secs:02}.{rem:03}")
}

struct HeadlessShotPlatform {
    window: Rc<MinimalSoftwareWindow>,
}

impl slint::platform::Platform for HeadlessShotPlatform {
    fn create_window_adapter(
        &self,
    ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }
}

fn format_first_contact_proof_report() -> String {
    let card = ut_first_contact::run_synthetic_benchmark(40, 10);
    let contam = ut_first_contact::run_contamination_controls();
    let mut report = String::new();
    report.push_str(&format!(
        "First Contact Synthetic Proof ({} seeds, budget={} turns):\n",
        card.seeds_evaluated, card.interaction_budget
    ));
    for p in &card.policies {
        report.push_str(&format!(
            "  {:?}: inbound_heldout={:.1}% | outbound_heldout={:.1}% | wrong_confident={:.2}% | iso_abstain={:.0}% | corr_ok={}\n",
            p.policy,
            p.inbound_heldout_accuracy * 100.0,
            p.outbound_heldout_accuracy * 100.0,
            p.wrong_confident_rate * 100.0,
            p.isomorphism_abstention_rate * 100.0,
            p.correction_recovery_ok
        ));
    }
    report.push_str(&format!(
        "\nRestart + adapter swap invariant: {}\nTone/tap WAV modality verified: {}\n\nHistorical 5-layer contamination controls:\n  no_evidence_acc={:.1}% | bijective_relabel_ok={} | neg_markov_abstain={:.0}% | iso_abstain={:.0}%\n",
        card.restart_and_adapter_swap_invariant,
        card.tone_modality_verified,
        contam.no_evidence_baseline_accuracy * 100.0,
        contam.bijective_relabel_invariance_ok,
        contam.negative_markov_abstention_rate * 100.0,
        contam.isomorphism_abstention_rate * 100.0
    ));
    report
}

fn write_software_screenshot_png(
    sw_window: &MinimalSoftwareWindow,
    out_path: &Path,
    width: usize,
    height: usize,
) -> Result<(), Box<dyn std::error::Error>> {
    slint::platform::update_timers_and_animations();
    sw_window.request_redraw();
    let mut buf = vec![Rgb8Pixel::new(24, 24, 27); width * height];
    sw_window.draw_if_needed(|renderer| {
        renderer.render(&mut buf, width);
    });
    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let file = File::create(out_path)?;
    let w = BufWriter::new(file);
    let mut encoder = png::Encoder::new(w, width as u32, height as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    let mut raw = Vec::with_capacity(buf.len() * 3);
    for px in &buf {
        raw.push(px.r);
        raw.push(px.g);
        raw.push(px.b);
    }
    writer.write_image_data(&raw)?;
    Ok(())
}

fn main() {
    // Support multi-call isolated worker mode directly from the desktop executable too!
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("__worker") {
        let backend = args
            .windows(2)
            .find(|w| w[0] == "--backend")
            .map(|w| w[1].clone())
            .unwrap_or_else(|| "fake".into());
        let expected_sha = args
            .windows(2)
            .find(|w| w[0] == "--expected-sha256")
            .map(|w| w[1].clone());
        let code = ut_worker::run_worker_stdio_loop(&backend, expected_sha);
        std::process::exit(code);
    }

    let render_shot_path = args
        .windows(2)
        .find(|w| w[0] == "--render-screenshot")
        .map(|w| PathBuf::from(&w[1]));

    let headless_window = if render_shot_path.is_some() {
        let sw = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        sw.set_size(PhysicalSize::new(1710, 1140));
        sw.dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 1.5 });
        slint::platform::set_platform(Box::new(HeadlessShotPlatform {
            window: Rc::clone(&sw),
        }))
        .expect("install headless software platform");
        Some(sw)
    } else {
        None
    };

    let ui = MainWindow::new().expect("failed to initialize native Slint window");
    let active_cancel: Arc<Mutex<Option<CancelToken>>> = Arc::new(Mutex::new(None));
    let active_transcript: Arc<Mutex<Option<Transcript>>> = Arc::new(Mutex::new(None));
    let review_cache: Arc<Mutex<Vec<ReviewSegmentRow>>> = Arc::new(Mutex::new(Vec::new()));
    let fc_ontology = ut_first_contact::WorldOntology {
        actions: vec!["give".into(), "take".into(), "open".into(), "close".into()],
        objects: vec!["water".into(), "stone".into(), "door".into(), "food".into()],
    };
    let fc_session: Arc<Mutex<ut_first_contact::SessionBundle>> =
        Arc::new(Mutex::new(ut_first_contact::SessionBundle::new(
            format!("desktop-fc-{}", ut_core::JobId::new()),
            ut_first_contact::ConsentManifest::default(),
        )));

    // Initial populate of installed local CAS models
    populate_models_ui(&ui);

    // Native file chooser (Win32 IFileDialog / macOS NSOpenPanel / Linux XDG Desktop Portal)
    {
        let ui_weak = ui.as_weak();
        ui.on_choose_file(move || {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter(
                    "Translatable Files",
                    &[
                        "docx",
                        "pptx",
                        "xlsx",
                        "md",
                        "html",
                        "htm",
                        "txt",
                        "ftl",
                        "mf2",
                        "arb",
                        "srt",
                        "vtt",
                        "po",
                        "xcstrings",
                        "xml",
                        "wav",
                        "flac",
                        "mp3",
                        "ogg",
                        "m4a",
                        "json",
                        "pdf",
                    ],
                )
                .pick_file()
                && let Some(ui) = ui_weak.upgrade()
            {
                ui.set_selected_file(SharedString::from(path.display().to_string()));
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_choose_glossary(move || {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("Glossary CSV/TSV/TBX", &["csv", "tsv", "tbx", "xml"])
                .pick_file()
                && let Some(ui) = ui_weak.upgrade()
            {
                ui.set_glossary_file(SharedString::from(path.display().to_string()));
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_load_preset_clicked(move || {
            let Some(path) = rfd::FileDialog::new()
                .add_filter("Project Preset JSON", &["json"])
                .pick_file()
            else {
                return;
            };
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            match std::fs::read_to_string(&path)
                .map_err(ut_core::UtError::from)
                .and_then(|raw| {
                    let p: ProjectPreset = serde_json::from_str(&raw)?;
                    p.validate()?;
                    Ok(p)
                }) {
                Ok(preset) => {
                    ui.set_preset_name(SharedString::from(preset.name.clone()));
                    ui.set_project_id(SharedString::from(preset.project_id.clone()));
                    ui.set_source_lang(SharedString::from(preset.source_lang.clone()));
                    ui.set_target_lang(SharedString::from(preset.target_lang.clone()));
                    ui.set_formality(SharedString::from(preset.style.formality.clone()));
                    if let Some(b) = &preset.backend_spec {
                        ui.set_backend_spec(SharedString::from(b.clone()));
                    }
                    ui.set_revise_from_rev(SharedString::default());
                    ui.set_glossary_file(SharedString::default());
                    if preset.inline_glossary.is_some() {
                        ui.set_glossary_file(path.display().to_string().into());
                    } else if let Some(gp) = &preset.glossary_path {
                        let resolved = if Path::new(gp).is_absolute() {
                            PathBuf::from(gp)
                        } else {
                            path.parent().unwrap_or_else(|| Path::new(".")).join(gp)
                        };
                        ui.set_glossary_file(SharedString::from(resolved.display().to_string()));
                    }
                    ui.set_status_line(SharedString::from(format!(
                        "Loaded preset '{}' ({}->{}, formality={})",
                        preset.name, preset.source_lang, preset.target_lang, preset.style.formality
                    )));
                }
                Err(e) => {
                    ui.set_status_line(SharedString::from(format!("Preset load error: {e}")));
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_save_preset_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let project_id = ui.get_project_id().trim().to_string();
            let default_name = format!(
                "{}.ut-preset.json",
                if project_id.is_empty() {
                    "desktop"
                } else {
                    project_id.as_str()
                }
            );
            let Some(save_path) = rfd::FileDialog::new()
                .add_filter("Project Preset JSON", &["json"])
                .set_file_name(&default_name)
                .save_file()
            else {
                return;
            };
            let name = save_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Local Preset")
                .to_string();
            let mut preset = ProjectPreset::new(
                name.clone(),
                if project_id.is_empty() {
                    "desktop".into()
                } else {
                    project_id
                },
                ui.get_source_lang().to_string(),
                ui.get_target_lang().to_string(),
                ui.get_formality().to_string(),
            );
            let backend = ui.get_backend_spec().trim().to_string();
            if !backend.is_empty() {
                preset.backend_spec = Some(backend);
            }
            let gloss = ui.get_glossary_file().trim().to_string();
            if gloss.to_ascii_lowercase().ends_with(".json") {
                let Some(g) = load_glossary_auto(&gloss, &preset.source_lang, &preset.target_lang)
                else {
                    ui.set_status_line(
                        "Can't read the embedded glossary. Choose a glossary or clear it.".into(),
                    );
                    return;
                };
                preset.inline_glossary = Some(g);
            } else if !gloss.is_empty() {
                preset.glossary_path = Some(gloss);
            }
            match preset
                .validate()
                .and_then(|()| Ok(serde_json::to_string_pretty(&preset)?))
                .and_then(|json| Ok(std::fs::write(&save_path, json)?))
            {
                Ok(()) => {
                    ui.set_preset_name(SharedString::from(name));
                    ui.set_status_line(SharedString::from(format!(
                        "Saved portable preset -> {}",
                        save_path.display()
                    )));
                }
                Err(e) => {
                    ui.set_status_line(SharedString::from(format!("Preset save error: {e}")));
                }
            }
        });
    }

    // Inspect locally on background thread (zero worker, zero network, never freezes UI)
    {
        let ui_weak = ui.as_weak();
        ui.on_inspect_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let path = PathBuf::from(ui.get_selected_file().as_str());
            ui.set_is_busy(true);
            ui.set_inspect_summary(SharedString::from("Inspecting file structure locally…"));
            let ui_cb = ui_weak.clone();
            thread::spawn(move || {
                let res = inspect_file(&path, &OoxmlPolicy::default());
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_cb.upgrade() {
                        ui.set_is_busy(false);
                        apply_inspect_result(&ui, res);
                    }
                });
            });
        });
    }

    // Translate file on background OS thread using shared ut-engine + isolated worker
    {
        let ui_weak = ui.as_weak();
        let cancel_slot = Arc::clone(&active_cancel);
        let rev_cache_tx = Arc::clone(&review_cache);
        ui.on_translate_file_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let input_path = PathBuf::from(ui.get_selected_file().as_str());
            let source_lang = ui.get_source_lang().to_string();
            let target_lang = ui.get_target_lang().to_string();
            let formality = ui.get_formality().to_string();
            let backend_spec = ui.get_backend_spec().to_string();
            let glossary_path = ui.get_glossary_file().to_string();
            let project_id = ui.get_project_id().to_string();
            let revise_from_raw = ui.get_revise_from_rev().to_string();
            let mirror_vml = ui.get_mirror_vml_fallback();

            let cancel = CancelToken::new();
            if let Ok(mut guard) = cancel_slot.lock() {
                *guard = Some(cancel.clone());
            }

            ui.set_is_busy(true);
            ui.set_status_line(SharedString::from(format!(
                "Running local worker ({backend_spec})…"
            )));

            let ui_cb = ui_weak.clone();
            let cancel_done = Arc::clone(&cancel_slot);
            let cache_cb = Arc::clone(&rev_cache_tx);
            thread::spawn(move || {
                let glossary = load_glossary_auto(&glossary_path, &source_lang, &target_lang);
                let ooxml_policy = OoxmlPolicy {
                    mirror_vml_fallback: mirror_vml,
                    ..Default::default()
                };
                let revise_from_doc_rev_id = if revise_from_raw.trim().is_empty() {
                    None
                } else {
                    Some(revise_from_raw.trim().to_string())
                };
                let opts = TranslateJobOptions {
                    input_path,
                    output_path: None,
                    source_lang,
                    target_lang: target_lang.clone(),
                    backend_spec,
                    asr_spec: "fake".into(),
                    worker_exe: TranslateJobOptions::default_worker_exe(),
                    project_id: if project_id.trim().is_empty() {
                        "desktop".into()
                    } else {
                        project_id
                    },
                    db_path: None,
                    glossary,
                    style: style_from_ui(&target_lang, &formality),
                    collision: CollisionPolicy::NextAvailable,
                    allow_ffmpeg: false,
                    bilingual_subtitles: false,
                    subtitle_mode: ut_engine::SubtitleMode::PreserveCues,
                    write_receipt_file: true,
                    ooxml_policy,
                    revise_from_doc_rev_id,
                };
                let res = if !glossary_path.is_empty() && opts.glossary.is_none() {
                    Err(ut_core::UtError::Usage("Cannot read the selected glossary. Choose a glossary or clear it.".into()))
                } else { translate_file(&opts, &cancel) };
                if let Ok(mut guard) = cancel_done.lock() {
                    *guard = None;
                }
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = ui_cb.upgrade() else {
                        return;
                    };
                    ui.set_is_busy(false);
                    match res {
                        Ok(receipt) => {
                            let out = receipt.output_path.clone().unwrap_or_default();
                            let rev_id = format!("rev:{}", receipt.job_id);
                            ui.set_last_output_path(SharedString::from(out.clone()));
                            ui.set_review_doc_rev_id(SharedString::from(rev_id.clone()));
                            ui.set_status_line(SharedString::from(format!(
                                "Completed [{}] ({}->{}) in {} ms · Model: {} · ICE={} TM={} · network=denied",
                                receipt.status,
                                receipt.source_lang,
                                receipt.target_lang,
                                receipt.elapsed_ms,
                                receipt.model.model_id,
                                receipt.coverage.reused_ice,
                                receipt.coverage.reused_tm
                            )));
                            ui.set_inspect_summary(SharedString::from(format!(
                                "Saved copy: {out} (Translated {}/{}, ICE={}, TM={}, Skipped {}, Warnings {})",
                                receipt.coverage.translated,
                                receipt.coverage.total_segments,
                                receipt.coverage.reused_ice,
                                receipt.coverage.reused_tm,
                                receipt.coverage.skipped,
                                receipt.warnings.len()
                            )));
                            let rows: Vec<WarningRow> = receipt
                                .warnings
                                .iter()
                                .map(|w| WarningRow {
                                    code: SharedString::from(format!("{:?}", w.code)),
                                    severity: SharedString::from(format!("{:?}", w.severity)),
                                    locator: SharedString::from(
                                        w.locator
                                            .as_ref()
                                            .map(|l| l.display.clone())
                                            .unwrap_or_default(),
                                    ),
                                    message: SharedString::from(w.message.clone()),
                                })
                                .collect();
                            ui.set_warning_revision(SharedString::from(rev_id.clone()));
                            ui.set_warnings(ModelRc::new(VecModel::from(rows)));
                            populate_review_ui(&ui, &rev_id, &cache_cb);
                            ui.invoke_refresh_jobs();
                        }
                        Err(e) => {
                            ui.set_status_line(SharedString::from(format!("Error: {e}")));
                            ui.invoke_refresh_jobs();
                        }
                    }
                });
            });
        });
    }

    // Cancel active job cleanly
    {
        let ui_weak = ui.as_weak();
        let cancel_slot = Arc::clone(&active_cancel);
        ui.on_cancel_clicked(move || {
            if let Ok(guard) = cancel_slot.lock()
                && let Some(tok) = guard.as_ref()
            {
                tok.cancel();
            }
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_status_line(SharedString::from("Cancelling active worker…"));
            }
        });
    }

    // Open output folder natively
    {
        let ui_weak = ui.as_weak();
        ui.on_open_output_folder(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let p = PathBuf::from(ui.get_last_output_path().as_str());
            let dir = p
                .parent()
                .filter(|d| !d.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            #[cfg(windows)]
            {
                let _ = Command::new("explorer").arg(dir).spawn();
            }
            #[cfg(target_os = "macos")]
            {
                let _ = Command::new("open").arg(dir).spawn();
            }
            #[cfg(target_os = "linux")]
            {
                let _ = Command::new("xdg-open").arg(dir).spawn();
            }
        });
    }

    // Jump straight from a File warning locator to that exact segment in the Review tab!
    {
        let ui_weak = ui.as_weak();
        let cache = Arc::clone(&review_cache);
        ui.on_jump_to_warning_locator(move |locator| {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let rev_id = ui.get_warning_revision();
            if !rev_id.is_empty() && !locator.is_empty() {
                ui.set_review_doc_rev_id(rev_id.clone());
                populate_review_ui(&ui, rev_id.as_str(), &cache);
                if let Ok(guard) = cache.lock()
                    && let Some(m) = guard.iter().find(|r| r.locator == locator)
                {
                    ui.set_review_filter_badge(SharedString::from("All"));
                    ui.set_review_filter_query(locator.clone());
                    apply_filter_to_review_ui(&ui, &guard);
                    ui.set_selected_seg_id(m.seg_id.clone());
                    ui.set_selected_seg_source(m.source_wire.clone());
                    ui.set_selected_seg_target(m.target_wire.clone());
                    ui.set_selected_seg_badge(m.badge.clone());
                    ui.set_selected_seg_base(m.base_target_wire.clone());
                    ui.set_active_tab(1);
                    ui.set_status_line(SharedString::from(format!("Reviewing {locator}.")));
                    return;
                }
            }
            ui.set_status_line(SharedString::from(format!(
                "No editable segment at {locator}. Check the original file at this location."
            )));
        });
    }

    // ---- REVIEW TAB CALLBACKS ----
    {
        let ui_weak = ui.as_weak();
        let cache = Arc::clone(&review_cache);
        ui.on_load_latest_revision(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            if let Ok(store) = UtStore::open(&default_db_path())
                && let Ok(revs) = store.list_doc_revisions(1)
                && let Some((rev_id, _, _, _)) = revs.first()
            {
                ui.set_review_doc_rev_id(SharedString::from(rev_id.clone()));
                populate_review_ui(&ui, rev_id, &cache);
            } else {
                ui.set_review_status(SharedString::from(
                    "No stored OOXML document revisions found in SQLite yet.",
                ));
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let cache = Arc::clone(&review_cache);
        ui.on_load_review_revision(move |rev_id| {
            if let Some(ui) = ui_weak.upgrade() {
                populate_review_ui(&ui, rev_id.as_str(), &cache);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let cache = Arc::clone(&review_cache);
        ui.on_apply_review_filter(move || {
            if let Some(ui) = ui_weak.upgrade()
                && let Ok(guard) = cache.lock()
            {
                apply_filter_to_review_ui(&ui, &guard);
            }
        });
    }

    // Wave 2 5,000-row virtualized multilingual BiDi/CJK/Devanagari/Thai stress fixture
    {
        let ui_weak = ui.as_weak();
        let cache = Arc::clone(&review_cache);
        ui.on_load_stress_5000(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let samples = [
                (
                    "[LOCKED · ICE]",
                    "Review <g1>quarterly figures</g1> ($1,250.50)<x2/>.",
                    "Prüfen Sie die <g1>Quartalszahlen</g1> ($1.250,50)<x2/>.",
                ),
                (
                    "[APPROVED]",
                    "Open your local workspace without cloud upload.",
                    "ترجمة المستندات محلياً (RTL BiDi $1,250.50) بدون إنترنت.",
                ),
                (
                    "[FRESH MT]",
                    "All timestamps and silences remain intact.",
                    "すべてのタイムスタンプと無音区間が保持されます（日本語テスト）。",
                ),
                (
                    "[POLISH DIFF]",
                    "Verify every local account before export.",
                    "स्थानीय खाता सत्यापित करें · การตรวจสอบเอกสารออฟไลน์ (Devanagari/Thai)",
                ),
            ];
            let mut rows = Vec::with_capacity(5000);
            for i in 0..5000usize {
                let (badge, src, tgt) = samples[i % samples.len()];
                rows.push(ReviewSegmentRow {
                    seg_id: SharedString::from(format!("stress:{i}")),
                    locator: SharedString::from(format!("slide:{}/p:{}", (i / 10) + 1, i % 10)),
                    badge: SharedString::from(badge),
                    source_wire: SharedString::from(src),
                    target_wire: SharedString::from(tgt),
                    base_target_wire: SharedString::from(if badge == "[POLISH DIFF]" {
                        "Überprüfen Sie jedes lokale Konto vor dem Export."
                    } else {
                        ""
                    }),
                });
            }
            if let Ok(mut guard) = cache.lock() {
                *guard = rows.clone();
            }
            apply_filter_to_review_ui(&ui, &rows);
            ui.set_review_status(SharedString::from(
                "Loaded 5,000 virtualized multilingual rows (Latin, Arabic RTL BiDi, Japanese CJK, Devanagari, Thai, inline tag pills).",
            ));
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_select_review_segment(move |seg_id, src, tgt, badge, base| {
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_selected_seg_id(seg_id);
                ui.set_selected_seg_source(src);
                ui.set_selected_seg_target(tgt);
                ui.set_selected_seg_badge(badge);
                ui.set_selected_seg_base(base);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_step_review_segment(move |delta| {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let model = ui.get_review_rows();
            let count = model.row_count();
            if count == 0 {
                return;
            }
            let cur_id = ui.get_selected_seg_id();
            let cur_idx = (0..count).find(|&i| {
                model
                    .row_data(i)
                    .map(|r| r.seg_id == cur_id)
                    .unwrap_or(false)
            });
            let next_idx = match cur_idx {
                Some(i) if delta < 0 => i.saturating_sub(1),
                Some(i) => (i + 1).min(count - 1),
                None => 0,
            };
            if let Some(r) = model.row_data(next_idx) {
                ui.set_selected_seg_id(r.seg_id);
                ui.set_selected_seg_source(r.source_wire);
                ui.set_selected_seg_target(r.target_wire);
                ui.set_selected_seg_badge(r.badge);
                ui.set_selected_seg_base(r.base_target_wire);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_preview_glossary_impact(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let rev_id = ui.get_review_doc_rev_id().to_string();
            let glossary_path = ui.get_glossary_file().to_string();
            let src_lang = ui.get_source_lang().to_string();
            let tgt_lang = ui.get_target_lang().to_string();
            let formality = ui.get_formality().to_string();
            ui.set_is_busy(true);
            ui.set_review_status(SharedString::from(
                "Computing zero-LLM glossary & formality impact preview…",
            ));
            let ui_cb = ui_weak.clone();
            thread::spawn(move || {
                let glossary = load_glossary_auto(&glossary_path, &src_lang, &tgt_lang);
                let style = style_from_ui(&tgt_lang, &formality);
                let res = if !glossary_path.is_empty() && glossary.is_none() {
                    Err(ut_core::UtError::Usage("Cannot read the selected glossary.".into()))
                } else {preview_revision_impact(
                    &default_db_path(),
                    &rev_id,
                    None,
                    glossary.as_ref(),
                    Some(&style),
                    false,
                )};
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_cb.upgrade() {
                        ui.set_is_busy(false);
                        match res {
                            Ok(rep) => {
                                let g_info = rep
                                    .glossary_diff
                                    .as_ref()
                                    .map(|d| {
                                        format!(
                                            " | Glossary diff: +{} -{} ~{}",
                                            d.added, d.removed, d.modified
                                        )
                                    })
                                    .unwrap_or_default();
                                ui.set_review_status(SharedString::from(format!(
                                    "Impact Preview (0 LLM calls): {}/{} locked, {} would reopen{g_info}",
                                    rep.locked_reused, rep.total_segments, rep.reopened_count
                                )));
                            }
                            Err(e) => ui.set_review_status(SharedString::from(format!(
                                "Impact preview error: {e}"
                            ))),
                        }
                    }
                });
            });
        });
    }

    {
        let ui_weak = ui.as_weak();
        let cache = Arc::clone(&review_cache);
        ui.on_approve_segment_clicked(move |save_for_project| {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let rev_id = ui.get_review_doc_rev_id().to_string();
            let seg_id = ui.get_selected_seg_id().to_string();
            let edited = ui.get_selected_seg_target().to_string();
            match approve_review_segment(
                &default_db_path(),
                &rev_id,
                &seg_id,
                Some(&edited),
                save_for_project,
            ) {
                Ok((_, tm_id)) => {
                    populate_review_ui(&ui, &rev_id, &cache);
                    let message = if tm_id.is_some() {
                        "Approved and saved to this project's translation memory."
                    } else {
                        "Approved for this document only."
                    };
                    ui.set_review_status(message.into());
                }
                Err(e) => {
                    ui.set_review_status(SharedString::from(format!("Approve error: {e}")));
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let cache = Arc::clone(&review_cache);
        let cancel_slot = Arc::clone(&active_cancel);
        ui.on_retry_segment_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let rev_id = ui.get_review_doc_rev_id().to_string();
            let seg_id = ui.get_selected_seg_id().to_string();
            let feedback = ui.get_retry_feedback().trim().to_string();
            let Ok(Some(job)) = UtStore::open(&default_db_path())
                .and_then(|store| store.get_job(rev_id.strip_prefix("rev:").unwrap_or_default()))
            else {
                ui.set_review_status("No saved backend. Select a translated job in Jobs.".into());
                return;
            };
            let backend = job.model_id;
            let cancel = register_cancel_token(&cancel_slot);
            ui.set_is_busy(true);
            let ui_cb = ui_weak.clone();
            let cache_cb = Arc::clone(&cache);
            let cancel_done = Arc::clone(&cancel_slot);
            thread::spawn(move || {
                let fb_opt = if feedback.is_empty() {
                    None
                } else {
                    Some(feedback.as_str())
                };
                let res = retry_review_segment(
                    &default_db_path(),
                    &rev_id,
                    &seg_id,
                    &backend,
                    &TranslateJobOptions::default_worker_exe(),
                    None,
                    fb_opt,
                    &cancel,
                );
                clear_cancel_token(&cancel_done);
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = ui_cb.upgrade() else {
                        return;
                    };
                    ui.set_is_busy(false);
                    match res {
                        Ok((wire, warns)) => {
                            ui.set_selected_seg_target(SharedString::from(wire));
                            ui.set_selected_seg_badge(SharedString::from("[FRESH MT]"));
                            ui.set_review_status(SharedString::from(format!(
                                "Retried single segment '{seg_id}' ({} QA warning(s))",
                                warns.len()
                            )));
                            populate_review_ui(&ui, &rev_id, &cache_cb);
                        }
                        Err(e) => {
                            ui.set_review_status(SharedString::from(format!("Retry failed: {e}")))
                        }
                    }
                });
            });
        });
    }

    {
        let ui_weak = ui.as_weak();
        let cache = Arc::clone(&review_cache);
        let cancel_slot = Arc::clone(&active_cancel);
        ui.on_polish_segment_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let rev_id = ui.get_review_doc_rev_id().to_string();
            let seg_id = ui.get_selected_seg_id().to_string();
            let Ok(Some(job)) = UtStore::open(&default_db_path())
                .and_then(|store| store.get_job(rev_id.strip_prefix("rev:").unwrap_or_default()))
            else {
                ui.set_review_status("No saved backend. Select a translated job in Jobs.".into());
                return;
            };
            let backend = job.model_id;
            let cancel = register_cancel_token(&cancel_slot);
            ui.set_is_busy(true);
            let ui_cb = ui_weak.clone();
            let cache_cb = Arc::clone(&cache);
            let cancel_done = Arc::clone(&cancel_slot);
            thread::spawn(move || {
                let res = polish_review_segment(
                    &default_db_path(),
                    &rev_id,
                    &seg_id,
                    &backend,
                    &TranslateJobOptions::default_worker_exe(),
                    None,
                    &cancel,
                );
                clear_cancel_token(&cancel_done);
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = ui_cb.upgrade() else {
                        return;
                    };
                    ui.set_is_busy(false);
                    match res {
                        Ok((Some(pid), warns)) => {
                            ui.set_review_status(SharedString::from(format!(
                                "PolishedDraft '{pid}' saved (base preserved; {} warning(s))",
                                warns.len()
                            )));
                            populate_review_ui(&ui, &rev_id, &cache_cb);
                        }
                        Ok((None, warns)) => {
                            let summary = warns
                                .iter()
                                .map(|w| w.message.clone())
                                .collect::<Vec<_>>()
                                .join("; ");
                            ui.set_review_status(SharedString::from(format!(
                                "Polish REJECTED by InvariantManifest: {summary}"
                            )));
                        }
                        Err(e) => {
                            ui.set_review_status(SharedString::from(format!("Polish error: {e}")))
                        }
                    }
                });
            });
        });
    }

    {
        let ui_weak = ui.as_weak();
        let cache = Arc::clone(&review_cache);
        ui.on_reject_polish_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let rev_id = ui.get_review_doc_rev_id().to_string();
            let seg_id = ui.get_selected_seg_id().to_string();
            match reject_polish_segment(&default_db_path(), &rev_id, &seg_id) {
                Ok(()) => {
                    ui.set_review_status(SharedString::from(format!(
                        "Reverted '{seg_id}' cleanly back to prior base revision."
                    )));
                    populate_review_ui(&ui, &rev_id, &cache);
                }
                Err(e) => ui.set_review_status(SharedString::from(format!("Revert failed: {e}"))),
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_export_xliff_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let rev_id = ui.get_review_doc_rev_id().to_string();
            if let Some(save_path) = rfd::FileDialog::new()
                .add_filter("OASIS XLIFF 2.2", &["xlf", "xliff"])
                .set_file_name("reviewed.xlf")
                .save_file()
            {
                match export_review_xliff(&default_db_path(), &rev_id)
                    .and_then(|xml| Ok(std::fs::write(&save_path, xml)?))
                {
                    Ok(()) => ui.set_review_status(SharedString::from(format!(
                        "Exported XLIFF 2.2 -> {}",
                        save_path.display()
                    ))),
                    Err(e) => {
                        ui.set_review_status(SharedString::from(format!("XLIFF export error: {e}")))
                    }
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_export_clean_copy_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let rev_id = ui.get_review_doc_rev_id().to_string();
            let (default_name, ext) = derive_reviewed_export_name(&rev_id);
            if let Some(save_path) = rfd::FileDialog::new()
                .add_filter("Office Document", &[ext.as_str(), "docx", "pptx", "xlsx"])
                .set_file_name(&default_name)
                .save_file()
            {
                ui.set_is_busy(true);
                ui.set_review_status(SharedString::from(
                    "Re-emitting clean reviewed document (0 LLM calls)…",
                ));
                let ui_cb = ui_weak.clone();
                thread::spawn(move || {
                    let res = export_reviewed_document(
                        &default_db_path(),
                        &rev_id,
                        &save_path,
                        CollisionPolicy::NextAvailable,
                    );
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = ui_cb.upgrade() {
                            ui.set_is_busy(false);
                            match res {
                                Ok(written) => {
                                    ui.set_last_output_path(SharedString::from(
                                        written.display().to_string(),
                                    ));
                                    ui.set_review_status(SharedString::from(format!(
                                        "Exported reviewed clean copy (0 LLM calls) -> {}",
                                        written.display()
                                    )));
                                }
                                Err(e) => ui.set_review_status(SharedString::from(format!(
                                    "Export error: {e}"
                                ))),
                            }
                        }
                    });
                });
            }
        });
    }

    // ---- AUDIO & SUBTITLES TAB CALLBACKS ----
    {
        let ui_weak = ui.as_weak();
        ui.on_choose_audio_file(move || {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter(
                    "Audio/Media",
                    &["wav", "flac", "mp3", "m4a", "ogg", "mp4", "mkv"],
                )
                .pick_file()
                && let Some(ui) = ui_weak.upgrade()
            {
                ui.set_audio_file(SharedString::from(path.display().to_string()));
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let tr_slot = Arc::clone(&active_transcript);
        ui.on_transcribe_audio_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let audio_path = PathBuf::from(ui.get_audio_file().as_str());
            let src_lang = ui.get_source_lang().to_string();
            let asr_spec = ui.get_audio_asr_spec().trim().to_string();
            let asr_spec = if asr_spec.is_empty() {
                "fake".to_string()
            } else {
                asr_spec
            };
            let allow_ff = ui.get_audio_allow_ffmpeg();
            ui.set_is_busy(true);
            ui.set_audio_status(SharedString::from(format!(
                "Transcribing audio locally ({asr_spec})…"
            )));
            let ui_cb = ui_weak.clone();
            let tr_done = Arc::clone(&tr_slot);
            thread::spawn(move || {
                let tmp_json = std::env::temp_dir().join(format!(
                    "ut-desktop-tr-{}.ut-transcript.json",
                    ut_core::JobId::new()
                ));
                let res =
                    transcribe_audio_file(&audio_path, &tmp_json, &src_lang, &asr_spec, allow_ff);
                let _ = std::fs::remove_file(&tmp_json);
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = ui_cb.upgrade() else {
                        return;
                    };
                    ui.set_is_busy(false);
                    match res {
                        Ok((tr, _)) => {
                            let formatted = format_transcript_text(&tr);
                            let dur = tr.duration_ms;
                            let warn_cnt = tr.warnings.len();
                            if let Ok(mut guard) = tr_done.lock() {
                                *guard = Some(tr);
                            }
                            ui.set_audio_transcript_text(SharedString::from(formatted));
                            ui.set_audio_status(SharedString::from(format!(
                                "Transcribed {dur} ms ({warn_cnt} warning(s)). Edit text above before translating."
                            )));
                        }
                        Err(e) => ui.set_audio_status(SharedString::from(format!("Transcribe error: {e}"))),
                    }
                });
            });
        });
    }

    {
        let ui_weak = ui.as_weak();
        let tr_slot = Arc::clone(&active_transcript);
        ui.on_save_transcript_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let maybe_tr = tr_slot.lock().ok().and_then(|g| g.clone());
            let Some(mut tr) = maybe_tr else {
                ui.set_audio_status(SharedString::from(
                    "Transcribe or load a transcript first before saving.",
                ));
                return;
            };
            apply_transcript_edits(&mut tr, ui.get_audio_transcript_text().as_str());
            if let Ok(mut guard) = tr_slot.lock() {
                *guard = Some(tr.clone());
            }
            if let Some(save_path) = rfd::FileDialog::new()
                .add_filter("Universal Translator Transcript JSON", &["json"])
                .set_file_name("transcript.ut-transcript.json")
                .save_file()
            {
                match serde_json::to_string_pretty(&tr)
                    .map_err(ut_core::UtError::from)
                    .and_then(|json| Ok(std::fs::write(&save_path, json)?))
                {
                    Ok(()) => ui.set_audio_status(SharedString::from(format!(
                        "Saved editable transcript -> {}",
                        save_path.display()
                    ))),
                    Err(e) => ui.set_audio_status(SharedString::from(format!(
                        "Transcript save error: {e}"
                    ))),
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let tr_slot = Arc::clone(&active_transcript);
        ui.on_load_transcript_clicked(move || {
            let Some(path) = rfd::FileDialog::new()
                .add_filter("Universal Translator Transcript JSON", &["json"])
                .pick_file()
            else {
                return;
            };
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            match std::fs::read_to_string(&path)
                .map_err(ut_core::UtError::from)
                .and_then(|raw| Ok(serde_json::from_str::<Transcript>(&raw)?))
            {
                Ok(tr) => {
                    let formatted = format_transcript_text(&tr);
                    let dur = tr.duration_ms;
                    if let Ok(mut guard) = tr_slot.lock() {
                        *guard = Some(tr);
                    }
                    ui.set_audio_transcript_text(SharedString::from(formatted));
                    ui.set_audio_status(SharedString::from(format!(
                        "Loaded transcript ({dur} ms) from {}",
                        path.display()
                    )));
                }
                Err(e) => {
                    ui.set_audio_status(SharedString::from(format!("Transcript load error: {e}")))
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let tr_slot = Arc::clone(&active_transcript);
        let cancel_slot = Arc::clone(&active_cancel);
        ui.on_translate_audio_subtitles_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let Some(save_path) = rfd::FileDialog::new()
                .add_filter("Subtitles", &["vtt", "srt"])
                .set_file_name("subtitles.vtt")
                .save_file()
            else {
                return;
            };
            let edited_text = ui.get_audio_transcript_text().to_string();
            let src_lang = ui.get_source_lang().to_string();
            let tgt_lang = ui.get_target_lang().to_string();
            let formality = ui.get_formality().to_string();
            let glossary_path = ui.get_glossary_file().to_string();
            let project_id = ui.get_project_id().to_string();
            let backend = ui.get_backend_spec().to_string();
            let asr_spec = ui.get_audio_asr_spec().trim().to_string();
            let asr_spec = if asr_spec.is_empty() {
                "fake".to_string()
            } else {
                asr_spec
            };
            let bilingual = ui.get_audio_bilingual();
            let subtitle_mode = if ui.get_audio_subtitle_mode().as_str() == "resegment-turns" {
                SubtitleMode::ResegmentTurns
            } else {
                SubtitleMode::PreserveCues
            };
            let maybe_tr = tr_slot.lock().ok().and_then(|g| g.clone());
            let Some(mut tr) = maybe_tr else {
                ui.set_audio_status(SharedString::from("Transcribe or load a transcript first."));
                return;
            };

            // Apply any user edits from the editable transcript text box back onto speech units!
            apply_transcript_edits(&mut tr, &edited_text);

            let cancel = register_cancel_token(&cancel_slot);
            ui.set_is_busy(true);
            let ui_cb = ui_weak.clone();
            let cancel_done = Arc::clone(&cancel_slot);
            thread::spawn(move || {
                let glossary = load_glossary_auto(&glossary_path, &src_lang, &tgt_lang);
                let tmp_tr = std::env::temp_dir().join(format!(
                    "ut-desktop-ed-{}.ut-transcript.json",
                    ut_core::JobId::new()
                ));
                let res = serde_json::to_string_pretty(&tr)
                    .map_err(ut_core::UtError::from)
                    .and_then(|json| Ok(std::fs::write(&tmp_tr, json)?))
                    .and_then(|()| {
                        if !glossary_path.is_empty() && glossary.is_none() {
                            return Err(ut_core::UtError::Usage(
                                "Cannot read the selected glossary.".into(),
                            ));
                        }
                        let opts = TranslateJobOptions {
                            input_path: tmp_tr.clone(),
                            output_path: Some(save_path),
                            source_lang: src_lang,
                            target_lang: tgt_lang.clone(),
                            backend_spec: backend,
                            asr_spec,
                            worker_exe: TranslateJobOptions::default_worker_exe(),
                            project_id: if project_id.trim().is_empty() {
                                "desktop".into()
                            } else {
                                project_id
                            },
                            db_path: None,
                            glossary,
                            style: style_from_ui(&tgt_lang, &formality),
                            collision: CollisionPolicy::NextAvailable,
                            allow_ffmpeg: false,
                            bilingual_subtitles: bilingual,
                            subtitle_mode,
                            write_receipt_file: false,
                            ooxml_policy: OoxmlPolicy::default(),
                            revise_from_doc_rev_id: None,
                        };
                        translate_file(&opts, &cancel)
                    });
                let _ = std::fs::remove_file(&tmp_tr);
                clear_cancel_token(&cancel_done);
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = ui_cb.upgrade() else {
                        return;
                    };
                    ui.set_is_busy(false);
                    match res {
                        Ok(receipt) => ui.set_audio_status(SharedString::from(format!(
                            "Exported subtitles -> {} ({} warning(s))",
                            receipt.output_path.unwrap_or_default(),
                            receipt.warnings.len()
                        ))),
                        Err(e) => ui.set_audio_status(SharedString::from(format!(
                            "Subtitle export error: {e}"
                        ))),
                    }
                });
            });
        });
    }

    // ---- QUICK TEXT TAB ----
    {
        let ui_weak = ui.as_weak();
        ui.on_swap_quick_langs(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let old_src = ui.get_source_lang().to_string();
            let old_tgt = ui.get_target_lang().to_string();
            let next_tgt = if old_src == "auto" {
                let report = ut_core::identify_text(ui.get_quick_source().as_str());
                let Ok(lang) = report.source() else {
                    ui.set_quick_status(report.action.into());
                    return;
                };
                lang.to_owned()
            } else {
                old_src
            };
            ui.set_source_lang(SharedString::from(old_tgt));
            ui.set_target_lang(SharedString::from(next_tgt));
            let old_txt_tgt = ui.get_quick_target();
            if !old_txt_tgt.is_empty() {
                let old_txt_src = ui.get_quick_source();
                ui.set_quick_source(old_txt_tgt);
                ui.set_quick_target(old_txt_src);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_export_quick_text(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let content = ui.get_quick_target().to_string();
            if content.is_empty() {
                return;
            }
            if let Some(save_path) = rfd::FileDialog::new()
                .add_filter("Plain Text / Markdown", &["txt", "md"])
                .set_file_name("translation.txt")
                .save_file()
            {
                match std::fs::write(&save_path, content) {
                    Ok(()) => ui.set_quick_status(SharedString::from(format!(
                        "Exported translation -> {}",
                        save_path.display()
                    ))),
                    Err(e) => ui.set_quick_status(SharedString::from(format!("Export error: {e}"))),
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_detect_quick_lang(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let message = match ut_engine::identify_route(
                ut_core::identify_text(ui.get_quick_source().as_str()),
                "auto",
                Some(ui.get_target_lang().as_str()),
                ui.get_backend_spec().as_str(),
            ) {
                Ok(r) => {
                    let spans = r
                        .spans
                        .iter()
                        .take(8)
                        .map(|s| format!("{} {}..{}", s.script, s.start, s.end))
                        .collect::<Vec<_>>()
                        .join(", ");
                    format!(
                        "{} {} {} {}",
                        r.candidates.join(" / "),
                        r.evidence,
                        r.action,
                        if r.spans.len() > 1 {
                            format!("UTF-8 bytes: {spans}")
                        } else {
                            String::new()
                        }
                    )
                }
                Err(e) => e.to_string(),
            };
            ui.set_quick_status(message.into());
        });
    }

    let quick_session = Arc::new(Mutex::new(QuickSession::default()));
    let idle_timer = slint::Timer::default();
    {
        let session = Arc::clone(&quick_session);
        idle_timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_secs(5),
            move || {
                if let Ok(mut session) = session.try_lock() {
                    session.expire();
                }
            },
        );
    }
    {
        let ui_weak = ui.as_weak();
        let cancel_slot = Arc::clone(&active_cancel);
        ui.on_translate_text_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let src = ui.get_quick_source().to_string();
            let src_lang = ui.get_source_lang().to_string();
            let tgt_lang = ui.get_target_lang().to_string();
            let formality = ui.get_formality().to_string();
            let backend = ui.get_backend_spec().to_string();
            let gloss_path = ui.get_glossary_file().to_string();
            if ui.get_is_busy() || src.trim().is_empty() {
                return;
            }
            let project = ui.get_project_id().to_string();
            let session = Arc::clone(&quick_session);
            let cancel = register_cancel_token(&cancel_slot);
            ui.set_quick_status("Working locally. The previous result stays visible.".into());
            ui.set_is_busy(true);
            let ui_cb = ui_weak.clone();
            let cancel_done = Arc::clone(&cancel_slot);
            thread::spawn(move || {
                let glossary = load_glossary_auto(&gloss_path, &src_lang, &tgt_lang);
                let style = style_from_ui(&tgt_lang, &formality);
                let res = if !gloss_path.is_empty() && glossary.is_none() {
                    Err(ut_core::UtError::Usage(
                        "Cannot read the selected glossary. Check the file in Files.".into(),
                    ))
                } else {
                    session
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner())
                        .translate(
                            &project,
                            &src,
                            &src_lang,
                            &tgt_lang,
                            &backend,
                            &TranslateJobOptions::default_worker_exe(),
                            glossary.as_ref(),
                            &style,
                            &cancel,
                        )
                };
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = ui_cb.upgrade() else {
                        return;
                    };
                    clear_cancel_token(&cancel_done);
                    ui.set_is_busy(false);
                    if cancel.is_cancelled()
                        || ui.get_quick_source().as_str() != src
                        || ui.get_source_lang().as_str() != src_lang
                        || ui.get_target_lang().as_str() != tgt_lang
                        || ui.get_formality().as_str() != formality
                        || ui.get_backend_spec().as_str() != backend
                        || ui.get_project_id().as_str() != project
                        || ui.get_glossary_file().as_str() != gloss_path
                    {
                        ui.set_quick_status(
                            "Canceled or input changed. Previous result kept.".into(),
                        );
                        return;
                    }
                    match res {
                        Ok(ut_engine::QuickResult {
                            translation: tx,
                            warnings: warns,
                            model,
                            timing,
                        }) => {
                            ui.set_quick_target(SharedString::from(tx));
                            ui.set_quick_result_label(
                                format!(
                                    "{} · {} to {}",
                                    if backend == "fake" || backend.starts_with("fake:") {
                                        "Demo result"
                                    } else {
                                        "Translation"
                                    },
                                    src_lang,
                                    tgt_lang
                                )
                                .into(),
                            );
                            ui.set_quick_status(SharedString::from(format!(
                                "{} ms · {} · {} QA warning(s)",
                                timing.total_ms,
                                model.model_id,
                                warns.len()
                            )));
                            let warn_summary = if warns.is_empty() {
                                String::new()
                            } else {
                                warns
                                    .iter()
                                    .map(|w| format!("[{:?}] {}", w.code, w.message))
                                    .collect::<Vec<_>>()
                                    .join(" | ")
                            };
                            ui.set_quick_warnings_summary(SharedString::from(warn_summary));
                        }
                        Err(e) => {
                            ui.set_quick_status(SharedString::from(format!("Error: {e}")));
                            ui.set_quick_warnings_summary(SharedString::default());
                        }
                    }
                });
            });
        });
    }

    // ---- SHARED SQLITE WAL JOBS QUEUE TAB ----
    {
        let ui_weak = ui.as_weak();
        let cache = Arc::clone(&review_cache);
        ui.on_purge_project_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let proj = ui.get_project_id().trim().to_string();
            if proj.is_empty() {
                return;
            }
            if !confirm_removal(format!("Delete all local jobs, revisions, and translation memory for project '{proj}'?")) {
                return;
            }
            match UtStore::open(&default_db_path()).and_then(|mut s| s.purge_project(&proj)) {
                Ok(()) => {
                    if let Ok(mut guard) = cache.lock() {
                        guard.clear();
                    }
                    ui.set_review_rows(ModelRc::new(VecModel::from(Vec::new())));
                    ui.set_selected_seg_id(SharedString::default());
                    ui.set_selected_seg_base(SharedString::default());
                    ui.set_selected_seg_source(SharedString::default());
                    ui.set_selected_seg_target(SharedString::default());
                    ui.set_selected_seg_badge(SharedString::default());
                    ui.set_review_doc_rev_id(SharedString::default());
                    ui.set_warning_revision(SharedString::default());
                    ui.invoke_refresh_jobs();
                    ui.set_status_line(SharedString::from(format!(
                        "Purged all local jobs, revisions, FTS rows, and TM entries for project '{proj}'."
                    )));
                }
                Err(e) => {
                    ui.set_status_line(SharedString::from(format!("Purge failed: {e}")));
                }
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_refresh_jobs(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            if let Ok(store) = UtStore::open(&default_db_path())
                && let Ok(jobs) = store.list_jobs(50)
            {
                let rows: Vec<JobRow> = jobs
                    .into_iter()
                    .map(|j| JobRow {
                        job_id: SharedString::from(j.job_id.0),
                        state: SharedString::from(j.state),
                        source: SharedString::from(j.source_path),
                        langs: SharedString::from(format!("{}->{}", j.source_lang, j.target_lang)),
                        model: SharedString::from(j.model_id),
                    })
                    .collect();
                ui.set_jobs(ModelRc::new(VecModel::from(rows)));
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let cache = Arc::clone(&review_cache);
        ui.on_open_job_review(move |job_id| {
            if let Some(ui) = ui_weak.upgrade() {
                let rev_id = format!("rev:{job_id}");
                ui.set_review_doc_rev_id(SharedString::from(rev_id.clone()));
                populate_review_ui(&ui, &rev_id, &cache);
                ui.set_active_tab(1);
                ui.set_status_line(SharedString::from(format!(
                    "Loaded {rev_id} into Review tab."
                )));
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let cancel_slot = Arc::clone(&active_cancel);
        ui.on_resume_job_clicked(move |job_id| {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let jid = job_id.to_string();
            let cancel = register_cancel_token(&cancel_slot);
            ui.set_is_busy(true);
            let ui_cb = ui_weak.clone();
            let cancel_done = Arc::clone(&cancel_slot);
            thread::spawn(move || {
                let res = resume_job(
                    &jid,
                    &default_db_path(),
                    &TranslateJobOptions::default_worker_exe(),
                    None,
                    None,
                    CollisionPolicy::NextAvailable,
                    &cancel,
                );
                clear_cancel_token(&cancel_done);
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = ui_cb.upgrade() else {
                        return;
                    };
                    ui.set_is_busy(false);
                    match res {
                        Ok(r) => {
                            ui.set_status_line(SharedString::from(format!(
                                "Resumed job {} -> {}",
                                r.job_id,
                                r.output_path.unwrap_or_default()
                            )));
                            ui.invoke_refresh_jobs();
                        }
                        Err(e) => {
                            ui.set_status_line(SharedString::from(format!("Resume failed: {e}")));
                            ui.invoke_refresh_jobs();
                        }
                    }
                });
            });
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_retry_save_clicked(move |job_id| {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let result = retry_save_job(
                job_id.as_str(),
                &default_db_path(),
                CollisionPolicy::NextAvailable,
            );
            ui.invoke_refresh_jobs();
            match result {
                Ok(p) => ui.set_status_line(SharedString::from(format!(
                    "Committed staged file -> {}",
                    p.display()
                ))),
                Err(e) => ui.set_status_line(SharedString::from(format!("Retry save error: {e}"))),
            }
        });
    }

    // ---- MODELS & PRIVACY CAS REGISTRY TAB ----
    {
        let ui_weak = ui.as_weak();
        ui.on_refresh_models(move || {
            if let Some(ui) = ui_weak.upgrade() {
                populate_models_ui(&ui);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_import_local_model_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let pack_id = ui.get_import_pack_id().to_string();
            let pairs = ui
                .get_import_pairs()
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>();
            if pairs.is_empty() {
                ui.set_models_status(
                    "Enter the language pairs declared by this pack, such as en-de.".into(),
                );
                return;
            }
            let Some(file) = rfd::FileDialog::new()
                .add_filter("Local Model Weights", &["gguf"])
                .pick_file()
            else {
                return;
            };
            ui.set_is_busy(true);
            ui.set_models_status(SharedString::from(
                "Hashing & importing local model into CAS…",
            ));
            let ui_cb = ui_weak.clone();
            thread::spawn(move || {
                let res = ModelRegistry::open(ModelRegistry::default_root()).and_then(|reg| {
                    reg.import_local_file(
                        if pack_id.trim().is_empty() {
                            "local-gguf"
                        } else {
                            pack_id.trim()
                        },
                        "1.0.0",
                        "llama_gguf",
                        "NOASSERTION",
                        pairs,
                        0,
                        &file,
                    )
                });
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = ui_cb.upgrade() else {
                        return;
                    };
                    ui.set_is_busy(false);
                    match res {
                        Ok(m) => {
                            populate_models_ui(&ui);
                            ui.set_models_status(SharedString::from(format!(
                                "Imported '{}' (sha256:{}) locally with zero network activity.",
                                m.pack_id,
                                m.files[0].sha256.short()
                            )));
                        }
                        Err(e) => {
                            ui.set_models_status(SharedString::from(format!("Import error: {e}")))
                        }
                    }
                });
            });
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_verify_models_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            ui.set_is_busy(true);
            ui.set_models_status(SharedString::from(
                "Verifying SHA-256 digests of all local CAS model blobs…",
            ));
            let ui_cb = ui_weak.clone();
            thread::spawn(move || {
                let res = ModelRegistry::open(ModelRegistry::default_root())
                    .and_then(|reg| reg.verify_all());
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_cb.upgrade() {
                        ui.set_is_busy(false);
                        match res {
                            Ok(reports) => {
                                let ok_cnt = reports.iter().filter(|r| r.verified).count();
                                let bad_cnt = reports.len() - ok_cnt;
                                ui.set_models_status(SharedString::from(format!(
                                    "SHA-256 verification complete: {ok_cnt} verified, {bad_cnt} tampered/missing."
                                )));
                            }
                            Err(e) => {
                                ui.set_models_status(SharedString::from(format!(
                                    "Verify error: {e}"
                                )));
                            }
                        }
                    }
                });
            });
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_run_doctor_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            ui.set_is_busy(true);
            ui.set_doctor_output(SharedString::from(
                "Inspecting local CPU/RAM, SQLite WAL path, local runtimes, and CAS model packs…",
            ));
            let ui_cb = ui_weak.clone();
            thread::spawn(move || {
                let res = run_doctor(false);
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_cb.upgrade() {
                        ui.set_is_busy(false);
                        match res {
                            Ok(rep) => {
                                ui.set_doctor_output(SharedString::from(format_doctor_report(
                                    &rep,
                                )));
                                ui.set_models_status(SharedString::from(format!(
                                    "Device Doctor complete: {} ({:.1} GiB RAM, {} threads)",
                                    rep.recommended_tier, rep.total_ram_gib, rep.cpu_threads
                                )));
                            }
                            Err(e) => {
                                ui.set_doctor_output(SharedString::from(format!(
                                    "Doctor error: {e}"
                                )));
                            }
                        }
                    }
                });
            });
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_use_model_pack(move |pack_id| {
            if let Some(ui) = ui_weak.upgrade() {
                let spec = format!("pack:{pack_id}");
                ui.set_backend_spec(SharedString::from(spec.clone()));
                ui.set_models_status(SharedString::from(format!(
                    "Selected active backend '{spec}'."
                )));
                ui.set_status_line(SharedString::from(format!("Active backend set to {spec}")));
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_remove_model_pack(move |pack_id| {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            if !confirm_removal(format!("Remove all versions of local model pack '{pack_id}' and its unused weights?")) {
                return;
            }
            match ModelRegistry::open(ModelRegistry::default_root())
                .and_then(|reg| reg.remove_pack(pack_id.as_str()))
            {
                Ok(gced) => {
                    populate_models_ui(&ui);
                    ui.set_models_status(SharedString::from(format!(
                        "Removed pack '{pack_id}' and garbage-collected {gced} unreferenced blob(s)."
                    )));
                }
                Err(e) => ui.set_models_status(SharedString::from(format!("Remove error: {e}"))),
            }
        });
    }

    // ---- FIRST CONTACT TAB (Interactive BOED/EIG Workbench + 40-Seed Proof) ----
    {
        let ui_weak = ui.as_weak();
        let sess = Arc::clone(&fc_session);
        ui.on_fc_new_session(move || {
            if let Ok(mut guard) = sess.lock() {
                *guard = ut_first_contact::SessionBundle::new(
                    format!("desktop-fc-{}", ut_core::JobId::new()),
                    ut_first_contact::ConsentManifest::default(),
                );
            }
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_fc_output(SharedString::from(
                    "Started a fresh local First Contact SessionBundle (actions: give,take,open,close | objects: water,stone,door,food).",
                ));
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let sess = Arc::clone(&fc_session);
        let onto = fc_ontology.clone();
        ui.on_fc_propose_next(move || {
            use ut_first_contact::{ExactBoedAdapter, InferenceAdapter};
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            if let Ok(mut guard) = sess.lock() {
                let adapter = ExactBoedAdapter::default();
                let st = adapter.infer(&guard, &onto);
                let prop = adapter.propose_next_experiment(&guard, &onto);
                guard.inference_snapshot = Some(st);
                if let Some(p) = prop {
                    ui.set_fc_action(SharedString::from(p.action.clone()));
                    ui.set_fc_object(SharedString::from(p.object.clone()));
                    ui.set_fc_output(SharedString::from(format!(
                        "Highest-EIG Next Experiment: action='{}' object='{}' (EIG = {:.3} bits)\nRationale: {}\nEvents recorded: {}",
                        p.action,
                        p.object,
                        p.expected_information_gain,
                        p.rationale,
                        guard.events.len()
                    )));
                } else {
                    ui.set_fc_output(SharedString::from(
                        "Posterior uniquely resolved — no further experiment needed!",
                    ));
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let sess = Arc::clone(&fc_session);
        let onto = fc_ontology.clone();
        ui.on_fc_observe_event(move || {
            use ut_first_contact::{
                Direction, ExactBoedAdapter, ExchangeEvent, GroundedContext, InferenceAdapter,
                PartnerFeedback, Provenance, SignalAnchor,
            };
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let tokens: Vec<String> = ui
                .get_fc_signal()
                .split_whitespace()
                .map(ToString::to_string)
                .collect();
            let act = ui.get_fc_action().trim().to_string();
            let obj = ui.get_fc_object().trim().to_string();
            if tokens.is_empty() || act.is_empty() || obj.is_empty() {
                ui.set_fc_output(SharedString::from("Enter signal tokens, action, and object first."));
                return;
            }
            if let Ok(mut guard) = sess.lock() {
                let ev = ExchangeEvent {
                    event_id: 0,
                    direction: Direction::SharedDemo,
                    signal: SignalAnchor::Glyphs { tokens: tokens.clone() },
                    segmentation_source: Provenance::HumanManual,
                    world_context: GroundedContext {
                        candidate_actions: onto.actions.clone(),
                        candidate_objects: onto.objects.clone(),
                        demonstrated_pair: Some((act.clone(), obj.clone())),
                        task_succeeded: Some(true),
                    },
                    partner_feedback: Some(PartnerFeedback::Accepted),
                    superseded_by: None,
                };
                let eid = guard.push_event(ev);
                let adapter = ExactBoedAdapter::default();
                let state = adapter.infer(&guard, &onto);
                let n_hyp = state.hypotheses.len();
                let n_abs = state.equivalence_classes.len();
                guard.inference_snapshot = Some(state);
                ui.set_fc_output(SharedString::from(format!(
                    "Recorded event #{eid}: [{}] <-> ({act}:{obj})\nActive hypotheses: {n_hyp} | Abstention equivalence classes: {n_abs}",
                    tokens.join(" ")
                )));
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let sess = Arc::clone(&fc_session);
        let onto = fc_ontology.clone();
        ui.on_fc_interpret_signal(move || {
            use ut_first_contact::{ExactBoedAdapter, InferenceAdapter, PredictionOutcome};
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let tokens: Vec<String> = ui
                .get_fc_signal()
                .split_whitespace()
                .map(ToString::to_string)
                .collect();
            if let Ok(guard) = sess.lock() {
                let adapter = ExactBoedAdapter::default();
                let outcome = adapter.interpret_inbound(&guard, &onto, &tokens);
                let msg = match outcome {
                    PredictionOutcome::Confident {
                        prediction,
                        posterior,
                    } => format!(
                        "CONFIDENT INTERPRETATION for [{}]: {prediction} (posterior = {:.1}%)",
                        tokens.join(" "),
                        posterior * 100.0
                    ),
                    PredictionOutcome::Abstain { equivalence_class } => format!(
                        "FORMAL ABSTENTION for [{}] ({:?})\nCompeting interpretations: {:?}\nCombined posterior: {:.1}%",
                        tokens.join(" "),
                        equivalence_class.reason,
                        equivalence_class.competing_interpretations,
                        equivalence_class.combined_posterior * 100.0
                    ),
                };
                ui.set_fc_output(SharedString::from(msg));
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let sess = Arc::clone(&fc_session);
        ui.on_fc_export_cldf(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            if let Some(dir) = rfd::FileDialog::new().pick_folder()
                && let Ok(guard) = sess.lock()
            {
                let (csv, meta) = guard.export_cldf_examples_csv();
                let res = save_new_file(&dir.join("examples.csv"), csv.as_bytes())
                    .and_then(|_| save_new_file(&dir.join("cldf-metadata.json"), meta.as_bytes()));
                match res {
                    Ok(_) => ui.set_fc_output(SharedString::from(format!(
                        "Exported CLDF package (examples.csv + cldf-metadata.json) -> {}",
                        dir.display()
                    ))),
                    Err(e) => {
                        ui.set_fc_output(SharedString::from(format!("CLDF export error: {e}")))
                    }
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let sess = Arc::clone(&fc_session);
        ui.on_fc_export_elan(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            if let Some(file) = rfd::FileDialog::new()
                .add_filter("ELAN 3.0 XML", &["eaf"])
                .set_file_name("first-contact.eaf")
                .save_file()
                && let Ok(guard) = sess.lock()
            {
                let eaf = guard.export_elan_eaf();
                match std::fs::write(&file, eaf) {
                    Ok(()) => ui.set_fc_output(SharedString::from(format!(
                        "Exported ELAN 3.0 XML -> {}",
                        file.display()
                    ))),
                    Err(e) => {
                        ui.set_fc_output(SharedString::from(format!("ELAN export error: {e}")))
                    }
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_run_first_contact_proof(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            ui.set_is_busy(true);
            let ui_cb = ui_weak.clone();
            thread::spawn(move || {
                let report = format_first_contact_proof_report();
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = ui_cb.upgrade() else {
                        return;
                    };
                    ui.set_is_busy(false);
                    ui.set_fc_output(SharedString::from(report));
                });
            });
        });
    }

    // Standard startup CLI flags: `--tab <name>`, `--open <file>`, `--rev <doc_rev_id>`, `--backend <spec>`, `--fc-proof`
    let arg_val = |flag: &str| -> Option<String> {
        args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
    };
    if let Some(backend) = arg_val("--backend") {
        ui.set_backend_spec(SharedString::from(backend));
    }
    if let Some(tab) = arg_val("--tab") {
        let idx = match tab.to_ascii_lowercase().as_str() {
            "files" => 0,
            "review" => 1,
            "audio" => 2,
            "text" | "quick-text" => 3,
            "jobs" => 4,
            "models" => 5,
            "first-contact" | "fc" => 6,
            "about" => 7,
            _ => 0,
        };
        ui.set_active_tab(idx);
    }
    if let Some(open_path) = arg_val("--open") {
        if arg_val("--tab").is_none() {
            ui.set_active_tab(0);
        }
        let p = PathBuf::from(&open_path);
        ui.set_selected_file(SharedString::from(open_path));
        if headless_window.is_some() {
            apply_inspect_result(&ui, inspect_file(&p, &OoxmlPolicy::default()));
        } else {
            ui.invoke_inspect_clicked();
        }
    }
    if let Some(rev_id) = arg_val("--rev") {
        if arg_val("--tab").is_none() {
            ui.set_active_tab(1);
        }
        ui.set_review_doc_rev_id(SharedString::from(rev_id.clone()));
        populate_review_ui(&ui, &rev_id, &review_cache);
        if let Ok(guard) = review_cache.lock()
            && let Some(chosen) = guard
                .iter()
                .find(|r| r.source_wire.contains("<g1>"))
                .or_else(|| guard.first())
        {
            ui.set_selected_seg_id(chosen.seg_id.clone());
            ui.set_selected_seg_source(chosen.source_wire.clone());
            ui.set_selected_seg_target(chosen.target_wire.clone());
            ui.set_selected_seg_badge(chosen.badge.clone());
            ui.set_selected_seg_base(chosen.base_target_wire.clone());
        }
    }
    if args.iter().any(|a| a == "--doctor") {
        if headless_window.is_some() {
            if let Ok(rep) = run_doctor(false) {
                ui.set_doctor_output(SharedString::from(format_doctor_report(&rep)));
            }
        } else {
            ui.invoke_run_doctor_clicked();
        }
    }
    if args.iter().any(|a| a == "--fc-proof") {
        if headless_window.is_some() {
            ui.set_fc_output(SharedString::from(format_first_contact_proof_report()));
        } else {
            ui.invoke_run_first_contact_proof();
        }
    }
    ui.invoke_refresh_jobs();
    populate_models_ui(&ui);

    if let (Some(sw), Some(out_png)) = (headless_window, render_shot_path) {
        ui.show().expect("show headless window");
        write_software_screenshot_png(&sw, &out_png, 1710, 1140)
            .expect("render headless screenshot PNG");
        return;
    }

    ui.run().expect("failed to run native desktop event loop");
}
