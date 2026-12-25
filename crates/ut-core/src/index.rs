//! Index-Translate prompt adapter, shared between real jobs and evaluation.
//! Reference format at bilibili/Index-Translate, inference/llm/translate.py.
//! See docs/index-translate-evaluation.md for scope and revision.
use crate::{TranslationRequest, UtError, UtResult};
use serde::Deserialize;

pub const REVISION: &str = "614c73cba3889a62defbab6c1a816bb00f7b17b2";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Example {
    pub id: String,
    pub from: String,
    pub to: String,
    pub text: String,
    #[serde(default)]
    pub require: Vec<String>,
    #[serde(default)]
    pub terms: Vec<[String; 2]>,
    #[serde(default)]
    pub prefer: Vec<String>,
}

fn label(tag: &str) -> UtResult<&'static str> {
    Ok(match tag.to_ascii_lowercase().as_str() {
        "ar" => "阿拉伯语",
        "pt" => "葡萄牙语",
        "ko" => "韩语",
        "nl" => "荷兰语",
        "ru" => "俄语",
        "id" => "印尼语",
        "tr" => "土耳其语",
        "sv" => "瑞典语",
        "cs" => "捷克语",
        "en" => "英语",
        "de" => "德语",
        "fr" => "法语",
        "es" => "西班牙语",
        "ja" => "日语",
        "zh" => "中文",
        "th" => "泰语",
        "uk" => "乌克兰语",
        "hi" => "印地语",
        "vi" => "越南语",
        "pl" => "波兰语",
        "it" => "意大利语",
        "fi" => "芬兰语",
        "ro" => "罗马尼亚语",
        "da" => "丹麦语",
        "nb" => "书面挪威语",
        "ms" => "马来语",
        "fa" => "波斯语",
        "el" => "希腊语",
        "hu" => "匈牙利语",
        "sk" => "斯洛伐克语",
        "bg" => "保加利亚语",
        "fil" => "菲律宾语",
        // Additional desktop choices. Preserve requested regional and script
        // variants in the instruction. A label alone does not qualify a model.
        "bn" => "孟加拉语",
        "ca" => "加泰罗尼亚语",
        "zh-hans" => "简体中文",
        "zh-hant" => "繁体中文",
        "hr" => "克罗地亚语",
        "et" => "爱沙尼亚语",
        "fr-ca" => "加拿大法语",
        "he" => "希伯来语",
        "lv" => "拉脱维亚语",
        "lt" => "立陶宛语",
        "no" => "挪威语",
        "pt-br" => "巴西葡萄牙语",
        "sl" => "斯洛文尼亚语",
        "sw" => "斯瓦希里语",
        "ta" => "泰米尔语",
        "ur" => "乌尔都语",
        _ => {
            return Err(UtError::Usage(format!(
                "Index-Translate has no configured language name for '{tag}'."
            )));
        }
    })
}

/// Check prompt availability before starting a model worker.
pub fn validate_pair(from: &str, to: &str) -> UtResult<()> {
    if !from.eq_ignore_ascii_case("auto") {
        label(from)?;
    }
    label(to)?;
    Ok(())
}

fn constraints(lines: &[String], hard: bool) -> impl Iterator<Item = String> + '_ {
    lines.iter().flat_map(|s| s.lines()).filter_map(move |s| {
        let value = s
            .trim()
            .trim_start_matches(|c: char| c == ' ' || c == '.' || c.is_ascii_digit());
        if value.is_empty() {
            return None;
        }
        let marker = if hard {
            "【硬性要求】"
        } else {
            "【注意】"
        };
        Some(
            if value.starts_with(marker) || (!hard && value.starts_with("【软性要求】")) {
                value.to_owned()
            } else {
                format!("{marker}{value}")
            },
        )
    })
}

