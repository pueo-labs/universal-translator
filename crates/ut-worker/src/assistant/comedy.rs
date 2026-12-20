//! One premise per project. Keep planning metadata out of the spoken script.
use super::*;
use ut_model_ipc::ComedyFormat;

fn lines(raw: &str, min: usize, max: usize) -> UtResult<Vec<String>> {
    let invalid =
        || UtError::Worker("Incomplete comedy draft. Try a different angle or model.".into());
    let parts: Vec<String> = serde_json::from_str(raw).map_err(|_| invalid())?;
    if !(min..=max).contains(&parts.len()) {
        return Err(invalid());
    }
    let mut out = Vec::new();
    for part in parts {
        let line = part.trim();
        if line.is_empty()
            || line.len() > 600
            || line.chars().any(char::is_control)
            || out.iter().any(|s| s == line)
        {
            return Err(invalid());
        }
        out.push(line.to_owned());
    }
    Ok(out)
}

impl LocalOllamaLoopbackBackend {
    pub(super) fn comedy(
        &self,
        r: &AssistantRequest,
        kind: ComedyFormat,
    ) -> UtResult<AssistantReply> {
        use ComedyFormat::*;
        let brief = json!({"required_phrase":r.keep,"material":r.input,"source":r.source,"target":r.target,"audience":r.audience,"feedback":r.feedback,"previous":r.previous});
        let mut user = json!({"role":"user","content":brief.to_string()});
        if let Some(png) = &r.image {
            user["images"] = json!([png]);
        }
        let ask = |instruction: &str, user: &Value, min: usize, max: usize| {
            let local = if r.target.split('-').next() == Some("ja") {
                "日本語の話し言葉で。元の出来事の因果関係を逆にしない。聞き手の思い込みを利用して、最後の一言で意味をひっくり返す。「みんな笑った」と書かず、オチを説明しない。会話ならツッコミは短く。"
            } else {
                ""
            };
            let system = format!(
                "Write original comedy in the target language for this specific room. If required_phrase is nonempty include it verbatim in the script. Keep the narrator's register, material details and numbers. Invent comic consequences, never claims or quotes about real people. No stereotypes or forced dialect. Use conversational Japanese for ja unless requested otherwise. Return a JSON array of strings without numbering or markup. {instruction} {local} {BOUNDARY}"
            );
            let schema =
                json!({"type":"array","minItems":min,"maxItems":max,"items":{"type":"string"}});
            let raw = self.chat(
                &[json!({"role":"system","content":system}), user.clone()],
                Some(schema),
                0.65,
            )?;
            lines(&raw, min, max)
        };
        let (instruction, min, max) = match kind {
            Angles => (
                "Pitch three different one-sentence angles on a specific detail. Try a mistaken assumption, absurd consequence and reversal.",
                3,
                3,
            ),
            Adapt => (
                "Recreate the effect of the source joke for this room. Replace wordplay that cannot travel. Only spoken lines. End on the surprise.",
                1,
                4,
            ),
            Dialogue => (
                "Write six short alternating spoken lines for peers A and B. A misreads something specific, B reacts, A doubles down, B undercuts the premise. No names, speaker labels or directions.",
                6,
                6,
            ),
            Minute | Set => (
                "Plan five connected beats in five short sentences: mistaken assumption, reveal, escalation, attempted solution, callback that changes the meaning of the opener. Preserve facts. This is a private outline.",
                5,
                5,
            ),
        };
        let plan = ask(instruction, &user, min, max)?;
        let mut steps = vec!["Draft".into()];
        let script = match kind {
            Dialogue => plan
                .iter()
                .enumerate()
                .map(|(i, s)| format!("{}: {}", if i % 2 == 0 { "A" } else { "B" }, s))
                .collect::<Vec<_>>()
                .join("\n"),
            Angles => plan.join("\n\n"),
            Adapt => plan.join("\n"),
            Minute | Set => {
                let count = if kind == Set { 5 } else { 1 };
                let mut parts = Vec::new();
                for (i, beat) in plan.iter().take(count).enumerate() {
                    let task = if count == 1 {
                        "Perform the entire outline in a single minute.".to_owned()
                    } else {
                        format!(
                            "Perform ONLY part {} of 5, expanding this beat with new related jokes for about one minute: {}. Continue the existing story without repeating earlier material. Save later reveals for later parts.",
                            i + 1,
                            beat
                        )
                    };
                    let context = json!({"brief":brief,"outline":plan,"opening":parts.first().and_then(|s:&String|s.lines().next()),"previous_ending":parts.last().and_then(|s|s.lines().last())});
                    user["content"] = json!(context.to_string());
                    let prompt = format!(
                        "{task} Write exactly 8 short spoken lines in first person, about 220 Japanese characters or 110 English words total. Each line adds a new image or turn. No titles, stage directions, speaker names, explanations or summaries. Land the final punchline on the last words."
                    );
                    let check = |draft: Vec<String>| {
                        if parts
                            .iter()
                            .any(|p| p.lines().last() == draft.last().map(String::as_str))
                        {
                            return Err(UtError::Worker(
                                "Repeated ending. Revise the premise or try another model.".into(),
                            ));
                        }
                        if i == 0 && !draft.iter().any(|line| line.contains(&r.keep)) {
                            return Err(UtError::Worker(
                                "Missing required phrase in opening.".into(),
                            ));
                        }
                        Ok(draft)
                    };
                    let draft = match ask(&prompt, &user, 8, 8).and_then(check) {
                        Ok(draft) => draft,
                        Err(UtError::Worker(reason))
                            if reason.starts_with("Repeated ending")
                                || reason.starts_with("Missing required")
                                || reason.starts_with("Incomplete") =>
                        {
                            steps.push(format!("Retry part {}", i + 1));
                            ask(&format!("{prompt} Rewrite with a different ending. Use brief.required_phrase exactly. Keep every line distinct and under 30 Japanese characters or 15 words."),&user,8,8).and_then(check)?
                        }
                        Err(e) => return Err(e),
                    };
                    parts.push(draft.join("\n"));
                    steps.push(format!("Part {}", i + 1));
                }
                parts.join("\n\n")
            }
        };
        if !script.contains(&r.keep) {
            return Err(UtError::Worker("Draft omitted the required phrase. Try a shorter phrase or revise the audience brief.".into()));
        }
        if script.len() > 16000 {
            return Err(UtError::Worker("Set too long. Try shorter lines.".into()));
        }
        Ok(AssistantReply {
            text: script,
            steps,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_malformed_or_repeated_lines() {
        for text in [
            "{}",
            "[]",
            r#"["A","A "]"#,
            r#"["a\nb","c"]"#,
            r#"[" ","b"]"#,
        ] {
            assert!(lines(text, 2, 3).is_err());
        }
        assert_eq!(
            lines(r#"[" あ ","い"]"#, 2, 2).expect("valid comedy fixture"),
            ["あ", "い"]
        );
    }
}
