use super::*;
use ut_engine::assistant::{self, AssistantRequest, ComedyFormat, Purpose, TutorTools};

pub fn submit(
    ui: &MainWindow,
    png: Vec<u8>,
    slot: Arc<Mutex<Option<CancelToken>>>,
    session: Arc<Mutex<QuickSession>>,
) {
    let mode = ui.get_task_mode().to_string();
    let backend = ui.get_backend_spec().to_string();
    if !backend.starts_with("ollama:") {
        ui.set_show_options(true);
        ui.set_quick_status("Choose an installed chat model with Find models.".into());
        return;
    }
    let joke = mode == "Make a joke";
    let comedy = mode == "Comedy";
    let format = ui.get_comedy_format();
    let previous = ui.get_quick_target();
    let mut tools = TutorTools::default();
    if !joke && !comedy {
        tools.max_calls = match ui.get_tutor_effort() {
            0 => 0,
            2 => 6,
            _ => 4,
        };
        if tools.max_calls > 0 && ui.get_tutor_index() > 0 {
            tools.translator = ui
                .get_tutor_specs()
                .row_data(ui.get_tutor_index() as usize)
                .map(|s| s.to_string());
        }
    }
    let mut req = AssistantRequest {
        tools,
        keep: if comedy {
            ui.get_comedy_keep().trim().to_owned()
        } else {
            String::new()
        },
        purpose: if comedy {
            Purpose::Comedy(match format {
                0 => ComedyFormat::Angles,
                1 => ComedyFormat::Adapt,
                2 => ComedyFormat::Dialogue,
                4 => ComedyFormat::Set,
                _ => ComedyFormat::Minute,
            })
        } else if joke {
            Purpose::Joke
        } else {
            Purpose::Tutor
        },
        input: if ui.get_attachment().is_empty() {
            ui.get_quick_source().to_string()
        } else {
            String::new()
        },
        image: None,
        source: ui.get_source_lang().to_string(),
        target: ui.get_target_lang().to_string(),
        audience: ui.get_audience().to_string(),
        previous: previous.to_string(),
        feedback: ui.get_feedback().to_string(),
    };
    let path = ui.get_attached_path().to_string();
    let token = register_cancel_token(&slot);
    ui.set_is_busy(true);
    ui.set_quick_status(
        if comedy {
            "Writing for your audience…"
        } else if joke {
            "Writing and editing a joke…"
        } else {
            "Preparing a reply…"
        }
        .into(),
    );
    let previous = previous.to_string();
    let source = ui.get_quick_source().to_string();
    let target = req.target.clone();
    let from = req.source.clone();
    let weak = ui.as_weak();
    thread::spawn(move || {
        if let Ok(mut s) = session.lock() {
            s.clear();
        }
        let result = (|| {
            if !png.is_empty() {
                req.image = Some(assistant::picture(&png)?);
            } else if !path.is_empty() {
                req.input = assistant::file_text(Path::new(&path))?;
            }
            assistant::run(
                req,
                &backend,
                &TranslateJobOptions::default_worker_exe(),
                &token,
            )
        })();
        clear_cancel_token(&slot);
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            ui.set_is_busy(false);
            if token.is_cancelled()
                || ui.get_backend_spec().as_str() != backend
                || ui.get_task_mode().as_str() != mode
                || ui.get_quick_target().as_str() != previous
                || ui.get_quick_source().as_str() != source
                || ui.get_target_lang().as_str() != target
                || ui.get_source_lang().as_str() != from
                || (comedy && ui.get_comedy_format() != format)
            {
                ui.set_quick_status("Stopped.".into());
                return;
            }
            match result {
                Ok(reply) => {
                    if comedy {
                        ui.set_previous_script(previous.into());
                        ui.set_rehearsal_part(0);
                        ui.set_comedy_dirty(true);
                    }
                    ui.set_quick_target(reply.text.into());
                    ui.set_feedback("".into());
                    ui.set_quick_result_label(
                        if comedy {
                            "Comedy draft"
                        } else if joke {
                            "Original joke"
                        } else {
                            "Language tutor"
                        }
                        .into(),
                    );
                    ui.set_quick_details("".into());
                    ui.set_quick_warnings_summary("".into());
                    if comedy {
                        let _ = check_script(&ui);
                    }
                    ui.set_quick_status(if reply.steps.is_empty() {
                        "".into()
                    } else {
                        format!("Used {}", reply.steps.join(" · ")).into()
                    });
                }
                Err(e) => ui.set_quick_status(e.to_string().into()),
            }
        });
    });
}

/// A portable snapshot has no model credentials, paths or automatic actions.
pub fn project(ui: &MainWindow) -> Result<(), String> {
    let dialog = rfd::FileDialog::new().add_filter("Comedy set", &["utset"]);
    if !ui.get_quick_target().is_empty() {
        let Some(path) = dialog.set_file_name("show.utset").save_file() else {
            return Ok(());
        };
        let data = serde_json::json!({
            "version":1,"format":ui.get_comedy_format(),"source":ui.get_source_lang().as_str(),
            "target":ui.get_target_lang().as_str(),"brief":ui.get_quick_source().as_str(),
            "script":ui.get_quick_target().as_str(),"audience":ui.get_audience().as_str(),
            "keep":ui.get_comedy_keep().as_str(),"feedback":ui.get_feedback().as_str()
        })
        .to_string();
        validate_project(data.as_bytes())?;
        save_new_file(&path, data.as_bytes()).map_err(|e| e.to_string())?;
        ui.set_comedy_dirty(false);
        ui.set_quick_status("Saved the text and brief. Attachments stay separate.".into());
        return Ok(());
    }
    if !ui.get_attachment().is_empty()
        || !ui.get_quick_source().is_empty()
        || !ui.get_audience().is_empty()
        || !ui.get_comedy_keep().is_empty()
    {
        return Err("Start an empty draft before opening a saved set.".into());
    }
    let Some(path) = dialog.pick_file() else {
        return Ok(());
    };
    open_project(ui, &path)
}