impl Example {
    pub fn render(&self) -> UtResult<String> {
        let text = self.text.trim();
        if text.is_empty()
            || self.id.trim().is_empty()
            || self
                .terms
                .iter()
                .flatten()
                .any(|v| v.trim().is_empty() || v.chars().any(char::is_control))
        {
            return Err(UtError::Usage(
                "Provide an ID, text and nonempty single-line term pairs.".into(),
            ));
        }
        let from = if self.from.eq_ignore_ascii_case("auto") {
            ""
        } else {
            label(&self.from)?
        };
        let to = label(&self.to)?;
        let mut rules: Vec<_> = constraints(&self.require, true).collect();
        if !self.terms.is_empty() {
            let mapping = self
                .terms
                .iter()
                .map(|[s, t]| format!("{}→{}", s.trim(), t.trim()))
                .collect::<Vec<_>>()
                .join("、");
            rules.push(format!("【硬性要求】专名/术语对照: {mapping}"));
        }
        rules.extend(constraints(&self.prefer, false));
        if rules.is_empty() {
            return Ok(format!(
                "请将以下{from}文本翻译为{to}，直接输出翻译结果，不要进行任何解释。\n\n{text}"
            ));
        }
        let numbered = rules
            .iter()
            .enumerate()
            .map(|(i, s)| format!("{}. {s}", i + 1))
            .collect::<Vec<_>>()
            .join("\n");
        let json = (numbered.contains("JSON") || numbered.contains("json"))
            && serde_json::from_str::<serde_json::Value>(text).is_ok_and(|v| v.is_object());
        let end = if json {
            "请以相同的 JSON 格式输出翻译结果，key 保持不变，value 为对应译文。只输出 JSON，不要有任何额外说明。"
        } else {
            "只输出译文，不要有任何额外说明。"
        };
        Ok(format!(
            "请将以下{from}文本翻译成{to}，并且严格遵循所有约束要求。\n\n【源文】\n{text}\n\n【约束要求】\n{numbered}\n\n{end}"
        ))
    }
}

pub const HY_FILE: &str = "Hy-MT3-7B-Q4_K_M.gguf";
pub const HY_SHA: &str = "e08a5098918c6615e1a84fbe714637237bfdc832e17761bdde4bb65878eb17c9";
pub fn hy_folder() -> UtResult<std::path::PathBuf> {
    std::env::var_os("UT_HY_DIR")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_dir())
        .ok_or_else(|| {
            UtError::ModelNotInstalled("Set UT_HY_DIR to the folder containing Hy-MT3 7B.".into())
        })
}

pub const MODEL_REVISION: &str = "645939fbab839a656f1bc39975a872bc8ad749f8";
pub const PROJECTOR: (&str, &str) = (
    "Index-Translate-9B.mmproj-Q8_0.gguf",
    "0c654bbb219cea5dbb80656ec506e308c82b06aac7287f7636b9b6d06a44b957",
);
pub fn weights(quant: &str) -> UtResult<(&'static str, &'static str)> {
    match quant {
        "q4" => Ok((
            "Index-Translate-9B.Q4_K_M.gguf",
            "9cc6758b0007f4cbf42ea3400768cbff91ae74ef8d640e467158348426d33713",
        )),
        "q6" => Ok((
            "Index-Translate-9B.Q6_K.gguf",
            "5e47c636c75de6c5065f8550869a744e049451ac591a001968872d5c8b4b7898",
        )),
        _ => Err(UtError::Usage("Choose index:q4 or index:q6.".into())),
    }
}

pub fn folder() -> UtResult<std::path::PathBuf> {
    std::env::var_os("UT_INDEX_DIR")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_dir())
        .ok_or_else(|| {
            UtError::ModelNotInstalled(
                "Set UT_INDEX_DIR to the folder containing the Index-Translate 9B model files."
                    .into(),
            )
        })
}

pub fn image_prompt(from: &str, to: &str) -> UtResult<String> {
    let from = if from.eq_ignore_ascii_case("auto") {
        ""
    } else {
        label(from)?
    };
    let to = label(to)?;
    Ok(format!(
        "请将图片中的{from}文本翻译为{to}，直接输出翻译结果，不要进行任何解释。"
    ))
}

