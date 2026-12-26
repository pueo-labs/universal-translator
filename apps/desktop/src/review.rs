//! Session edits stay scoped to a document and the exact version originally seen.
use super::*;
use std::cell::RefCell;
use std::collections::HashMap;

#[derive(Clone)]
struct Draft {
    text: SharedString,
    version: SharedString,
}

pub(super) fn install(ui: &MainWindow) {
    let drafts = Rc::new(RefCell::new(HashMap::<(String, String), Draft>::new()));
    let lookup = Rc::clone(&drafts);
    let weak = ui.as_weak();
    ui.on_has_draft(move |segment| {
        weak.upgrade().is_some_and(|ui| {
            lookup
                .borrow()
                .contains_key(&(ui.get_review_doc_rev_id().to_string(), segment.to_string()))
        })
    });
    let weak = ui.as_weak();
    ui.on_draft_action(move |action, text| {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        let rev = ui.get_review_doc_rev_id().to_string();
        let segment = ui.get_selected_seg_id().to_string();
        let key = (rev.clone(), segment);
        let mut edits = drafts.borrow_mut();
        match action.as_str() {
            "clear" => edits.clear(),
            "discard" => {
                edits.remove(&key);
            }
            "edit" if !rev.is_empty() && !key.1.is_empty() => {
                if text == ui.get_saved_text() {
                    edits.remove(&key);
                } else {
                    edits.insert(
                        key.clone(),
                        Draft {
                            text,
                            version: ui.get_selected_version(),
                        },
                    );
                }
            }
            _ => (),
        }
        let active = edits.get(&key);
        ui.set_has_unsaved_edits(!edits.is_empty());
        ui.set_draft_count(edits.keys().filter(|(doc, _)| doc == &rev).count() as i32);
        ui.set_selected_dirty(active.is_some());
        if action != "edit" {
            ui.set_selected_seg_target(
                active.map_or_else(|| ui.get_saved_text(), |d| d.text.clone()),
            );
            ui.set_selected_version(
                active.map_or_else(|| ui.get_saved_version(), |d| d.version.clone()),
            );
        }
    });
}

pub(super) fn select(ui: &MainWindow, r: &ReviewSegmentRow) {
    if ui.get_selected_seg_id() != r.seg_id {
        ui.set_retry_feedback(SharedString::default());
    }
    ui.set_selected_seg_id(r.seg_id.clone());
    ui.set_selected_seg_source(r.source_wire.clone());
    ui.set_has_markers(r.source_wire.contains("<g") || r.source_wire.contains("<x"));
    ui.set_saved_text(r.target_wire.clone());
    ui.set_saved_version(r.active_id.clone());
    ui.set_selected_seg_badge(r.badge.clone());
    ui.set_selected_seg_base(r.base_target_wire.clone());
    ui.set_selected_location(r.place.clone());
    ui.set_selected_warning(r.warning.clone());
    ui.invoke_draft_action("restore".into(), SharedString::default());
}

/// Select `r` while populating adjacent preceding/following sentences from `all_rows` for nearby inspection.
pub(super) fn select_with_context(
    ui: &MainWindow,
    r: &ReviewSegmentRow,
    all_rows: &[ReviewSegmentRow],
) {
    select(ui, r);
    let pos = if r.seg_id.is_empty() {
        None
    } else {
        all_rows.iter().position(|row| row.seg_id == r.seg_id)
    };
    let prev = pos
        .and_then(|i| i.checked_sub(1))
        .and_then(|i| all_rows.get(i));
    let next = pos.and_then(|i| all_rows.get(i + 1));
    ui.set_selected_prev_source(prev.map_or_else(SharedString::default, |x| x.source_wire.clone()));
    ui.set_selected_prev_target(prev.map_or_else(SharedString::default, |x| x.target_wire.clone()));
    ui.set_selected_next_source(next.map_or_else(SharedString::default, |x| x.source_wire.clone()));
    ui.set_selected_next_target(next.map_or_else(SharedString::default, |x| x.target_wire.clone()));
}

#[allow(dead_code)]
pub(super) fn describe(ui: &MainWindow, rev: &str) -> HashMap<String, String> {
    describe_at(ui, Some(&default_db_path()), rev)
}

/// Populate review title, language pair, and per-locator warnings from `db` if configured.
pub(super) fn describe_at(
    ui: &MainWindow,
    db: Option<&Path>,
    rev: &str,
) -> HashMap<String, String> {
    let mut warnings = HashMap::<String, String>::new();
    ui.set_review_title("Document".into());
    ui.set_review_detail(SharedString::default());
    if let Some(db_path) = db
        && let Ok(store) = UtStore::open(db_path)
        && let Some(job) = rev.strip_prefix("rev:")
        && let Ok(Some(job)) = store.get_job(job)
    {
        if let Some(name) = Path::new(&job.source_path).file_name() {
            ui.set_review_title(name.to_string_lossy().as_ref().into());
        }
        let mut detail = format!(
            "{} to {}",
            language(&job.source_lang),
            language(&job.target_lang)
        );
        if let Some(json) = job.receipt_json
            && let Ok(receipt) = serde_json::from_str::<ut_core::TranslationReceipt>(&json)
        {
            if !receipt.warnings.is_empty() {
                detail.push_str(&format!(
                    "   ·   {} original warnings",
                    receipt.warnings.len()
                ));
            }
            for w in receipt.warnings {
                if let Some(l) = w.locator {
                    let s = warnings.entry(l.display).or_default();
                    if !s.is_empty() {
                        s.push_str("  ");
                    }
                    s.push_str(&w.message);
                }
            }
        }
        ui.set_review_detail(detail.into());
    }
    warnings
}

pub(super) fn place(locator: &str, index: usize) -> SharedString {
    let number = index + 1;
    if let Some(slide) = locator
        .strip_prefix("slide:")
        .and_then(|s| s.split('/').next())
    {
        format!("Slide {slide}   ·   Passage {number}").into()
    } else if let Some(n) = locator
        .strip_prefix("word/document.xml#p")
        .and_then(|n| n.parse::<usize>().ok())
    {
        format!("Paragraph {}", n.saturating_add(1)).into()
    } else {
        format!("Passage {number}").into()
    }
}
