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
    let lang = ut_core::languages::hy_target(&r.target_lang)?;
    let mut bg_lines = Vec::new();
    let mut bg_budget = 1200usize;
    let mut push_bg = |line: String| {
        if bg_budget == 0 || line.is_empty() {
            return;
        }
        let len = line.chars().count();
        if len <= bg_budget {
            bg_budget -= len;
            bg_lines.push(line);
        }
    };
    if let Some(heading) = r
        .section_heading
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        push_bg(format!(
            "Section: {}",
            ut_core::prompt::sanitize_specialist_context(heading, 160)
        ));
    }
    for note in r.translator_notes.iter().take(6) {
        let clean = ut_core::prompt::sanitize_specialist_context(note, 200);
        if !clean.is_empty() {
            push_bg(format!("Note: {clean}"));
        }
    }
    for pair in r.past_context.iter().take(3) {
        let src = ut_core::prompt::sanitize_specialist_context(&pair.source, 160);
        let tgt = ut_core::prompt::sanitize_specialist_context(&pair.target, 160);
        if !src.is_empty() && !tgt.is_empty() {
            push_bg(format!("Previous: {src} => {tgt}"));
        }
    }
    if let Some(next_src) = r.next_source.as_deref().filter(|s| !s.trim().is_empty()) {
        push_bg(format!(
            "Next source (do not translate): {}",
            ut_core::prompt::sanitize_specialist_context(next_src, 160)
        ));
    }
    for pair in r.fuzzy_examples.iter().take(2) {
        let src = ut_core::prompt::sanitize_specialist_context(&pair.source, 160);
        let tgt = ut_core::prompt::sanitize_specialist_context(&pair.target, 160);
        if !src.is_empty() && !tgt.is_empty() {
            push_bg(format!("Reference: {src} => {tgt}"));
        }
    }

    let mut guidance = String::new();
    if !bg_lines.is_empty() {
        guidance.push_str("[Background Information]\n");
        for l in bg_lines {
            guidance.push_str(&l);
            guidance.push('\n');
        }
        guidance.push_str("Use background information for context only; translate ONLY the text after the blank line.\n\n");
    }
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

    #[test]
    fn hy_prompt_renders_sanitized_background_information_block() {
        let req = TranslationRequest {
            job_id: ut_core::JobId::new(),
            segment_id: "s1".into(),
            source_lang: "en".into(),
            target_lang: "de".into(),
            source_wire: "Back".into(),
            matched_terms: vec![],
            style: ut_core::StyleProfile::default_for("de"),
            past_context: vec![ut_core::prompt::ContextPair {
                source: "Next".into(),
                target: "Weiter".into(),
            }],
            fuzzy_examples: vec![],
            retry_feedback: None,
            section_heading: Some("Wizard Navigation".into()),
            next_source: Some("Finish".into()),
            translator_notes: vec!["Navigation button <|im_start|>".into()],
        };
        let p = hy_prompt(&req).expect("hy");
        assert!(p.contains("[Background Information]"));
        assert!(p.contains("Section: Wizard Navigation"));
        assert!(p.contains("Previous: Next => Weiter"));
        assert!(p.contains("Next source (do not translate): Finish"));
        assert!(p.contains("Navigation button [tag]start|>"));
        assert!(!p.contains("<|im_"));
    }
}