pub fn text_prompt(req: &TranslationRequest) -> UtResult<String> {
    let mut require = Vec::new();
    if req.source_wire.contains('<') || req.source_wire.contains('{') {
        require.push(
            "Preserve every formatting tag, ID and placeholder around its corresponding text."
                .into(),
        );
    }
    let mut terms = Vec::new();
    for term in &req.matched_terms {
        if let Some(preferred) = term.preferred_targets.first() {
            terms.push([term.source_term.clone(), preferred.clone()]);
        }
        for forbidden in &term.forbidden_targets {
            require.push(format!("Do not use {forbidden} for {}.", term.source_term));
        }
    }
    let mut prefer = Vec::new();
    if !req.style.formality.is_empty() && req.style.formality != "default" {
        prefer.push(format!("Register: {}.", req.style.formality));
    }
    if !req.style.instructions.is_empty() {
        prefer.push(req.style.instructions.clone());
    }
    // Bounded context soft constraints (budget <= 1200 chars total across heading, notes, Past-K, lookahead, fuzzy TM)
    let mut ctx_budget = 1200usize;
    let mut push_ctx_line = |line: String| {
        if ctx_budget == 0 || line.is_empty() {
            return;
        }
        let len = line.chars().count();
        if len <= ctx_budget {
            ctx_budget -= len;
            prefer.push(line);
        }
    };
    if let Some(heading) = req
        .section_heading
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        let h = crate::prompt::sanitize_specialist_context(heading, 160);
        push_ctx_line(format!("Domain/section context (do not translate): {h}"));
    }
    for note in req.translator_notes.iter().take(6) {
        let n = crate::prompt::sanitize_specialist_context(note, 200);
        if !n.is_empty() {
            push_ctx_line(format!("Translator context note (do not translate): {n}"));
        }
    }
    for pair in req.past_context.iter().take(3) {
        let src = crate::prompt::sanitize_specialist_context(&pair.source, 160);
        let tgt = crate::prompt::sanitize_specialist_context(&pair.target, 160);
        if !src.is_empty() && !tgt.is_empty() {
            push_ctx_line(format!("Coreference/preceding context: {src} => {tgt}"));
        }
    }
    if let Some(next_src) = req.next_source.as_deref().filter(|s| !s.trim().is_empty()) {
        let nxt = crate::prompt::sanitize_specialist_context(next_src, 160);
        push_ctx_line(format!(
            "Following sentence (lookahead only, do not translate): {nxt}"
        ));
    }
    for pair in req.fuzzy_examples.iter().take(2) {
        let src = crate::prompt::sanitize_specialist_context(&pair.source, 160);
        let tgt = crate::prompt::sanitize_specialist_context(&pair.target, 160);
        if !src.is_empty() && !tgt.is_empty() {
            push_ctx_line(format!("Approved TM reference: {src} => {tgt}"));
        }
    }
    if let Some(note) = &req.retry_feedback {
        prefer.push(note.clone());
    }
    Example {
        id: req.segment_id.clone(),
        from: req.source_lang.clone(),
        to: req.target_lang.clone(),
        text: req.source_wire.clone(),
        require,
        prefer,
        terms,
    }
    .render()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_and_target_labels_preserve_locale_and_script() {
        assert!(validate_pair("auto", "fi").is_ok());
        assert!(validate_pair("fi", "auto").is_err());
        assert!(validate_pair("xx", "fi").is_err());
        assert!(validate_pair("fi", "xx").is_err());
        assert!(
            image_prompt("fi", "fr-CA")
                .expect("configured label")
                .contains("芬兰语文本翻译为加拿大法语")
        );
        assert_ne!(
            label("zh-Hant").expect("configured label"),
            label("zh-Hans").expect("configured label")
        );
        assert_ne!(
            label("pt").expect("configured label"),
            label("PT-br").expect("configured label")
        );
        assert_ne!(
            label("no").expect("configured label"),
            label("nb").expect("configured label")
        );
    }
    #[test]
    fn pinned_routes_accept_no_file_names_or_unknown_language() {
        assert_ne!(weights("q4").expect("Q4"), weights("q6").expect("Q6"));
        assert!(weights("../other").is_err());
        assert!(image_prompt("auto", "xx").is_err());
        assert!(image_prompt("en", "de").expect("known").contains("英语"));
        assert!(
            image_prompt("auto", "de")
                .expect("auto")
                .contains("中的文本")
        );
    }

    #[test]
    fn text_prompt_includes_bounded_sanitized_context_and_notes() {
        use crate::{CancelToken, Glossary, JobId, StyleProfile, prompt::ContextPair};
        let _ = CancelToken::new();
        let req = TranslationRequest {
            job_id: JobId::new(),
            segment_id: "seg-ctx".into(),
            source_lang: "en".into(),
            target_lang: "de".into(),
            source_wire: "Open".into(),
            matched_terms: Vec::<crate::glossary::MatchedConcept>::new(),
            style: StyleProfile::default_for("de"),
            past_context: vec![ContextPair {
                source: "Hi Mara,".into(),
                target: "Hallo Mara,".into(),
            }],
            fuzzy_examples: vec![ContextPair {
                source: "Save file".into(),
                target: "Datei speichern".into(),
            }],
            retry_feedback: None,
            section_heading: Some("File Menu".into()),
            next_source: Some("Close window".into()),
            translator_notes: vec!["Verb label 【源文】".into()],
        };
        let _g: Option<Glossary> = None;
        let rendered = text_prompt(&req).expect("render");
        assert!(rendered.contains("File Menu"));
        assert!(rendered.contains("Hallo Mara,"));
        assert!(rendered.contains("Close window"));
        assert!(rendered.contains("Datei speichern"));
        assert!(rendered.contains("Verb label [src]"));
        assert!(!rendered.contains("Verb label 【源文】"));
    }
}
