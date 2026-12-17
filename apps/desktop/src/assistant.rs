use super::*;
use ut_engine::assistant::{self, AssistantRequest, Purpose, TutorTools};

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
    let mut tools = TutorTools::default();
    if !joke {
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
        purpose: if joke { Purpose::Joke } else { Purpose::Tutor },
        input: if ui.get_attachment().is_empty() {
            ui.get_quick_source().to_string()
        } else {
            String::new()
        },
        image: None,
        source: ui.get_source_lang().to_string(),
        target: ui.get_target_lang().to_string(),
        audience: ui.get_audience().to_string(),
        previous: ui.get_quick_target().to_string(),
        feedback: ui.get_feedback().to_string(),
    };
    let path = ui.get_attached_path().to_string();
    let token = register_cancel_token(&slot);
    ui.set_is_busy(true);
    ui.set_quick_status(
        if joke {
            "Writing and editing a joke…"
        } else {
            "Preparing a reply…"
        }
        .into(),
    );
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
            {
                ui.set_quick_status("Stopped.".into());
                return;
            }
            match result {
                Ok(reply) => {
                    ui.set_quick_target(reply.text.into());
                    ui.set_feedback("".into());
                    ui.set_quick_result_label(
                        if joke {
                            "Original joke"
                        } else {
                            "Language tutor"
                        }
                        .into(),
                    );
                    ui.set_quick_details("".into());
                    ui.set_quick_warnings_summary("".into());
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
