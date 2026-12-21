//! Text translations from this run of the app, listed in the sidebar.
//! The list lives in memory only. Closing the app forgets it.

use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::{MainWindow, RecentRow};

/// How many translations the sidebar lists.
pub const KEPT: usize = 6;

/// One line for the sidebar. Line breaks and runs of spaces become one space.
pub fn title(source: &str) -> String {
    let flat = source.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = flat.chars().take(60).collect();
    if flat.chars().count() > 60 {
        out.push('…');
    }
    out
}

/// Puts the newest translation first. The same source and language pair
/// replaces its earlier entry instead of appearing twice.
pub fn push(rows: &mut Vec<RecentRow>, row: RecentRow) {
    rows.retain(|old| !(old.source == row.source && old.from == row.from && old.to == row.to));
    rows.insert(0, row);
    rows.truncate(KEPT);
}

pub fn remember(ui: &MainWindow, source: &str, target: &str, from: &str, to: &str) {
    if source.trim().is_empty() || target.trim().is_empty() {
        return;
    }
    let mut rows: Vec<RecentRow> = ui.get_recent().iter().collect();
    push(
        &mut rows,
        RecentRow {
            source: source.into(),
            target: target.into(),
            label: title(source).into(),
            from: from.into(),
            to: to.into(),
        },
    );
    ui.set_recent(ModelRc::new(VecModel::from(rows)));
}

/// Choosing an entry puts its text, translation and languages back.
pub fn wire(ui: &MainWindow) {
    let weak = ui.as_weak();
    ui.on_open_recent(move |index| {
        let Some(ui) = weak.upgrade().filter(|ui| !ui.get_is_busy()) else {
            return;
        };
        let Some(row) = usize::try_from(index)
            .ok()
            .and_then(|i| ui.get_recent().row_data(i))
        else {
            return;
        };
        ui.set_active_tab(3);
        if ui.get_task_mode() != "Translate" {
            if !ui.get_quick_target().is_empty() {
                ui.set_quick_status(
                    "Save your draft and start a new one before opening Recent.".into(),
                );
                return;
            }
            ui.set_task_mode("Translate".into());
            ui.invoke_compose_action("mode".into());
        }
        ui.invoke_compose_action("new".into());
        if ui.get_source_lang() != row.from {
            ui.set_source_lang(row.from.clone());
        }
        if ui.get_target_lang() != row.to {
            ui.set_target_lang(row.to.clone());
        }
        ui.set_quick_source(row.source.clone());
        ui.set_quick_target(row.target.clone());
        ui.set_quick_status("Opened from Recent.".into());
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(source: &str, to: &str) -> RecentRow {
        RecentRow {
            source: source.into(),
            target: "x".into(),
            label: title(source).into(),
            from: "en".into(),
            to: to.into(),
        }
    }

    #[test]
    fn the_newest_comes_first_and_a_repeat_replaces_its_earlier_entry() {
        let mut rows = Vec::new();
        push(&mut rows, row("one", "de"));
        push(&mut rows, row("two", "de"));
        push(&mut rows, row("one", "de"));
        let sources: Vec<_> = rows.iter().map(|r| r.source.to_string()).collect();
        assert_eq!(sources, ["one", "two"]);
        // The same text into another language is a different entry.
        push(&mut rows, row("one", "fr"));
        assert_eq!(rows.len(), 3);
    }

    #[test]
    fn the_list_keeps_only_the_latest_few() {
        let mut rows = Vec::new();
        for n in 0..KEPT + 3 {
            push(&mut rows, row(&format!("text {n}"), "de"));
        }
        assert_eq!(rows.len(), KEPT);
        assert_eq!(rows[0].source, format!("text {}", KEPT + 2));
    }

    #[test]
    fn a_title_is_one_short_line() {
        assert_eq!(title("  first\nsecond\t third "), "first second third");
        let long = "word ".repeat(40);
        let shown = title(&long);
        assert_eq!(shown.chars().count(), 61);
        assert!(shown.ends_with('…'));
    }
}
