#![cfg_attr(windows, windows_subsystem = "windows")]

mod assistant;
mod captions;
mod composer;
mod discover;
mod encounter;
mod interpret;
#[cfg(windows)]
mod launch;
mod media;
mod page;
mod patterns;
mod preferences;
mod recent;
mod review;
mod selection;
mod startup_model;
mod strip;
mod transcript;
mod voice;
use preferences::language;
use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use transcript::apply_transcript_edits;

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::{Model, ModelRc, PhysicalSize, Rgb8Pixel, SharedString, VecModel};
use ut_audio::Transcript;
use ut_core::{CancelToken, CollisionPolicy, Glossary, ProjectPreset, StyleProfile};
use ut_engine::{
    DeviceDoctorReport, QuickSession, ReviewRow, SubtitleMode, TranslateJobOptions,
    approve_visible_segment, default_db_path, export_review_xliff, export_reviewed_copy,
    inspect_file, load_review_rows, polish_review_segment, preview_revision_impact,
    reject_polish_segment, resume_job, retry_review_segment, retry_save_job, run_doctor,
    translate_file,
};
use ut_ooxml::OoxmlPolicy;
use ut_registry::ModelRegistry;
use ut_store::{SegmentProvenance, UtStore};

slint::include_modules!();

#[cfg(test)]
mod a11y;
mod agent;

fn build_purge_preview_dialog(
    db_path: &Path,
    project_id: &str,
) -> ut_core::UtResult<(ut_store::ProjectPurgePreview, String)> {
    let trimmed = project_id.trim();
    if trimmed.is_empty() {
        return Err(ut_core::UtError::Usage(
            "Select or enter a project ID before previewing project deletion.".into(),
        ));
    }
    let canon_db = ut_store::validate_purge_db_path(db_path)?;
    let store = UtStore::open(&canon_db)?;
    let preview = store.preview_project_purge(trimmed, &canon_db)?;
    if !preview.exists {
        return Err(ut_core::UtError::SecurityRefusal {
            code: "PURGE_PROJECT_NOT_FOUND".into(),
            message: format!(
                "No database records found for project '{}' in '{}'.",
                preview.project_id, preview.db_path
            ),
        });
    }
    let job_list = if preview.job_ids.is_empty() {
        "none".to_string()
    } else {
        preview.job_ids.join(", ")
    };
    let dialog = format!(
        "Irreversibly delete SQLite database records for project '{project}'?\n\n\
         Database: {db}\n\
         Project ID: {project}\n\
         Will remove:\n\
           - projects: {projects}\n\
           - jobs: {jobs} (IDs: {job_list})\n\
           - doc_revisions: {doc_revs}\n\
           - segments: {segments}\n\
           - glossaries: {glossaries}\n\
           - tm_stores: {tm_stores}\n\
           - tm_entries: {tm_entries}\n\
           - qa_suppressions: {qa_suppressions}\n\
           - tkg_entities: {tkg_entities}\n\
           - tkg_edges: {tkg_edges}\n\n\
         Will retain untouched:\n\
           - other_projects: {other_projects}\n\
           - other_jobs: {other_jobs}\n\
           - other_doc_revisions: {other_doc_revs}\n\
           - other_tm_entries: {other_tm_entries}\n\
           - original input/output documents outside the database: retained ({files_retained})\n\n\
         Consequences: {consequences}\n\
         Undo & retention: {undo}\n\
         Scope fingerprint: {fp}",
        project = preview.project_id,
        db = preview.db_path,
        projects = preview.remove.projects,
        jobs = preview.remove.jobs,
        doc_revs = preview.remove.doc_revisions,
        segments = preview.remove.segments,
        glossaries = preview.remove.glossaries,
        tm_stores = preview.remove.tm_stores,
        tm_entries = preview.remove.tm_entries,
        qa_suppressions = preview.remove.qa_suppressions,
        tkg_entities = preview.remove.tkg_entities,
        tkg_edges = preview.remove.tkg_edges,
        other_projects = preview.retained.other_projects,
        other_jobs = preview.retained.other_jobs,
        other_doc_revs = preview.retained.other_doc_revisions,
        other_tm_entries = preview.retained.other_tm_entries,
        files_retained = preview.retained.original_source_files_retained,
        consequences = preview.consequences,
        undo = preview.undo_and_retention,
        fp = preview.scope_fingerprint,
    );
    Ok((preview, dialog))
}

fn execute_guarded_purge(
    db_path: &Path,
    current_project_id: &str,
    preview: &ut_store::ProjectPurgePreview,
) -> ut_core::UtResult<ut_store::ProjectPurgePreview> {
    let selected = current_project_id.trim();
    if selected != preview.project_id {
        return Err(ut_core::UtError::SecurityRefusal {
            code: "PURGE_PROJECT_CHANGED".into(),
            message: format!(
                "Selected project changed from '{}' to '{}' after preview; deletion aborted with zero rows removed.",
                preview.project_id, selected
            ),
        });
    }
    let canon_db = ut_store::validate_purge_db_path(db_path)?;
    if canon_db.display().to_string() != preview.db_path {
        return Err(ut_core::UtError::SecurityRefusal {
            code: "PURGE_CONFIRMATION_MISMATCH".into(),
            message: format!(
                "Target database path changed from '{}' to '{}' after preview; deletion aborted.",
                preview.db_path,
                canon_db.display()
            ),
        });
    }
    let mut store = UtStore::open(&canon_db)?;
    store.purge_project_if_fingerprint(&preview.project_id, &canon_db, &preview.scope_fingerprint)
}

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
    let result = ut_store::commit_staged_file(&staged.staged_path, path, CollisionPolicy::Fail);
    if result.is_err() {
        let _ = std::fs::remove_file(&staged.staged_path);
    }
    result
}

fn provenance_badge(p: &SegmentProvenance) -> &'static str {
    match p {
        SegmentProvenance::LockedIce => "Exact match",
        SegmentProvenance::HumanApproved => "Approved",
        SegmentProvenance::HumanEdited => "Edited",
        SegmentProvenance::PolishedDraft => "Polished",
        SegmentProvenance::FuzzyRepaired => "Similar match",
        SegmentProvenance::ImportedExternal => "Imported",
        SegmentProvenance::FreshMt => "Translated",
        SegmentProvenance::Untranslated => "Untranslated",
    }
}

