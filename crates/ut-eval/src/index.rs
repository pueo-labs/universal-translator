//! Offline prompt comparison only. No server, model choice or inference.
//! Reference format at bilibili/Index-Translate, inference/llm/translate.py.
//! See docs/index-translate-evaluation.md for scope and revision.
use serde::Deserialize;
use ut_core::{UtError, UtResult};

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
        _ => {
            return Err(UtError::Usage(format!(
                "No qualified evaluation label for '{tag}'."
            )));
        }
    })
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

pub fn render_set(data: &[u8]) -> UtResult<serde_json::Value> {
    let examples: Vec<Example> = serde_json::from_slice(data)?;
    if examples.is_empty() || examples.len() > 256 {
        return Err(UtError::Usage("Use 1 to 256 examples.".into()));
    }
    let mut seen = std::collections::HashSet::new();
    let mut cases = Vec::new();
    for example in &examples {
        if !seen.insert(&example.id) {
            return Err(UtError::Usage("Provide distinct example IDs.".into()));
        }
        let prompt = example.render()?;
        cases.push(serde_json::json!({"id":example.id,"from":example.from,"to":example.to,
            "prompt_sha256":ut_core::sha256_str(&prompt),"messages":[{"role":"user","content":prompt}]}));
    }
    Ok(
        serde_json::json!({"schema_version":1,"revision":REVISION,"temperature":0,
        "chat_template_kwargs":{"enable_thinking":false},"cases":cases}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plain_and_inst_trans_do_not_share_constraints() {
        let data = r#"[{"id":"one","from":"auto","to":"de","text":"  Gate 7  "},
          {"id":"two","from":"en","to":"de","text":"Same gate","terms":[["gate","Tor"]],
           "require":["1. Keep tags\n2. 【硬性要求】Keep units"],"prefer":["Be brief",""]}]"#;
        let report = render_set(data.as_bytes()).expect("render");
        assert_eq!(report["chat_template_kwargs"]["enable_thinking"], false);
        let prompt = |i: usize| {
            report["cases"][i]["messages"][0]["content"]
                .as_str()
                .expect("prompt")
        };
        assert!(prompt(0).ends_with("\n\nGate 7") && !prompt(0).contains("【"));
        assert!(prompt(1).contains("【源文】\nSame gate\n\n【约束要求】\n1. 【硬性要求】Keep tags\n2. 【硬性要求】Keep units\n3. 【硬性要求】专名/术语对照: gate→Tor\n4. 【注意】Be brief"));
        assert!(render_set(b"[]").is_err());
    }

    #[test]
    fn json_suffix_needs_both_a_rule_and_an_object() {
        let mut e: Example = serde_json::from_str(
            r#"{"id":"json","from":"de","to":"en","text":"{}","require":["Keep JSON"]}"#,
        )
        .expect("case");
        assert!(e.render().expect("valid").contains("key"));
        e.text = "[]".into();
        assert!(!e.render().expect("array").contains("key"));
        e.to = "xx".into();
        assert!(e.render().is_err());
    }
}
