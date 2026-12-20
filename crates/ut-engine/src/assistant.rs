//! Explicit, disposable creative and teaching turns. No translation memory writes.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
pub use ut_model_ipc::{AssistantReply, AssistantRequest, ComedyFormat, Purpose, TutorTools};

pub fn file_text(path: &Path) -> UtResult<String> {
    let text = match ext_lower(path).as_str() {
        "docx" | "pptx" | "xlsx" => {
            let (_, segments, _) =
                extract_segments_stream(File::open(path)?, &OoxmlPolicy::default())?;
            let mut text = String::new();
            for seg in segments {
                text.push_str(&seg.source_plain);
                text.push('\n');
                if text.len() > 6000 {
                    break;
                }
            }
            text
        }
        "txt" | "srt" | "vtt" | "md" | "html" | "htm" | "csv" | "json" | "ftl" | "po" | "xml"
        | "mf2" | "arb" => {
            let mut buf = String::new();
            File::open(path)?.take(6004).read_to_string(&mut buf)?;
            buf
        }
        _ => {
            return Err(UtError::Usage(
                "Provide an image, editable document, transcript or text.".into(),
            ));
        }
    };
    if text.len() > 6000 {
        return Err(UtError::Usage(
            "Paste a shorter excerpt, up to 6,000 UTF-8 bytes.".into(),
        ));
    }
    Ok(text)
}

pub fn picture(bytes: &[u8]) -> UtResult<String> {
    vision::validate_png(bytes)?;
    Ok(STANDARD.encode(bytes))
}

pub fn run(
    req: AssistantRequest,
    backend: &str,
    worker: &Path,
    cancel: &CancelToken,
) -> UtResult<AssistantReply> {
    req.tools.validate(req.purpose)?;
    if !backend.starts_with("ollama:") || backend.to_ascii_lowercase().contains("cloud") {
        return Err(UtError::Usage("Choose an installed local Ollama chat model. Use Find models to see available choices.".into()));
    }
    ut_core::validate_lang_code(&req.source, true)?;
    ut_core::validate_lang_code(&req.target, false)?;
    if req.keep.len() > 128
        || req.keep.chars().any(char::is_control)
        || (!req.keep.is_empty() && !matches!(req.purpose, Purpose::Comedy(_)))
        || req.input.len() > 6000
        || req.previous.len()
            > if matches!(req.purpose, Purpose::Comedy(_)) {
                16000
            } else {
                4000
            }
        || req.audience.len() > 512
        || req.feedback.len() > 1024
        || req.input.trim().is_empty() && req.image.is_none()
    {
        return Err(UtError::Usage(
            "Choose a short passage or image and a brief request.".into(),
        ));
    }
    if req.purpose != Purpose::Tutor && req.audience.trim().is_empty() {
        return Err(UtError::Usage(
            "Describe the audience and place for your joke.".into(),
        ));
    }
    if cancel.is_cancelled() {
        return Err(UtError::Cancelled);
    }
    let config = resolve_worker_config(worker, backend, &req.source, &req.target)?;
    WorkerSupervisor::spawn_cancellable(&config, cancel)?.assist(req, cancel)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_or_cancelled_requests_cannot_start_workers() {
        let cancel = CancelToken::new();
        let mut req = AssistantRequest {
            keep: String::new(),
            source: "auto".into(),
            target: "fr-CA".into(),
            input: "text".into(),
            audience: String::new(),
            previous: String::new(),
            feedback: String::new(),
            image: None,
            tools: TutorTools::default(),
            purpose: Purpose::Joke,
        };
        let p = Path::new("never");
        for backend in ["fake", "index:q4", "ollama:x-cloud", "ollama:test"] {
            assert!(matches!(
                run(req.clone(), backend, p, &cancel),
                Err(UtError::Usage(_))
            ));
        }
        req.audience = "Québec".into();
        cancel.cancel();
        assert!(matches!(
            run(req.clone(), "ollama:test", p, &cancel),
            Err(UtError::Cancelled)
        ));
        req.feedback = "x".repeat(1025);
        assert!(matches!(
            run(req, "ollama:test", p, &cancel),
            Err(UtError::Usage(_))
        ));
        assert!(picture(b"unknown").is_err());
        assert!(file_text(Path::new("test.exe")).is_err());
    }
}
