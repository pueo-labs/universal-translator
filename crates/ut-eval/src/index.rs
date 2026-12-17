pub use ut_core::index::{Example, REVISION};
use ut_core::{UtError, UtResult};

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
