use super::*;
use std::cell::RefCell;
use ut_core::{UtError, UtResult};
use ut_engine::discovery::{Kind, Packet};

pub fn install(ui: &MainWindow) {
    let session = RefCell::new(None::<Packet>);
    let weak = ui.as_weak();
    ui.on_archive(move |action| {
        let Some(ui) = weak.upgrade() else { return };
        let mut current = session.borrow_mut();
        let result = run(&ui, &mut current, action.as_str());
        match result {
            Ok(Some(message)) => {
                if !matches!(action.as_str(), "segment" | "compare")
                    && let Some(p) = current.as_ref()
                {
                    ui.set_archive_output(p.display().into());
                }
                ui.set_archive_status(message.into());
                ui.set_active_tab(6);
                ui.set_archive_mode(true);
                ui.set_pattern_mode(false);
            }
            Ok(None) => {}
            Err(e) => {
                if action == "handoff" {
                    ui.set_quick_status(e.to_string().into());
                } else {
                    ui.set_archive_status(e.to_string().into());
                }
            }
        }
    });
}

fn run(ui: &MainWindow, session: &mut Option<Packet>, action: &str) -> UtResult<Option<String>> {
    let mut p = session.clone().unwrap_or_else(Packet::empty);
    let message = match action {
        "handoff" => {
            let text = ui.get_quick_source().to_string();
            let report = ut_engine::identify_route(
                ut_core::identify_text(&text),
                ui.get_source_lang().as_str(),
                Some(ui.get_target_lang().as_str()),
                ui.get_backend_spec().as_str(),
            )?;
            p.add_text("From Translate".into(), text, Some(&report))?;
            "Original text and identification copied into this local session. Save a packet to keep it."
        }
        "new" => {
            if session.is_some()
                && !confirm_removal(
                    "Discard this in-memory set of observations? Saved packets stay intact.".into(),
                )
            {
                return Ok(None);
            }
            *session = None;
            ui.set_archive_output("".into());
            return Ok(Some(
                "Add a UTF-8 transcription or use Explore in Translate.".into(),
            ));
        }
        "add" | "open" | "import" => {
            let Some(path) = rfd::FileDialog::new().pick_file() else {
                return Ok(None);
            };
            match action {
                "open" => {
                    if session.is_some()
                        && !confirm_removal(
                            "Replace this in-memory set with the saved packet?".into(),
                        )
                    {
                        return Ok(None);
                    }
                    p = Packet::open(&path)?;
                    "Reopened the evidence. Findings were recomputed."
                }
                "import" => {
                    p.import_anchors(&path)?;
                    "Checked the cited lines and imported the examples."
                }
                _ => {
                    p.add_file(&path)?;
                    "Checked the transcription. Identical copies count once."
                }
            }
        }
        "compare" => {
            let Some(path) = rfd::FileDialog::new()
                .add_filter("Transcription", &["txt", "md"])
                .pick_file()
            else {
                return Ok(None);
            };
            let comparison = p.compare_file(&path)?;
            ui.set_archive_output(format!("{}\n\n{}", comparison.display(), p.display()).into());
            return Ok(Some(
                "Only existing citations were used. The separate document stays out of the packet."
                    .into(),
            ));
        }
        "worksheet" => {
            let document = ui
                .get_anchor_doc()
                .trim()
                .parse()
                .map_err(|_| UtError::Usage("Enter a document number.".into()))?;
            let Some(path) = rfd::FileDialog::new()
                .set_file_name("worksheet.json")
                .save_file()
            else {
                return Ok(None);
            };
            p.worksheet(document, &path)?;
            return Ok(Some(format!(
                "Saved a worksheet for document {document}. Edit kind and meaning, then choose Import."
            )));
        }
        "save" | "export" => {
            let export = action == "export";
            let Some(path) = rfd::FileDialog::new()
                .set_file_name(if export {
                    "findings.json"
                } else {
                    "evidence.json"
                })
                .save_file()
            else {
                return Ok(None);
            };
            p.save(&path, false, export)?;
            return Ok(Some(format!("Saved a new copy at {}", path.display())));
        }
        "anchor" | "segment" => {
            let index = |n: SharedString| {
                n.trim()
                    .parse()
                    .map_err(|_| UtError::Usage("Enter the document and line numbers.".into()))
            };
            if action == "segment" {
                let result = p.segment(
                    index(ui.get_anchor_doc())?,
                    index(ui.get_anchor_line())?,
                    ui.get_anchor_signal().trim(),
                )?;
                ui.set_archive_output(format!("{}\n\n{}", result.display(), p.display()).into());
                return Ok(Some(
                    "Showing possible splits above the original lines. No citations changed."
                        .into(),
                ));
            }
            let kind = match ui.get_anchor_kind().as_str() {
                "name" => Kind::Name,
                "parallel" => Kind::Parallel,
                "grammar" => Kind::Grammar,
                _ => Kind::Glossary,
            };
            p.anchor(
                index(ui.get_anchor_doc())?,
                index(ui.get_anchor_line())?,
                ui.get_anchor_signal().trim().into(),
                ui.get_anchor_meaning().trim().into(),
                kind,
            )?;
            "Added a proposed reading. No translation memory changed."
        }
        "undo" => {
            p.undo(None)?;
            "Retracted the last active citation. History retained."
        }
        _ => return Err(UtError::Usage("Unknown action.".into())),
    };
    *session = Some(p);
    Ok(Some(message.into()))
}
