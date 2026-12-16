use super::*;
use ut_core::{UtError, UtResult};
use ut_first_contact::*;

fn fresh(partner: &str, export: bool) -> FirstContactSessionFile {
    FirstContactSessionFile {
        ontology: WorldOntology {
            actions: vec!["give".into(), "take".into(), "open".into(), "close".into()],
            objects: vec![
                "cup".into(),
                "lamp".into(),
                "tray".into(),
                "water".into(),
                "stone".into(),
                "door".into(),
                "food".into(),
            ],
        },
        bundle: SessionBundle::new(
            format!("fc-{}", ut_core::JobId::new()),
            ConsentManifest {
                participants: vec!["local_user".into(), partner.into()],
                allow_export: export,
                ..ConsentManifest::default()
            },
        ),
    }
}

pub fn install(ui: &MainWindow) {
    let state = std::cell::RefCell::new(fresh("practice", false));
    let weak = ui.as_weak();
    ui.on_encounter(move |action| {
        let Some(ui) = weak.upgrade() else { return };
        let mut session = state.borrow_mut();
        let mut next = session.clone();
        match act(&ui, &mut next, action.as_str()) {
            Err(e) => ui.set_fc_status(e.to_string().into()),
            Ok(None) => {}
            Ok(Some(status)) => {
                ui.set_fc_output(next.describe().into());
                ui.set_fc_status(status.into());
                *session = next;
            }
        }
    });
}

fn act(
    ui: &MainWindow,
    ws: &mut FirstContactSessionFile,
    action: &str,
) -> UtResult<Option<String>> {
    let token = ui.get_fc_token().trim().to_owned();
    let event = || {
        ui.get_fc_event()
            .trim()
            .parse::<u64>()
            .map_err(|_| UtError::Usage("Enter the observation number.".into()))
    };
    let tokens = ui
        .get_fc_signal()
        .split_whitespace()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let status = match action {
        "new" | "open" => {
            let replacement = if action == "open" {
                let Some(path) = rfd::FileDialog::new().pick_file() else {
                    return Ok(None);
                };
                load_fc_file(path)?
            } else {
                let name = ui.get_fc_partner();
                if name.trim().is_empty() {
                    return Err(UtError::Usage("Name the new encounter.".into()));
                }
                fresh(name.trim(), ui.get_fc_allow_export())
            };
            if !ws.bundle.events.is_empty() && !confirm_removal("Replace this in-memory encounter? Save a copy first to retain unsaved observations.".into()){return Ok(None)}
            *ws = replacement;
            ui.set_fc_event("".into());
            ui.set_fc_token("".into());
            ui.set_fc_meaning("".into());
            ui.set_fc_signal("".into());
            ui.set_fc_action(ws.ontology.actions[0].clone().into());
            ui.set_fc_object(ws.ontology.objects[0].clone().into());
            format!(
                "Local session. Export {}.",
                if ws.bundle.consent.allow_export {
                    "allowed"
                } else {
                    "restricted"
                }
            )
        }
        "save" => {
            ws.validate()?;
            let bytes = serde_json::to_vec_pretty(ws)?;
            if bytes.len() > 8 * 1024 * 1024 {
                return Err(UtError::Usage("Session exceeds 8 MiB.".into()));
            }
            let Some(path) = rfd::FileDialog::new()
                .set_file_name("encounter.json")
                .save_file()
            else {
                return Ok(None);
            };
            save_new_file(&path, &bytes)?;
            "Saved a local session copy including observations and permissions.".into()
        }
        "observe" | "correct" => {
            let a = ui.get_fc_action().trim().to_owned();
            let o = ui.get_fc_object().trim().to_owned();
            let feedback = if action == "correct" {
                let replaces_event_id = event()?;
                if !ws
                    .bundle
                    .events
                    .iter()
                    .any(|e| e.event_id == replaces_event_id && e.superseded_by.is_none())
                {
                    return Err(UtError::Usage("Choose an active observation.".into()));
                }
                PartnerFeedback::Corrected {
                    replaces_event_id,
                    corrected_action: a.clone(),
                    corrected_object: o.clone(),
                }
            } else {
                PartnerFeedback::Accepted
            };
            let id = ws.bundle.push_event(ExchangeEvent {
                event_id: 0,
                direction: Direction::SharedDemo,
                signal: SignalAnchor::Glyphs { tokens },
                segmentation_source: Provenance::HumanManual,
                world_context: GroundedContext {
                    candidate_actions: ws.ontology.actions.clone(),
                    candidate_objects: ws.ontology.objects.clone(),
                    demonstrated_pair: Some((a, o)),
                    task_succeeded: Some(true),
                },
                partner_feedback: Some(feedback),
                superseded_by: None,
            });
            ws.bundle.inference_snapshot = None;
            ws.validate()?;
            ui.set_fc_event(id.to_string().into());
            format!("Observation {id} recorded. Confirm a meaning separately.")
        }
        "confirm" => {
            ws.confirm(event()?, token, ui.get_fc_meaning().trim().into())?;
            "Agreement recorded for this encounter.".into()
        }
        "retract" => {
            ws.retract(&token)?;
            "Agreement retracted. The observation remains.".into()
        }
        "skip" => "Skipped. No evidence recorded.".into(),
        "test" => {
            match ExactBoedAdapter::default().interpret_inbound(&ws.bundle, &ws.ontology, &tokens) {
                PredictionOutcome::Confident { prediction, .. } => {
                    format!("Possible meaning    {prediction}. Confirm with the partner.")
                }
                PredictionOutcome::Abstain { equivalence_class } => format!(
                    "Not enough evidence. Alternatives    {}",
                    equivalence_class.competing_interpretations.join(", ")
                ),
            }
        }
        "cldf" | "elan" => {
            if !ws.bundle.consent.allow_export {
                return Err(UtError::SecurityRefusal {
                    code: "EXPORT_DENIED".into(),
                    message: "This encounter is restricted.".into(),
                });
            }
            if action == "cldf" {
                let Some(dir) = rfd::FileDialog::new().pick_folder() else {
                    return Ok(None);
                };
                let (csv, meta) = ws.bundle.export_cldf_examples_csv();
                let metadata = dir.join("cldf-metadata.json");
                if metadata.exists() {
                    return Err(UtError::OutputCollision(metadata.display().to_string()));
                }
                save_new_file(&dir.join("examples.csv"), csv.as_bytes())?;
                save_new_file(&metadata, meta.as_bytes())?;
            } else {
                let Some(file) = rfd::FileDialog::new()
                    .set_file_name("first-contact.eaf")
                    .save_file()
                else {
                    return Ok(None);
                };
                save_new_file(&file, ws.bundle.export_elan_eaf().as_bytes())?;
            }
            "Exported a new copy.".into()
        }
        _ => return Err(UtError::Usage("Unknown encounter command.".into())),
    };
    Ok(Some(status))
}
