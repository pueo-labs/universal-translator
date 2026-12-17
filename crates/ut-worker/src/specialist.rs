use super::*;

#[derive(Clone, Copy)]
pub(super) enum Specialist {
    Index,
    Hy,
}

pub(super) fn clean_translation(value: &serde_json::Value) -> UtResult<String> {
    let s = strip_ansi_and_thinking(value.as_str().unwrap_or_default());
    if s.trim().is_empty() || s.contains("<think>") || s.contains("<|im_") {
        return Err(UtError::Worker(
            "No complete translation returned. Shorten the input or change models.".into(),
        ));
    }
    Ok(s.trim().into())
}

pub(super) fn hy_prompt(r: &TranslationRequest) -> UtResult<String> {
    let lang = match r.target_lang.as_str() {
        "en" => "English",
        "de" => "German",
        "it" => "Italian",
        "ja" => "Japanese",
        "zh" => "Chinese",
        "es" => "Spanish",
        "fr" => "French",
        "ru" => "Russian",
        "th" => "Thai",
        "ar" => "Arabic",
        "pt" => "Portuguese",
        "ko" => "Korean",
        "hi" => "Hindi",
        "vi" => "Vietnamese",
        "pl" => "Polish",
        "uk" => "Ukrainian",
        _ => {
            return Err(UtError::Usage(
                "Choose a supported Hy-MT3 target language.".into(),
            ));
        }
    };
    let mut guidance = String::new();
    for t in &r.matched_terms {
        if let Some(target) = t.preferred_targets.first() {
            guidance.push_str(&format!("Translate {} as {target}.\n", t.source_term));
        }
        for forbidden in &t.forbidden_targets {
            guidance.push_str(&format!("Avoid {forbidden}.\n"));
        }
    }
    if r.style.formality != "default" {
        guidance.push_str(&format!("Register: {}.\n", r.style.formality));
    }
    if !r.style.instructions.is_empty() {
        guidance.push_str(&r.style.instructions);
        guidance.push('\n');
    }
    if let Some(note) = &r.retry_feedback {
        guidance.push_str(note);
        guidance.push('\n');
    }
    if r.source_wire.contains('<') || r.source_wire.contains('{') {
        guidance.push_str("Keep all formatting tags and placeholders in the translated text.\n");
    }
    Ok(format!(
        "{guidance}Translate the following text into {lang}. Output only the translated text.\n\n{}",
        r.source_wire
    ))
}

impl ManagedLlamaServerGgufBackend {
    pub(super) fn specialist_chat(&self, content: serde_json::Value) -> UtResult<String> {
        let payload = serde_json::json!({"model":"local","messages":[{"role":"user","content":content}],"temperature":0.0,"max_tokens":1024,"stream":false,"cache_prompt":false,"chat_template_kwargs":{"enable_thinking":false}});
        let (status, body) = loopback_http_json(
            self.inner.port,
            "POST",
            "/v1/chat/completions",
            Some(&payload.to_string()),
            Duration::from_secs(180),
            self.inner.api_key.as_deref(),
        )?;
        if status != 200 {
            return Err(UtError::Worker(format!(
                "Local model request failed ({status}). Check the model, runtime and context size."
            )));
        }
        let json: serde_json::Value = serde_json::from_str(&body)?;
        let choice = &json["choices"][0];
        if choice["finish_reason"] != "stop" {
            return Err(UtError::Worker(
                "The model did not finish. Try a shorter passage or smaller image.".into(),
            ));
        }
        clean_translation(&choice["message"]["content"])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refuse_empty_or_unfinished_specialist_text() {
        for bad in ["", "   ", "<|im_start|>user", "<think>unfinished"] {
            assert!(clean_translation(&serde_json::json!(bad)).is_err());
        }
        assert_eq!(
            clean_translation(&serde_json::json!("  Hallo  ")).expect("value"),
            "Hallo"
        );
    }
}
