use super::*;
use std::cell::RefCell;
use ut_core::UtResult;
use ut_engine::patterns::Study;

fn current(ui: &MainWindow) -> Study {
    Study {
        schema_version: 1,
        adaptive: ui.get_pattern_adaptive(),
        examples: ui.get_pairs().to_string(),
        queries: ui.get_queries().to_string(),
        references: ui.get_answers().to_string(),
    }
}

pub(super) fn show(ui: &MainWindow, study: &Study) -> UtResult<()> {
    let report = study.evaluate()?;
    ui.set_pattern_adaptive(study.adaptive);
    ui.set_pairs(study.examples.as_str().into());
    ui.set_queries(study.queries.as_str().into());
    ui.set_answers(study.references.as_str().into());
    ui.set_pattern_score(report.score().into());
    ui.set_pattern_output(report.display().into());
    ui.set_example_step(if *study == Study::example(0) {
        1
    } else if *study == Study::example(1) {
        2
    } else {
        0
    });
    ui.set_pattern_notice("".into());
    Ok(())
}

fn run(ui: &MainWindow, history: &mut Vec<Study>, action: &str) -> UtResult<()> {
    let study = current(ui);
    let next = match action {
        "check" => return show(ui, &study),
        "clear" => Study {
            schema_version: 1,
            ..Study::default()
        },
        "example" => Study::example(0),
        "next" if study == Study::example(0) => Study::example(1),
        "next" if study == Study::example(1) => Study::example(2),
        "undo" => {
            if let Some(prior) = history.pop() {
                // Preserve incomplete drafts even when they cannot be evaluated.
                ui.set_pattern_adaptive(prior.adaptive);
                ui.set_pairs(prior.examples.as_str().into());
                ui.set_queries(prior.queries.as_str().into());
                ui.set_answers(prior.references.as_str().into());
                ui.set_can_undo_study(!history.is_empty());
                show(ui, &prior)?;
            }
            return Ok(());
        }
        "open" => {
            let Some(path) = rfd::FileDialog::new()
                .add_filter("Pattern study", &["json"])
                .pick_file()
            else {
                return Ok(());
            };
            Study::open(&path)?
        }
        "save" => {
            let Some(path) = rfd::FileDialog::new()
                .set_file_name("patterns.json")
                .save_file()
            else {
                return Ok(());
            };
            study.save(&path)?;
            show(ui, &study)?;
            ui.set_pattern_notice("Saved examples, queries and references in a new study.".into());
            return Ok(());
        }
        _ => return Ok(()),
    };
    if (study.examples.len() + study.queries.len() + study.references.len()) > 1_048_576 {
        ui.set_pattern_notice(
            "Shorten the draft before switching studies so Undo can preserve it.".into(),
        );
        return Ok(());
    }
    show(ui, &next)?;
    if study != next {
        if history.len() >= 8 {
            history.remove(0);
        }
        history.push(study);
        ui.set_can_undo_study(true);
    }
    Ok(())
}

pub fn install(ui: &MainWindow) {
    let history = RefCell::new(Vec::new());
    let weak = ui.as_weak();
    ui.on_pattern_action(move |action| {
        let Some(ui) = weak.upgrade() else { return };
        if let Err(err) = run(&ui, &mut history.borrow_mut(), action.as_str()) {
            ui.set_pattern_notice(err.to_string().into());
            if matches!(action.as_str(), "undo" | "check") {
                ui.set_pattern_output("".into());
                ui.set_pattern_score("".into());
                ui.set_example_step(0);
            }
        }
    });
}