fn load_glossary_auto(path: &str, src_lang: &str, tgt_lang: &str) -> Option<Glossary> {
    use std::io::Read;
    if path.is_empty() {
        return None;
    }
    const MAX_GLOSSARY_BYTES: u64 = 4 * 1024 * 1024;
    let file = File::open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_GLOSSARY_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_GLOSSARY_BYTES {
        return None;
    }
    let raw = String::from_utf8(bytes).ok()?;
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
            let badge_ok = badge == "All"
                || r.badge.as_str() == badge
                || (badge == "Warnings" && !r.warning.is_empty())
                || (badge == "Drafts" && ui.invoke_has_draft(r.seg_id.clone()));
            let query_ok = q.is_empty()
                || r.preview.to_lowercase().contains(&q)
                || r.source_wire.to_lowercase().contains(&q)
                || r.target_wire.to_lowercase().contains(&q)
                || r.place.to_lowercase().contains(&q)
                || r.warning.to_lowercase().contains(&q)
                || r.locator.to_lowercase().contains(&q);
            badge_ok && query_ok
        })
        .cloned()
        .collect();
    let shown = filtered.len();
    if let Some(current) = filtered
        .iter()
        .find(|r| r.seg_id == ui.get_selected_seg_id())
    {
        review::select_with_context(ui, current, all_rows);
    } else {
        review::select_with_context(ui, &filtered.first().cloned().unwrap_or_default(), all_rows);
    }
    ui.set_review_rows(ModelRc::new(VecModel::from(filtered)));
    ui.set_review_status(SharedString::from(format!(
        "{shown} of {} passages",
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

/// Apply a finished quick-translate result, preserving the last usable output on worker error.
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_quick_translate_result(
    ui: &MainWindow,
    src: &str,
    selected: &str,
    src_lang: &str,
    tgt_lang: &str,
    backend: &str,
    elapsed_ms: u128,
    queue_ms: u128,
    res: ut_core::UtResult<ut_engine::QuickResult>,
) {
    match res {
        Ok(ut_engine::QuickResult {
            translation: tx,
            warnings: warns,
            model,
            timing,
        }) => {
            recent::remember(ui, src, &tx, src_lang, tgt_lang);
            ui.set_quick_target(SharedString::from(tx));
            let from = if src_lang == "auto" {
                let assessment = ut_core::identify_text(src);
                assessment
                    .source()
                    .map(language)
                    .unwrap_or("Original")
                    .to_owned()
            } else {
                language(src_lang).to_owned()
            };
            let demo = backend == "fake" || backend.starts_with("fake:");
            let heading = if demo { "Demo · " } else { "" };
            let passage = if selected.is_empty() {
                ""
            } else {
                " selection"
            };
            ui.set_quick_result_label(
                format!("{heading}{from}{passage} to {}", language(tgt_lang)).into(),
            );
            ui.set_quick_status(if demo {
                "Demo complete".into()
            } else {
                format!("Translated in {:.2} s", elapsed_ms as f64 / 1000.0).into()
            });
            ui.set_quick_details(SharedString::from(format!(
                "{elapsed_ms} ms total   /   {queue_ms} ms queued   /   {} ms to start   /   {} ms computing   /   {}   /   {} warnings",
                timing.startup_ms,
                timing.compute_ms,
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
            // Warnings still belong to the previous visible result.
        }
    }
}

/// One short translation with the settings of the Translate view. The view
/// and the selection strip both go through this call and the shared session.
#[allow(clippy::too_many_arguments)]
fn quick_translate(
    session: &Mutex<QuickSession>,
    project: &str,
    text: &str,
    src_lang: &str,
    tgt_lang: &str,
    backend: &str,
    formality: &str,
    gloss_path: &str,
    cancel: &CancelToken,
) -> ut_core::UtResult<ut_engine::QuickResult> {
    quick_translate_with_notes(
        session,
        project,
        text,
        src_lang,
        tgt_lang,
        backend,
        formality,
        gloss_path,
        None,
        &[],
        cancel,
    )
}

#[allow(clippy::too_many_arguments)]
fn quick_translate_with_notes(
    session: &Mutex<QuickSession>,
    project: &str,
    text: &str,
    src_lang: &str,
    tgt_lang: &str,
    backend: &str,
    formality: &str,
    gloss_path: &str,
    extra_glossary: Option<&Glossary>,
    translator_notes: &[String],
    cancel: &CancelToken,
) -> ut_core::UtResult<ut_engine::QuickResult> {
    let mut glossary = load_glossary_auto(gloss_path, src_lang, tgt_lang);
    let style = style_from_ui(tgt_lang, formality);
    if !gloss_path.is_empty() && glossary.is_none() {
        return Err(ut_core::UtError::Usage(
            "Cannot read the selected glossary. Check the file in Files.".into(),
        ));
    }
    if let Some(extra) = extra_glossary {
        if let Some(base) = glossary.as_mut() {
            base.concepts.extend(extra.concepts.iter().cloned());
        } else {
            glossary = Some(extra.clone());
        }
    }
    session
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .translate_with_notes(
            project,
            text,
            src_lang,
            tgt_lang,
            backend,
            &TranslateJobOptions::default_worker_exe(),
            glossary.as_ref(),
            &style,
            translator_notes,
            cancel,
        )
}

fn format_doctor_report(rep: &DeviceDoctorReport) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "{}/{} · {} threads · {:.1} GiB installed · {}\n{}\nProject database   {} ({})\n",
        rep.os,
        rep.arch,
        rep.cpu_threads,
        rep.total_ram_gib,
        rep.available_ram_bytes.map_or_else(
            || "Free memory unknown".to_string(),
            |n| format!("{:.1} GiB available", n as f64 / 1073741824.0)
        ),
        rep.recommended_tier,
        rep.db_path,
        if rep.db_writable {
            "writable"
        } else {
            "read only"
        }
    ));
    out.push_str("Local models\n");
    for m in &rep.specialist_models {
        if let Some(size) = m.file_bytes {
            out.push_str(&format!(
                "  {} · {:.2} GiB · {}\n",
                m.backend,
                size as f64 / 1073741824.0,
                m.advice
            ));
        }
    }
    out.push_str(if rep.recording_models_found {
        "  Parakeet and Silero files found\n"
    } else {
        "  To transcribe recordings, set up Parakeet and Silero or choose Whisper.cpp.\n"
    });
    out.push_str("Translation tools\n");
    for rt in &rep.runtimes {
        out.push_str(&format!(
            "  {:16} {:<13} {} ({})\n",
            rt.name,
            if rt.available {
                "Available"
            } else {
                "Unavailable"
            },
            rt.path_or_endpoint.as_deref().unwrap_or("-"),
            rt.detail
        ));
    }
    if !rep.ollama_local_models.is_empty() {
        out.push_str(&format!(
            "Installed Ollama models  {}\n",
            rep.ollama_local_models.join(", ")
        ));
    }
    out.push_str(&format!(
        "Audio   {}\nFFmpeg   {}\nSupported formats   {}\nWorker isolation   out-of-process ({}, {})\n",
        rep.tier1_audio_codecs.join(", "),
        if rep.tier2_ffmpeg_available {
            "Available"
        } else {
            "Unavailable"
        },
        rep.builtin_formats.join(", "),
        rep.worker_sandbox.parent_death_bound,
        rep.worker_sandbox.kernel_network_sandbox
    ));
    out
}

fn populate_review_ui(
    ui: &MainWindow,
    doc_rev_id: &str,
    cache: &Arc<Mutex<Vec<ReviewSegmentRow>>>,
) {
    populate_review_ui_at(ui, &default_db_path(), doc_rev_id, cache);
}

/// Load review segments from `db` into `ui` and `cache`, preserving nearby sentence context.
pub(crate) fn populate_review_ui_at(
    ui: &MainWindow,
    db: &Path,
    doc_rev_id: &str,
    cache: &Arc<Mutex<Vec<ReviewSegmentRow>>>,
) {
    match load_review_rows(db, doc_rev_id) {
        Ok(rows) => {
            let warnings = review::describe_at(ui, Some(db), doc_rev_id);
            if ui.get_loaded_review().as_str() != doc_rev_id {
                ui.set_loaded_review(doc_rev_id.into());
                ui.set_review_filter_query(SharedString::default());
                ui.set_review_filter_badge("All".into());
            }
            let ui_rows: Vec<ReviewSegmentRow> = rows
                .into_iter()
                .enumerate()
                .map(|(index, r): (usize, ReviewRow)| ReviewSegmentRow {
                    place: review::place(&r.locator_display, index),
                    preview: r.source_plain.into(),
                    warning: warnings
                        .get(&r.locator_display)
                        .cloned()
                        .unwrap_or_default()
                        .into(),
                    active_id: r.active_rev_id.unwrap_or_default().into(),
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
            if let Some(r) = ui_rows
                .iter()
                .find(|r| r.seg_id == ui.get_selected_seg_id())
            {
                review::select_with_context(ui, r, &ui_rows);
            }
            apply_filter_to_review_ui(ui, &ui_rows);
        }
        Err(e) => {
            if let Ok(mut guard) = cache.lock() {
                guard.clear();
            }
            ui.set_review_rows(ModelRc::new(VecModel::from(Vec::new())));
            ui.set_review_doc_rev_id(SharedString::default());
            ui.set_review_title(SharedString::default());
            ui.set_review_detail(SharedString::default());
            review::select_with_context(ui, &ReviewSegmentRow::default(), &[]);
            ui.set_review_status(SharedString::from(format!("Failed to load revision: {e}")));
        }
    }
}

/// Approve the currently selected review segment against `db`, either for this document or project TM.
pub(crate) fn approve_review_segment_at(
    ui: &MainWindow,
    db: &Path,
    cache: &Arc<Mutex<Vec<ReviewSegmentRow>>>,
    save_for_project: bool,
) {
    let rev_id = ui.get_review_doc_rev_id().to_string();
    let seg_id = ui.get_selected_seg_id().to_string();
    let edited = ui.get_selected_seg_target().to_string();
    match approve_visible_segment(
        db,
        &rev_id,
        &seg_id,
        Some(&edited),
        save_for_project,
        Some(ui.get_selected_version().as_str()),
    ) {
        Ok((_, tm_id)) => {
            ui.invoke_draft_action("discard".into(), SharedString::default());
            populate_review_ui_at(ui, db, &rev_id, cache);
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
    if ui.get_agent_privacy_ephemeral() {
        ui.set_model_packs(ModelRc::new(VecModel::from(Vec::new())));
        ui.set_models_status(SharedString::from(
            "Paranoid zero-logging mode: local registry disabled.",
        ));
        return;
    }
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
                    "{n} installed local pack(s) in {}",
                    ModelRegistry::default_root().display()
                )));
            }
            Err(e) => ui.set_models_status(SharedString::from(format!("Registry list error: {e}"))),
        },
        Err(e) => ui.set_models_status(SharedString::from(format!("Registry open error: {e}"))),
    }
}

type UiEvent = Box<dyn FnOnce() + Send>;
struct ShotProxy(mpsc::Sender<UiEvent>);

impl slint::platform::EventLoopProxy for ShotProxy {
    fn quit_event_loop(&self) -> Result<(), slint::EventLoopError> {
        Ok(())
    }
    fn invoke_from_event_loop(&self, event: UiEvent) -> Result<(), slint::EventLoopError> {
        self.0
            .send(event)
            .map_err(|_| slint::EventLoopError::EventLoopTerminated)
    }
}

struct HeadlessShotPlatform {
    window: Rc<MinimalSoftwareWindow>,
    events: mpsc::Sender<UiEvent>,
}

impl slint::platform::Platform for HeadlessShotPlatform {
    fn new_event_loop_proxy(&self) -> Option<Box<dyn slint::platform::EventLoopProxy>> {
        Some(Box::new(ShotProxy(self.events.clone())))
    }

    fn create_window_adapter(
        &self,
    ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }
}

fn format_first_contact_proof_report() -> String {
    let card = ut_first_contact::run_synthetic_benchmark(40, 10);
    let contam = ut_first_contact::run_contamination_controls();
    format!(
        "{}\n\nChecks without reliable evidence\nCorrect without examples {:.1}% · Relabeled symbols {}\nSkipped unrelated signals {:.0}% · Skipped ambiguous signals {:.0}%",
        card.summary(),
        contam.no_evidence_baseline_accuracy * 100.0,
        if contam.bijective_relabel_invariance_ok {
            "passed"
        } else {
            "failed"
        },
        contam.negative_markov_abstention_rate * 100.0,
        contam.isomorphism_abstention_rate * 100.0
    )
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
    let file = File::create_new(out_path)?;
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

fn render_error(message: &str) -> ! {
    eprintln!("{message}");
    std::process::exit(2)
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

    // Test entry for reading a selection. It prints a report and opens no window.
    if let Some(code) = selection::command_line(&args) {
        std::process::exit(code);
    }

    #[cfg(windows)]
    launch::configure(&args);
    // Draw the selection strip to a file. It opens no window.
    if let Some(code) = strip::render_command(&args) {
        std::process::exit(code);
    }
    let render_shot_path = args
        .windows(2)
        .find(|w| w[0] == "--render-screenshot")
        .map(|w| PathBuf::from(&w[1]));

    if render_shot_path.as_ref().is_some_and(|p| p.exists()) {
        render_error("Choose a new screenshot filename");
    }
    let (events, inbox) = mpsc::channel();
    let headless_window = if render_shot_path.is_some() {
        let sw = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        sw.set_size(PhysicalSize::new(1710, 1140));
        sw.dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 1.5 });
        slint::platform::set_platform(Box::new(HeadlessShotPlatform {
            window: Rc::clone(&sw),
            events,
        }))
        .expect("install headless software platform");
        Some(sw)
    } else {
        // Linux desktops identify a window by this ID. Slint needs its platform first.
        #[cfg(target_os = "linux")]
        {
            slint::BackendSelector::new()
                .select()
                .expect("failed to initialize native Slint window");
            slint::set_xdg_app_id("universal-translator").expect("set the application ID");
        }
        None
    };

    let ephemeral = args.iter().any(|a| a == "--ephemeral");
    let ui = MainWindow::new().expect("failed to initialize native Slint window");
    ui.set_agent_privacy_ephemeral(ephemeral);
    preferences::install(
        &ui,
        args.windows(2)
            .find(|pair| pair[0] == "--theme")
            .map(|pair| pair[1].as_str()),
        ephemeral,
    );
    discover::install(&ui);
    patterns::install(&ui);
    review::install(&ui);
    selection::install(&ui);
    ui.set_app_version(env!("CARGO_PKG_VERSION").into());
    ui.set_sample_text("Hi Maya,\n\nOur train leaves at 09:30 from platform 4. Please bring the tickets and a jacket.\n\nIf it rains, we can meet inside the station instead.".into());
    let active_cancel: Arc<Mutex<Option<CancelToken>>> = Arc::new(Mutex::new(None));
    let review_cache: Arc<Mutex<Vec<ReviewSegmentRow>>> = Arc::new(Mutex::new(Vec::new()));
    encounter::install(&ui);
    media::install(&ui, Arc::clone(&active_cancel));
    // Initial populate of installed local CAS models (skipped in ephemeral mode)
    if !ephemeral {
        populate_models_ui(&ui);
    }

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
                        preset.name,
                        language(&preset.source_lang),
                        language(&preset.target_lang),
                        preset.style.formality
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
            if ephemeral {
                ui.set_status_line(SharedString::from(
                    "Paranoid zero-logging mode disables saved document translation jobs.",
                ));
                return;
            }
            let input_path = PathBuf::from(ui.get_selected_file().as_str());
            if ut_engine::is_recording(&input_path) {
                ui.invoke_open_recording(ui.get_selected_file());
                ui.set_track_mode(false);
                ui.set_active_tab(2);
                return;
            }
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
                "Translating {}…",input_path.file_name().unwrap_or_default().to_string_lossy()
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
                    concurrency: 1,
                    format_mode: None,
                    catalog_context: None,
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
                                "{} · {} passages · {} warnings · {:.1} s",
                                if out.is_empty() {"No copy saved"} else if receipt.status=="partial" {"Saved a partial copy"} else {"Saved a translated copy"},
                                receipt.coverage.total_segments,
                                receipt.warnings.len(),
                                receipt.elapsed_ms as f64 / 1000.0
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
    let req_seq = composer::RequestSeq::default();
    let detect_seq = composer::RequestSeq::default();
    {
        let ui_weak = ui.as_weak();
        let cancel_slot = Arc::clone(&active_cancel);
        let req_seq_cancel = req_seq.clone();
        ui.on_cancel_clicked(move || {
            req_seq_cancel.advance();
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
                    review::select_with_context(&ui, m, &guard);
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
            if ephemeral {
                ui.set_review_status(SharedString::from(
                    "Paranoid zero-logging mode: saved revisions are disabled.",
                ));
                return;
            }
            if let Ok(store) = UtStore::open(&default_db_path())
                && let Ok(revs) = store.list_doc_revisions(1)
                && let Some((rev_id, _, _, _)) = revs.first()
            {
                ui.set_review_doc_rev_id(SharedString::from(rev_id.clone()));
                populate_review_ui(&ui, rev_id, &cache);
            } else {
                ui.set_review_status(SharedString::from(
                    "Translate a document in Files to start reviewing it.",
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
            ui.set_review_doc_rev_id(SharedString::default());
            ui.set_loaded_review(SharedString::default());
            ui.set_review_title("Sample passages".into());
            ui.set_review_detail(SharedString::default());
            let samples = [
                (
                    "Exact match",
                    "Review <g1>quarterly figures</g1> ($1,250.50)<x2/>.",
                    "Prüfen Sie die <g1>Quartalszahlen</g1> ($1.250,50)<x2/>.",
                ),
                (
                    "Approved",
                    "Open your local workspace without cloud upload.",
                    "ترجمة المستندات محلياً (RTL BiDi $1,250.50) بدون إنترنت.",
                ),
                (
                    "Translated",
                    "All timestamps and silences remain intact.",
                    "すべてのタイムスタンプと無音区間が保持されます（日本語テスト）。",
                ),
                (
                    "Polished",
                    "Verify every local account before export.",
                    "स्थानीय खाता सत्यापित करें · การตรวจสอบเอกสารออฟไลน์ (Devanagari/Thai)",
                ),
            ];
            let mut rows = Vec::with_capacity(5000);
            for i in 0..5000usize {
                let (badge, src, tgt) = samples[i % samples.len()];
                rows.push(ReviewSegmentRow {
                    place: format!("Sample {}", i + 1).into(),
                    preview: src.into(),
                    active_id: SharedString::default(),
                    warning: SharedString::default(),
                    seg_id: SharedString::from(format!("stress:{i}")),
                    locator: SharedString::from(format!("slide:{}/p:{}", (i / 10) + 1, i % 10)),
                    badge: SharedString::from(badge),
                    source_wire: SharedString::from(src),
                    target_wire: SharedString::from(tgt),
                    base_target_wire: SharedString::from(if badge == "Polished" {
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
                "Showing 5,000 sample passages. Choose Latest to return to your last document.",
            ));
        });
    }

    {
        let ui_weak = ui.as_weak();
        let cache = Arc::clone(&review_cache);
        ui.on_select_review_segment(move |row| {
            if let Some(ui) = ui_weak.upgrade() {
                if let Ok(guard) = cache.lock() {
                    review::select_with_context(&ui, &row, &guard);
                } else {
                    review::select(&ui, &row);
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let cache = Arc::clone(&review_cache);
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
                if let Ok(guard) = cache.lock() {
                    review::select_with_context(&ui, &r, &guard);
                } else {
                    review::select(&ui, &r);
                }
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
                "Checking zero-LLM glossary & formality impact…",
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
                                    "Impact check (0 LLM calls): {}/{} locked, {} would reopen{g_info}",
                                    rep.locked_reused, rep.total_segments, rep.reopened_count
                                )));
                            }
                            Err(e) => ui.set_review_status(SharedString::from(format!(
                                "Impact check error: {e}"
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
            if let Some(ui) = ui_weak.upgrade() {
                approve_review_segment_at(&ui, &default_db_path(), &cache, save_for_project);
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
                    if ui.get_review_doc_rev_id().as_str() != rev_id {
                        return;
                    }
                    match res {
                        Ok((_wire, warns)) => {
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
                    if ui.get_review_doc_rev_id().as_str()!=rev_id {return;}
                    match res {
                        Ok((Some(pid), warns)) => {
                            ui.set_review_status(SharedString::from(format!(
                                "Saved draft {pid} with {} warnings. Undo polish restores the original.",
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
                                "The revision failed a check. {summary}"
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
                    let res = export_reviewed_copy(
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
                                    ui.set_last_output_path(written.output_path.display().to_string().into());
                                    let label=match written.status {
                                        "partial"=>"Partial copy",
                                        "completed_with_warnings"=>"Copy saved with warnings",
                                        _=>"Saved reviewed copy"
                                    };
                                    let message=format!("{label}   ·   {} skipped, {} inaccessible, {} missing, {} warnings   ·   {}",written.skipped,written.inaccessible,written.missing,written.warnings.len(),written.output_path.display());
                                    ui.set_review_status(message.clone().into());
                                    ui.set_status_line(message.into());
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

    let voice_session = Rc::new(voice::Session::default());
    if ut_engine::speech::available() {
        ui.set_audio_recognizer("Parakeet".into());
    }
    let quick_session = Arc::new(Mutex::new(QuickSession::default()));
    captions::install(
        &ui,
        active_cancel.clone(),
        quick_session.clone(),
        voice_session.clone(),
    );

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
                .set_file_name(if ui.get_task_mode() == "Comedy" {
                    "script.txt"
                } else {
                    "translation.txt"
                })
                .save_file()
            {
                match std::fs::write(&save_path, content) {
                    Ok(()) => {
                        if ui.get_task_mode() == "Comedy" {
                            ui.set_comedy_dirty(false);
                        }
                        ui.set_quick_status(SharedString::from(format!(
                            "Saved text to {}",
                            save_path.display()
                        )));
                    }
                    Err(e) => ui.set_quick_status(SharedString::from(format!("Export error: {e}"))),
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let detect_seq_cb = detect_seq.clone();
        ui.on_detect_quick_lang(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let seq = detect_seq_cb.advance();
            let input = ui.get_quick_source().to_string();
            let source_lang = ui.get_source_lang().to_string();
            let target_lang = ui.get_target_lang().to_string();
            let backend = ui.get_backend_spec().to_string();
            let outcome = ut_engine::identify_route(
                ut_core::identify_text(&input),
                &source_lang,
                Some(&target_lang),
                &backend,
            );
            composer::apply_guarded_detect_outcome(
                &ui,
                &detect_seq_cb,
                seq,
                &input,
                &source_lang,
                &target_lang,
                outcome,
            );
        });
    }

    composer::install(
        &ui,
        active_cancel.clone(),
        quick_session.clone(),
        voice_session.clone(),
        headless_window.is_none(),
        req_seq.clone(),
        detect_seq.clone(),
    );
    interpret::wire(
        &ui,
        active_cancel.clone(),
        quick_session.clone(),
        voice_session.clone(),
    );
    agent::install_with_ephemeral(
        &ui,
        Arc::clone(&active_cancel),
        headless_window.is_none(),
        ephemeral,
    );
    // The global shortcut and its small window. See docs/shortcut-strip.md.
    let _shortcut = strip::install(
        &ui,
        &args,
        Arc::clone(&quick_session),
        Arc::clone(&active_cancel),
        headless_window.is_none(),
    );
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
        let req_seq_tx = req_seq.clone();
        let detect_seq_tx = detect_seq.clone();
        ui.on_translate_text_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let started = std::time::Instant::now();
            let whole = ui.get_quick_source().to_string();
            let selected = ui.get_span_text().to_string();
            let src = if selected.is_empty() {
                whole.clone()
            } else {
                selected.clone()
            };
            let previous = ui.get_quick_target().to_string();
            let queue = std::time::Instant::now();
            let src_lang = ui.get_source_lang().to_string();
            let tgt_lang = ui.get_target_lang().to_string();
            let formality = ui.get_formality().to_string();
            let backend = ui.get_backend_spec().to_string();
            let gloss_path = ui.get_glossary_file().to_string();
            if ui.get_is_busy() || src.trim().is_empty() {
                return;
            }
            if src_lang == "auto" && ut_core::identify_text(&src).source().is_err() {
                if selected.is_empty() {
                    ui.invoke_detect_quick_lang();
                } else {
                    ui.set_quick_status("Choose the source language for this passage.".into());
                }
                return;
            }
            detect_seq_tx.advance();
            let seq = req_seq_tx.advance();
            let req_seq_done = req_seq_tx.clone();
            let project = ui.get_project_id().to_string();
            let session = Arc::clone(&quick_session);
            let cancel = register_cancel_token(&cancel_slot);
            ui.set_quick_details("".into());
            ui.set_quick_status("Translating…".into());
            ui.set_is_busy(true);
            let ui_cb = ui_weak.clone();
            let cancel_done = Arc::clone(&cancel_slot);
            thread::spawn(move || {
                let queue_ms = queue.elapsed().as_millis();
                let res = quick_translate(
                    &session,
                    &project,
                    &src,
                    &src_lang,
                    &tgt_lang,
                    &backend,
                    &formality,
                    &gloss_path,
                    &cancel,
                );
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = ui_cb.upgrade() else {
                        return;
                    };
                    clear_cancel_token(&cancel_done);
                    composer::apply_guarded_translate_outcome(
                        &ui,
                        &req_seq_done,
                        seq,
                        &cancel,
                        &whole,
                        &selected,
                        &previous,
                        &src_lang,
                        &tgt_lang,
                        &formality,
                        &backend,
                        &project,
                        &gloss_path,
                        started.elapsed().as_millis(),
                        queue_ms,
                        res,
                    );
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
            if proj.is_empty() || ephemeral {
                return;
            }
            let db_path = default_db_path();
            let (preview, description) = match build_purge_preview_dialog(&db_path, &proj) {
                Ok(pair) => pair,
                Err(e) => {
                    ui.set_status_line(SharedString::from(format!("Purge preview failed: {e}")));
                    return;
                }
            };
            if !confirm_removal(description) {
                ui.set_status_line(SharedString::from(format!(
                    "Cancelled deletion for project '{proj}'; all database records retained."
                )));
                return;
            }
            let current_proj = ui.get_project_id().trim().to_string();
            match execute_guarded_purge(&db_path, &current_proj, &preview) {
                Ok(purged) => {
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
                    ui.set_loaded_review(SharedString::default());
                    ui.set_review_title(SharedString::default());
                    ui.set_review_detail(SharedString::default());
                    ui.invoke_draft_action("clear".into(), SharedString::default());
                    review::select(&ui, &ReviewSegmentRow::default());
                    ui.set_warning_revision(SharedString::default());
                    ui.invoke_refresh_jobs();
                    ui.set_status_line(SharedString::from(format!(
                        "Deleted database records for project '{}' ({} job(s)); original files and {} other project(s) retained.",
                        purged.project_id, purged.remove.jobs, purged.retained.other_projects
                    )));
                }
                Err(e) => {
                    ui.invoke_refresh_jobs();
                    ui.set_status_line(SharedString::from(format!("Purge refused: {e}")));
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
            if ephemeral {
                ui.set_jobs(ModelRc::new(VecModel::from(Vec::new())));
                return;
            }
            if let Ok(store) = UtStore::open(&default_db_path())
                && let Ok(jobs) = store.list_jobs(50)
            {
                let rows: Vec<JobRow> = jobs
                    .into_iter()
                    .map(|j| JobRow {
                        reviewable: store
                            .doc_rev_exists(&format!("rev:{}", j.job_id))
                            .unwrap_or(false),
                        job_id: SharedString::from(j.job_id.0),
                        state: SharedString::from(j.state),
                        source: SharedString::from(j.source_path),
                        langs: SharedString::from(format!(
                            "{} to {}",
                            language(&j.source_lang),
                            language(&j.target_lang)
                        )),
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
                    "Reviewing {}",
                    ui.get_review_title()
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
                Ok(p) => {
                    ui.set_last_output_path(p.display().to_string().into());
                    ui.set_status_line(format!("Saved {}", p.display()).into());
                }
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
    } else if headless_window.is_none() && !ephemeral {
        startup_model::start(&ui, arg_val("--asr").as_deref() == Some("fake"));
    }
    if let Some(src) = arg_val("--from") {
        ui.set_source_lang(src.into());
    }
    if let Some(tgt) = arg_val("--to") {
        ui.set_target_lang(tgt.into());
    }
    if let Some(file) = arg_val("--glossary") {
        ui.set_glossary_file(file.into());
    }
    if let Some(style) = arg_val("--formality") {
        ui.set_formality(style.into());
    }
    if let Some(input) = arg_val("--text") {
        ui.set_quick_source(input.into());
    } else if args.iter().any(|a| a == "--sample") {
        ui.set_quick_source(ui.get_sample_text());
    }
    if args.iter().any(|a| a == "--identify") {
        ui.invoke_detect_quick_lang();
        if headless_window.is_some()
            && let Some(tag) = arg_val("--choose-source")
        {
            let original = ui.get_quick_source();
            let target = ui.get_target_lang();
            if !ui
                .get_source_choices()
                .iter()
                .any(|choice| choice.code == tag)
            {
                render_error("Choose a suggested source language.");
            }
            ui.invoke_choose_source(tag.as_str().into());
            if ui.get_quick_source() != original
                || ui.get_target_lang() != target
                || ui.get_source_lang() != tag
                || ui.get_source_choices().row_count() != 0
            {
                render_error("Changing the source did not preserve the original and target.");
            }
        }
    }
    if arg_val("--tab").is_none()
        && args.iter().any(|a| {
            matches!(
                a.as_str(),
                "--sample"
                    | "--text"
                    | "--attach"
                    | "--mode"
                    | "--open-set"
                    | "--comedy-format"
                    | "--identify"
                    | "--paste-selection"
                    | "--shortcut"
            )
        })
    {
        ui.set_active_tab(3);
    }
    if args.iter().any(|a| a == "--explore") {
        ui.invoke_archive("handoff".into());
    }
    if let Some(tab) = arg_val("--tab") {
        let idx = match tab.to_ascii_lowercase().as_str() {
            "files" => 0,
            "review" => 1,
            "audio" | "media" => 2,
            "translate" | "text" | "quick-text" => 3,
            "jobs" => 4,
            "models" => 5,
            "first-contact" | "fc" | "discover" | "patterns" => 6,
            "help" | "about" => 7,
            "interpret" | "conversation" => 8,
            "agent" | "home" | "chat" | "9" => 9,
            _ => 9,
        };
        ui.set_active_tab(idx);
        if idx == 6 {
            ui.set_pattern_mode(tab.eq_ignore_ascii_case("patterns"));
            ui.set_archive_mode(tab.eq_ignore_ascii_case("discover"));
        }
    }
    if let (Some(track), Some(media)) = (arg_val("--track"), arg_val("--media")) {
        ui.set_active_tab(2);
        ui.set_track_mode(true);
        ui.set_track_packet(track.into());
        ui.set_track_media(media.into());
        ui.invoke_track_action("load".into(), 0);
        if let Some(at) = arg_val("--at-ms") {
            ui.set_track_time(at.into());
            ui.invoke_track_action("seek".into(), 0);
        }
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
    if let Some(file) = arg_val("--pattern-study") {
        ui.set_active_tab(6);
        ui.set_pattern_mode(true);
        if let Err(error) = ut_engine::patterns::Study::open(std::path::Path::new(&file))
            .and_then(|study| patterns::show(&ui, &study))
        {
            if headless_window.is_some() {
                render_error(&error.to_string())
            }
            ui.set_pattern_notice(error.to_string().into());
        }
    } else if let Some(stage) = arg_val("--pattern-example") {
        ui.set_active_tab(6);
        ui.set_pattern_mode(true);
        ui.invoke_pattern_action("example".into());
        match stage.as_str() {
            "0" => {}
            "1" => ui.invoke_pattern_action("next".into()),
            "2" | "undo" => {
                ui.invoke_pattern_action("next".into());
                ui.invoke_pattern_action("next".into());
                if stage == "undo" {
                    ui.invoke_pattern_action("undo".into());
                }
            }
            _ => render_error("Choose pattern example 0, 1 or 2."),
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
            review::select(&ui, chosen);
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
    recent::wire(&ui);
    if !ephemeral {
        ui.invoke_refresh_jobs();
        populate_models_ui(&ui);
    }

    if let Some(mode) = arg_val("--mode") {
        ui.set_task_mode(
            match mode.as_str() {
                "tutor" => "Tutor",
                "joke" => "Make a joke",
                "comedy" => "Comedy",
                _ => "Translate",
            }
            .into(),
        );
    }
    if let Some(format) = arg_val("--comedy-format") {
        ui.set_comedy_format(match format.as_str() {
            "angles" => 0,
            "adapt" => 1,
            "dialogue" => 2,
            "minute" => 3,
            "set" => 4,
            _ => render_error("Choose angles, adapt, dialogue, minute or set"),
        });
    }
    if let Some(audience) = arg_val("--audience") {
        ui.set_audience(audience.into());
    }
    if let Some(file) = arg_val("--recording") {
        ui.invoke_open_recording(file.into());
        ui.set_active_tab(2);
        ui.set_track_mode(false);
        if let Some(spec) = arg_val("--asr") {
            match spec.as_str() {
                "parakeet" => ui.set_audio_recognizer("Parakeet".into()),
                "fake" => ui.set_audio_recognizer("Demo".into()),
                _ => render_error("Choose --asr parakeet or --asr fake"),
            }
        }
    }
    if let Some(path) = arg_val("--attach") {
        ui.invoke_compose_attach(path.into());
    }
    if let Some(path) = arg_val("--open-set") {
        if !ui.get_quick_source().is_empty()
            || !ui.get_attachment().is_empty()
            || args.iter().any(|s| {
                matches!(
                    s.as_str(),
                    "--run" | "--open" | "--rev" | "--recording" | "--track"
                )
            })
        {
            render_error("Open a saved set separately from other inputs, without --run.");
        }
        if let Err(e) = assistant::open_project(&ui, Path::new(&path)) {
            if render_shot_path.is_some() {
                render_error(&e);
            }
            ui.set_quick_status(e.into());
        }
    }
    if headless_window.is_none()
        && !ephemeral
        && ui.get_quick_source().is_empty()
        && ui.get_quick_target().is_empty()
        && arg_val("--tab").is_none()
        && arg_val("--open-set").is_none()
        && arg_val("--open").is_none()
        && arg_val("--rev").is_none()
        && arg_val("--recording").is_none()
    {
        let _ = assistant::restore_autosave(&ui);
    }
    ui.invoke_sync_model();
    if let (Some(sw), Some(out_png)) = (headless_window, render_shot_path) {
        ui.show().expect("show headless window");
        let speech = ui.get_attachment_kind() == "speech";
        let run = args.iter().any(|a| a == "--run");
        let interpret_turns = [
            ("say-a", arg_val("--interpret-a")),
            ("say-b", arg_val("--interpret-b")),
        ];
        if run {
            if arg_val("--recording").is_none()
                && arg_val("--backend").is_none_or(|s| s.trim().is_empty())
            {
                render_error("Choose --backend for a rendered run");
            }
            match ui.get_active_tab() {
                2 if !ui.get_track_mode() && !ui.get_audio_file().is_empty() => {
                    ui.invoke_transcribe_audio_clicked()
                }
                2 if ui.get_track_mode() => ui.invoke_track_action("all".into(), 0),
                3 if !ui.get_quick_source().is_empty() || !ui.get_attachment().is_empty() => {
                    ui.invoke_compose_action("submit".into())
                }
                0 if !ui.get_selected_file().is_empty() => ui.invoke_translate_file_clicked(),
                8 if interpret_turns.iter().any(|(_, text)| text.is_some()) => {}
                _ => render_error(
                    "Choose --sample, --text, --attach, --track with --media, --open or --interpret-a with --run",
                ),
            }
            let wait_for_completion = || {
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(300);
                while ui.get_is_busy() {
                    match inbox.recv_timeout(std::time::Duration::from_millis(50)) {
                        Ok(f) => f(),
                        Err(mpsc::RecvTimeoutError::Timeout)
                            if std::time::Instant::now() < deadline => {}
                        _ => {
                            ui.invoke_cancel_clicked();
                            voice_session.stop();
                            render_error("Desktop worker did not finish");
                        }
                    }
                    slint::platform::update_timers_and_animations();
                }
            };
            wait_for_completion();
            if ui.get_active_tab() == 8 {
                for (action, text) in &interpret_turns {
                    let Some(text) = text else { continue };
                    let before = ui.get_turns().row_count();
                    if *action == "say-a" {
                        ui.set_interpret_a(text.as_str().into());
                    } else {
                        ui.set_interpret_b(text.as_str().into());
                    }
                    ui.invoke_interpret((*action).into());
                    wait_for_completion();
                    if ui.get_turns().row_count() != before + 1 {
                        render_error(ui.get_interpret_status().as_str());
                    }
                }
            }
            if args.iter().any(|s| s == "--review-captions") {
                if arg_val("--backend").is_none() || ui.get_caption_rows().row_count() == 0 {
                    render_error(&format!(
                        "Choose --backend and a recording with speech. {}",
                        ui.get_audio_status()
                    ));
                }
                let update = || {
                    ui.invoke_translate_audio_subtitles_clicked();
                    wait_for_completion();
                    if !ui.get_caption_ready() {
                        render_error(ui.get_audio_status().as_str());
                    }
                };
                update();
                if let Some(edit) = arg_val("--correct-caption") {
                    let Some((number, value)) = edit.split_once('=') else {
                        render_error("Use --correct-caption 1=words");
                    };
                    let index = number
                        .parse::<i32>()
                        .ok()
                        .filter(|v| *v > 0)
                        .unwrap_or_else(|| render_error("Choose a caption number"))
                        - 1;
                    let before = ui.get_caption_rows().iter().collect::<Vec<_>>();
                    ui.invoke_edit_caption(index, value.into());
                    if ui.get_caption_ready() || !ui.get_audio_dirty() {
                        render_error("Choose a changed speech caption");
                    }
                    update();
                    for (i, row) in ui.get_caption_rows().iter().enumerate() {
                        if i != index as usize
                            && (before[i].target != row.target || before[i].stamp != row.stamp)
                        {
                            render_error("An unrelated caption changed.");
                        }
                    }
                }
                let number = |v: &str| {
                    v.parse::<i32>()
                        .ok()
                        .filter(|n| *n > 0)
                        .unwrap_or_else(|| render_error("Choose a caption number"))
                        - 1
                };
                if let Some(arg) = arg_val("--split-caption") {
                    let (n, t) = arg.split_once('=').unwrap_or((&arg, ""));
                    let index = number(n);
                    let before = ui.get_caption_rows().iter().collect::<Vec<_>>();
                    ui.invoke_cue_action("split".into(), index);
                    if ui.get_cue_panel() != "split" {
                        render_error(ui.get_audio_status().as_str());
                    }
                    if !t.is_empty() {
                        ui.set_cue_time(t.into());
                    }
                    if !args.iter().any(|s| s == "--preview-split") {
                        ui.invoke_cue_action("apply".into(), index);
                        if ui.get_caption_ready()
                            || ui.get_caption_rows().row_count() != before.len() + 1
                        {
                            render_error(ui.get_cue_error().as_str());
                        }
                        update();
                        if args.iter().any(|s| s == "--check-undo") {
                            ui.invoke_cue_action("undo".into(), index);
                            let restored = ui.get_caption_rows();
                            if !ui.get_caption_ready()
                                || restored.row_count() != before.len()
                                || restored.iter().zip(&before).any(|(a, b)| {
                                    a.source != b.source
                                        || a.target != b.target
                                        || a.stamp != b.stamp
                                })
                            {
                                render_error("Undo lost a caption");
                            }
                            ui.invoke_cue_action("split".into(), index);
                            if !t.is_empty() {
                                ui.set_cue_time(t.into());
                            }
                            ui.invoke_cue_action("apply".into(), index);
                            update();
                        }
                        for (i, old) in before.iter().enumerate() {
                            if i == index as usize {
                                continue;
                            }
                            let row = ui
                                .get_caption_rows()
                                .row_data(if i < index as usize { i } else { i + 1 })
                                .expect("caption");
                            if old.target != row.target || old.stamp != row.stamp {
                                render_error("A neighboring caption changed");
                            }
                        }
                    }
                }
                if let Some(n) = arg_val("--practice-caption") {
                    let draft = || {
                        (
                            ui.get_quick_source(),
                            ui.get_quick_target(),
                            ui.get_attached_path(),
                            ui.get_task_mode(),
                            ui.get_backend_spec(),
                        )
                    };
                    let before = draft();
                    ui.invoke_cue_action("practice".into(), number(&n));
                    if ui.get_cue_panel() != "practice" {
                        render_error("Choose a speech caption");
                    }
                    if let Some(attempt) = arg_val("--attempt") {
                        ui.set_cue_attempt(attempt.into());
                        ui.set_cue_reveal(true);
                    }
                    if args.iter().any(|s| s == "--ask-tutor") {
                        ui.invoke_cue_action("coach".into(), 0);
                        wait_for_completion();
                        if ui.get_cue_reply().is_empty() {
                            render_error(&format!(
                                "Check the attempt and chat model. {}",
                                ui.get_cue_error()
                            ));
                        }
                    }
                    if args.iter().any(|s| s == "--return-to-captions") {
                        ui.invoke_cue_action("close".into(), 0);
                        if !ui.get_cue_attempt().is_empty() || !ui.get_cue_reply().is_empty() {
                            render_error("Practice was not cleared");
                        }
                    }
                    if draft() != before || !ui.get_caption_ready() {
                        render_error("Practice changed the current draft");
                    }
                }
                if let Some(path) = arg_val("--export-captions") {
                    ui.set_audio_export("Both languages".into());
                    ui.invoke_export_preview(path.into());
                    if ui.get_last_output_path().is_empty() {
                        render_error(ui.get_audio_status().as_str());
                    }
                }
            }
        }
        if let Some(location) = arg_val("--locate") {
            if arg_val("--rev").is_some() {
                if let Ok(rows) = review_cache.lock()
                    && let Some(row) = rows.iter().find(|r| r.locator.as_str() == location)
                {
                    review::select(&ui, row);
                    ui.set_active_tab(1);
                } else {
                    render_error("Requested location is not editable.");
                }
            } else {
                ui.invoke_jump_to_warning_locator(location.into());
            }
        }
        if let Some(draft) = arg_val("--review-draft") {
            let current = ui.get_selected_seg_id();
            let model = ui.get_review_rows();
            let Some(row) = model.iter().find(|r| r.seg_id == current) else {
                render_error("Select a review passage.");
            };
            let Some(other) = model.iter().find(|r| r.seg_id != current) else {
                render_error("Choose a document with at least two passages.");
            };
            ui.set_selected_seg_target(draft.clone().into());
            ui.invoke_draft_action("edit".into(), draft.clone().into());
            ui.invoke_select_review_segment(other);
            ui.invoke_select_review_segment(row);
            if !ui.get_selected_dirty() || ui.get_selected_seg_target().as_str() != draft {
                render_error("Lost review edit across navigation.");
            }
        }
        if let Err(error) = write_software_screenshot_png(&sw, &out_png, 1710, 1140) {
            render_error(&format!("Cannot save screenshot: {error}"));
        }
        let ok = !run
            || (speech && !ui.get_quick_source().is_empty() && ui.get_attachment().is_empty())
            || ui.get_caption_rows().row_count() > 0
            || ui.get_track_done()
            || ui.get_turns().row_count() > 0
            || !ui.get_quick_target().is_empty()
            || !ui.get_last_output_path().is_empty();
        println!(
            "{}",
            serde_json::json!({
                "pattern_score":ui.get_pattern_score().as_str(),"caption_panel":ui.get_cue_panel().as_str(),"has_feedback":!ui.get_cue_reply().is_empty(),
                "turns":ui.get_turns().row_count(),"interpret_status":ui.get_interpret_status().as_str(),
                "captions":ui.get_caption_rows().row_count(),"translated_captions":ui.get_caption_ready(),"audio_status":ui.get_audio_status().as_str(),"theme":ui.get_appearance().as_str(),"dark":ui.get_dark(),
                "source_label":language(ui.get_source_lang().as_str()), "target_label":language(ui.get_target_lang().as_str()),
                "attachment":ui.get_attachment_kind().as_str(),"details":ui.get_quick_details().as_str(),
                "source_choices":ui.get_source_choices().iter().map(|row| row.name.to_string()).collect::<Vec<_>>(),
                "ok":ok,"track_status":ui.get_track_status().as_str(),"track_selection":ui.get_track_index(),"passages":ui.get_span_rows().row_count(),"version":env!("CARGO_PKG_VERSION"),"tab":ui.get_active_tab(),
                "status":ui.get_status_line().as_str(),"quick_status":ui.get_quick_status().as_str(),
                "target":ui.get_target_lang().as_str(),"revision":ui.get_review_doc_rev_id().as_str(),
                "drafts":ui.get_draft_count(),"place":ui.get_selected_location().as_str(),"segment":ui.get_selected_seg_id().as_str(),"output_path":ui.get_last_output_path().as_str(),
                "result_sha256":ut_core::sha256_str(ui.get_quick_target().as_str())
            })
        );

        if !ok {
            std::process::exit(1);
        }
        return;
    }

    let result = ui.run();
    voice_session.stop();
    result.expect("failed to run native desktop event loop");
}

#[cfg(test)]
mod purge_tests {
    use super::*;
    use ut_core::{JobId, UtError, sha256_str};

    fn seed_desktop_db(db_path: &Path) {
        let mut store = UtStore::open(db_path).expect("open db");
        let style = StyleProfile::default_for("de");
        for (proj, job) in [("proj-one", "job-1"), ("proj-two", "job-2")] {
            store
                .ensure_project(proj, proj, "en", "de", &style)
                .expect("project");
            store
                .create_job(
                    &JobId(job.into()),
                    proj,
                    "document",
                    "doc.txt",
                    &sha256_str(proj),
                    None,
                    "en",
                    "de",
                    "fake",
                )
                .expect("job");
        }
    }

    #[test]
    fn desktop_purge_preview_formats_counts_and_refuses_stale_changed_and_missing() {
        let dir = std::env::temp_dir().join(format!("ut-desktop-purge-{}", JobId::new()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let db_path = dir.join("desktop.utdb");
        seed_desktop_db(&db_path);

        // 1. Nonexistent project refuses before confirmation dialog.
        let missing_proj = build_purge_preview_dialog(&db_path, "absent-proj")
            .expect_err("absent project must refuse");
        assert!(
            matches!(missing_proj, UtError::SecurityRefusal { ref code, .. } if code == "PURGE_PROJECT_NOT_FOUND"),
            "{missing_proj:?}"
        );

        // 2. Missing DB path refuses without creating a file.
        let wrong_db = dir.join("wrong.utdb");
        let missing_db =
            build_purge_preview_dialog(&wrong_db, "proj-one").expect_err("missing db must refuse");
        assert!(
            matches!(missing_db, UtError::SecurityRefusal { ref code, .. } if code == "PURGE_DB_PATH_REFUSED"),
            "{missing_db:?}"
        );
        assert!(!wrong_db.exists());

        // 3. Valid preview formats DB path, project ID, removed/retained counts, consequences, undo, and fingerprint.
        let (preview, dialog) =
            build_purge_preview_dialog(&db_path, "proj-one").expect("build preview");
        for expected in [
            preview.db_path.as_str(),
            "Project ID: proj-one",
            "projects: 1",
            "jobs: 1 (IDs: job-1)",
            "doc_revisions: 0",
            "segments: 0",
            "glossaries: 0",
            "tm_entries: 0",
            "other_projects: 1",
            "other_jobs: 1",
            "retained (true)",
            "Consequences:",
            "Undo & retention:",
            &preview.scope_fingerprint,
        ] {
            assert!(
                dialog.contains(expected),
                "missing '{expected}' in:\n{dialog}"
            );
        }

        // 4. Changed project selection after preview refuses cleanly without deleting either project.
        let changed = execute_guarded_purge(&db_path, "proj-two", &preview)
            .expect_err("changed selection must refuse");
        assert!(
            matches!(changed, UtError::SecurityRefusal { ref code, .. } if code == "PURGE_PROJECT_CHANGED"),
            "{changed:?}"
        );

        // 5. Mutating DB state makes previous preview fingerprint stale and refuses cleanly.
        {
            let mut store = UtStore::open(&db_path).expect("reopen");
            store
                .update_job_state(&JobId("job-1".into()), "failed", None, None, None)
                .expect("mutate state");
        }
        let stale = execute_guarded_purge(&db_path, "proj-one", &preview)
            .expect_err("stale fingerprint must refuse");
        assert!(
            matches!(stale, UtError::SecurityRefusal { ref code, .. } if code == "PURGE_CONFIRMATION_MISMATCH"),
            "{stale:?}"
        );

        // 6. Fresh preview succeeds and retains proj-two untouched.
        let (fresh_preview, _) =
            build_purge_preview_dialog(&db_path, "proj-one").expect("fresh preview");
        assert_ne!(fresh_preview.scope_fingerprint, preview.scope_fingerprint);
        let purged = execute_guarded_purge(&db_path, "proj-one", &fresh_preview)
            .expect("fresh guarded purge");
        assert_eq!(purged, fresh_preview);

        let store = UtStore::open(&db_path).expect("verify");
        assert!(store.get_project("proj-one").expect("q1").is_none());
        assert!(store.get_project("proj-two").expect("q2").is_some());
        assert_eq!(store.list_jobs(10).expect("jobs").len(), 1);
        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
