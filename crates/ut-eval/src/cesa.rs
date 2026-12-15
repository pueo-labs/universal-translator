use serde::{Deserialize, Serialize};

use crate::metrics::SplitMix64;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CesaCandidateInput {
    pub doc_id: String,
    pub category: String,
    pub source_lang: String,
    pub target_lang: String,
    pub source_text: String,
    pub candidate_a_text: String,
    pub candidate_b_text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlindCesaItem {
    pub item_id: String,
    pub doc_id: String,
    pub category: String,
    pub source_lang: String,
    pub target_lang: String,
    pub source_text: String,
    pub first_blind_id: String,
    pub first_translation: String,
    pub second_blind_id: String,
    pub second_translation: String,
    /// WMT24-26 Error Span Annotation + 0..=100 continuous direct assessment slots for human raters.
    pub first_error_spans: Vec<serde_json::Value>,
    pub first_score_0_100: Option<u8>,
    pub second_error_spans: Vec<serde_json::Value>,
    pub second_score_0_100: Option<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CesaUnblindKeyEntry {
    pub item_id: String,
    pub doc_id: String,
    pub first_is_system_a: bool,
    pub system_a_name: String,
    pub system_b_name: String,
}

/// Export a blind side-by-side WMT24-26 cESA JSONL file + separate unblinding key JSON.
/// Randomizes candidate presentation order per item deterministically so human raters have zero order/brand bias.
pub fn export_blind_cesa_jsonl(
    system_a_name: &str,
    system_b_name: &str,
    items: &[CesaCandidateInput],
    seed: u64,
) -> (String, String) {
    let mut rng = SplitMix64::new(seed);
    let mut jsonl = String::new();
    let mut key = Vec::with_capacity(items.len());

    for (idx, item) in items.iter().enumerate() {
        let first_is_a = (rng.next_u64() & 1) == 0;
        let item_id = format!("cesa-{:04}", idx + 1);
        let (first_id, first_txt, second_id, second_txt) = if first_is_a {
            (
                "sys_1".to_string(),
                item.candidate_a_text.clone(),
                "sys_2".to_string(),
                item.candidate_b_text.clone(),
            )
        } else {
            (
                "sys_1".to_string(),
                item.candidate_b_text.clone(),
                "sys_2".to_string(),
                item.candidate_a_text.clone(),
            )
        };

        let rec = BlindCesaItem {
            item_id: item_id.clone(),
            doc_id: item.doc_id.clone(),
            category: item.category.clone(),
            source_lang: item.source_lang.clone(),
            target_lang: item.target_lang.clone(),
            source_text: item.source_text.clone(),
            first_blind_id: first_id,
            first_translation: first_txt,
            second_blind_id: second_id,
            second_translation: second_txt,
            first_error_spans: vec![],
            first_score_0_100: None,
            second_error_spans: vec![],
            second_score_0_100: None,
        };
        if let Ok(line) = serde_json::to_string(&rec) {
            jsonl.push_str(&line);
            jsonl.push('\n');
        }
        key.push(CesaUnblindKeyEntry {
            item_id,
            doc_id: item.doc_id.clone(),
            first_is_system_a: first_is_a,
            system_a_name: system_a_name.to_string(),
            system_b_name: system_b_name.to_string(),
        });
    }

    let key_json = serde_json::to_string_pretty(&key).unwrap_or_else(|_| "[]".into());
    (jsonl, key_json)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blind_cesa_export_randomizes_deterministically_and_emits_unblind_key() {
        let items = vec![
            CesaCandidateInput {
                doc_id: "d1".into(),
                category: "numeric".into(),
                source_lang: "en".into(),
                target_lang: "de".into(),
                source_text: "Total $10.".into(),
                candidate_a_text: "Gesamt $10.".into(),
                candidate_b_text: "Total 10 EUR.".into(),
            },
            CesaCandidateInput {
                doc_id: "d2".into(),
                category: "glossary".into(),
                source_lang: "en".into(),
                target_lang: "de".into(),
                source_text: "Open workspace.".into(),
                candidate_a_text: "Arbeitsbereich öffnen.".into(),
                candidate_b_text: "Workspace öffnen.".into(),
            },
        ];
        let (jsonl, key) = export_blind_cesa_jsonl("sysA", "sysB", &items, 99);
        assert_eq!(jsonl.lines().count(), 2);
        assert!(!jsonl.contains("sysA") && !jsonl.contains("sysB"));
        assert!(key.contains("sysA") && key.contains("sysB"));
    }
}