pub fn open_project(ui: &MainWindow, path: &Path) -> Result<(), String> {
    use std::io::Read;
    if !path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("utset"))
        || !path.is_file()
    {
        return Err("Choose a saved .utset file.".into());
    }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|f| f.take(128001).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    let obj = validate_project(&bytes)?;
    let field = |key: &str| SharedString::from(obj[key].as_str().unwrap_or_default());
    ui.set_active_tab(3);
    ui.set_task_mode("Comedy".into());
    ui.set_rehearsal_part(0);
    ui.set_previous_script("".into());
    ui.set_comedy_format(obj["format"].as_i64().unwrap_or_default() as i32);
    ui.set_source_lang(field("source"));
    ui.set_target_lang(field("target"));
    ui.set_quick_source(field("brief"));
    ui.set_audience(field("audience"));
    ui.set_comedy_keep(field("keep"));
    ui.set_feedback(field("feedback"));
    ui.set_quick_target(field("script"));
    ui.set_comedy_dirty(false);
    ui.set_quick_result_label("Comedy draft".into());
    let _ = check_script(ui);
    ui.set_quick_status("Set opened. Review readings and pauses before playback.".into());
    Ok(())
}

/// Offline validation and duration estimation for the current Comedy draft.
pub fn check_script(ui: &MainWindow) -> String {
    use ut_engine::comedy::{self, ComedyCheckOptions};
    let script = ui.get_quick_target().to_string();
    let keep = ui.get_comedy_keep().trim().to_string();
    let opts = ComedyCheckOptions {
        keep: (!keep.is_empty()).then_some(keep.clone()),
        expect_dialogue: ui.get_comedy_format() == 2,
        target_seconds: (ui.get_comedy_format() == 3).then_some(60),
        ..Default::default()
    };
    match comedy::check_script(&script, &opts) {
        Ok(report) => {
            let mut warnings = report.warnings;
            let prev = ui.get_previous_script().to_string();
            if !prev.is_empty()
                && !keep.is_empty()
                && let Some(cb) = comedy::check_callback_break(&prev, &script, &keep)
            {
                warnings.push(cb);
            }
            let roles = if report.role_a_count > 0 || report.role_b_count > 0 {
                format!(" (A={}, B={})", report.role_a_count, report.role_b_count)
            } else {
                String::new()
            };
            let summary = format!(
                "{} beats{} · est. ~{:.1} s (text estimate) · {} warnings",
                report.beats_count,
                roles,
                report.estimated_seconds,
                warnings.len()
            );
            ui.set_quick_details(summary.as_str().into());
            if let Some(first) = warnings.first() {
                let extra = if warnings.len() > 1 {
                    format!(" (+{} more)", warnings.len() - 1)
                } else {
                    String::new()
                };
                ui.set_quick_warnings_summary(format!("{}{}", first.message, extra).into());
            } else {
                ui.set_quick_warnings_summary("".into());
            }
            summary
        }
        Err(e) => {
            let msg = e.to_string();
            ui.set_quick_details("".into());
            ui.set_quick_warnings_summary(msg.as_str().into());
            msg
        }
    }
}

fn validate_project(bytes: &[u8]) -> Result<serde_json::Value, String> {
    let error = "Invalid or oversized comedy set.";
    if bytes.len() > 128000 {
        return Err(error.into());
    }
    let obj: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| error)?;
    if obj["version"] != 1 || !matches!(obj["format"].as_u64(), Some(0..=4)) {
        return Err(error.into());
    }
    for (key, max) in [
        ("source", 64),
        ("target", 64),
        ("script", 32000),
        ("brief", 6000),
        ("audience", 512),
        ("keep", 128),
        ("feedback", 1024),
    ] {
        let s = obj[key].as_str().ok_or(error)?;
        if s.len() > max || s.contains('\0') || key == "script" && s.trim().is_empty() {
            return Err(error.into());
        }
        if matches!(key, "source" | "target") {
            ut_core::validate_lang_code(s, key == "source").map_err(|_| error)?;
        }
    }
    Ok(obj)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn portable_set_preserves_lines_without_loading_assets() {
        let mut obj = serde_json::json!({"version":1,"format":4,"source":"auto","target":"ja","script":"A: 彼です。\n[600] B: え？","brief":"hi","audience":"peers","keep":"","feedback":""});
        assert_eq!(
            validate_project(obj.to_string().as_bytes()).expect("valid"),
            obj
        );
        for (key, bad) in [
            ("version", serde_json::json!(2)),
            ("format", serde_json::json!(5)),
            ("target", serde_json::json!("auto")),
            ("script", serde_json::json!(" ")),
        ] {
            let old = obj[key].take();
            obj[key] = bad;
            assert!(validate_project(obj.to_string().as_bytes()).is_err());
            obj[key] = old;
        }
    }
}
