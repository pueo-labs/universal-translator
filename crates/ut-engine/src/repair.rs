//! Verifier-guided self-repair and document-level discourse coherence checks.
//!
//! Pairs deterministic QA/binding/glossary verifiers with bounded targeted repair passes
//! (accepting a repaired draft strictly only when blocking/total violations decrease)
//! and tracks proper-noun and approved-term consistency across multi-segment documents.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation;
use ut_core::{
    Glossary, QaConfig, SegmentIr, Severity, UtResult, Warning, WarningCode, check_segment_qa,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepairConfig {
    /// Maximum repair attempts after initial QA flags actionable issues (clamped to `1..=2`).
    pub max_attempts: usize,
}

impl Default for RepairConfig {
    fn default() -> Self {
        Self { max_attempts: 2 }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepairReceipt {
    pub attempted: bool,
    pub attempts: usize,
    pub accepted: bool,
    pub before_warnings: usize,
    pub after_warnings: usize,
    pub counter_evidence: Vec<String>,
    pub final_text: String,
}

/// Convert deterministic QA, binding, modality, and glossary warnings into explicit,
/// non-moralizing repair directives for a single focused retry pass.
pub fn build_repair_counter_evidence(warnings: &[Warning]) -> Vec<String> {
    let mut out = Vec::new();
    for w in warnings {
        let actionable = matches!(
            w.code,
            WarningCode::BindingMismatch
                | WarningCode::PolarityShift
                | WarningCode::NumberMismatch
                | WarningCode::CurrencyMutation
                | WarningCode::UnitMutation
                | WarningCode::DateMismatch
                | WarningCode::GlossaryForbidden
                | WarningCode::GlossaryMissing
                | WarningCode::UnmatchedPlaceholder
                | WarningCode::UrlOrCodeMismatch
                | WarningCode::PunctuationImbalance
        );
        if actionable {
            out.push(format!("[{:?}] {}", w.code, w.message));
        }
    }
    out
}

fn score_warnings(warnings: &[Warning]) -> (usize, usize) {
    let blocking = warnings
        .iter()
        .filter(|w| w.severity == Severity::Blocking)
        .count();
    (blocking, warnings.len())
}

/// Run `check_segment_qa` on `initial_tgt` and, if actionable warnings occur, invoke
/// `generate_repair(previous_text, counter_evidence)` up to `repair_cfg.max_attempts` times.
/// A repair candidate is accepted strictly only if `(blocking_count, total_warnings)` improves.
pub fn verifier_guided_repair<F>(
    src: &SegmentIr,
    initial_tgt: &SegmentIr,
    cfg: &QaConfig,
    glossary: Option<&Glossary>,
    repair_cfg: &RepairConfig,
    mut generate_repair: F,
) -> UtResult<(SegmentIr, RepairReceipt)>
where
    F: FnMut(&str, &[String]) -> UtResult<SegmentIr>,
{
    let initial_report = check_segment_qa(src, initial_tgt, glossary, None, cfg);
    let directives = build_repair_counter_evidence(&initial_report.warnings);
    let before_count = initial_report.warnings.len();
    let mut best_ir = initial_tgt.clone();
    let mut best_score = score_warnings(&initial_report.warnings);

    if directives.is_empty() {
        return Ok((
            best_ir.clone(),
            RepairReceipt {
                attempted: false,
                attempts: 0,
                accepted: true,
                before_warnings: before_count,
                after_warnings: before_count,
                counter_evidence: Vec::new(),
                final_text: best_ir.plain_text(),
            },
        ));
    }

    let max_tries = repair_cfg.max_attempts.clamp(1, 2);
    let mut attempts = 0usize;
    let mut accepted = false;
    let mut current_directives = directives.clone();

    for _ in 0..max_tries {
        attempts += 1;
        let cand_ir = generate_repair(&best_ir.plain_text(), &current_directives)?;
        let cand_report = check_segment_qa(src, &cand_ir, glossary, None, cfg);
        let cand_score = score_warnings(&cand_report.warnings);
        if cand_score < best_score && cand_score.0 <= best_score.0 {
            best_score = cand_score;
            best_ir = cand_ir;
            accepted = true;
            current_directives = build_repair_counter_evidence(&cand_report.warnings);
            if best_score.1 == 0 || current_directives.is_empty() {
                break;
            }
        } else {
            break;
        }
    }

    Ok((
        best_ir.clone(),
        RepairReceipt {
            attempted: true,
            attempts,
            accepted,
            before_warnings: before_count,
            after_warnings: best_score.1,
            counter_evidence: directives,
            final_text: best_ir.plain_text(),
        },
    ))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscourseWarning {
    pub segment_index: usize,
    pub source_term: String,
    pub previous_target: String,
    pub current_target: String,
    pub message: String,
}

/// Tracks expected TKG/glossary terms and proper nouns across adjacent document segments
/// so terminology and entity renderings remain coherent across paragraphs and slides.
#[derive(Debug, Default, Clone)]
pub struct DiscourseTracker {
    seeded_terms: BTreeMap<String, String>,
    first_seen_entity: BTreeMap<String, (String, usize)>,
}

impl DiscourseTracker {
    pub fn seed_term(&mut self, source_term: impl Into<String>, target_term: impl Into<String>) {
        let s = source_term.into().trim().to_string();
        let t = target_term.into().trim().to_string();
        if !s.is_empty() && !t.is_empty() {
            self.seeded_terms.insert(s.to_lowercase(), t);
        }
    }

    fn stem_match(haystack: &str, needle: &str) -> bool {
        let h = haystack.to_lowercase();
        let n = needle.to_lowercase();
        if h.contains(&n) {
            return true;
        }
        let stem_len = n.chars().count().min(5);
        if stem_len < 4 {
            return false;
        }
        let stem: String = n.chars().take(stem_len).collect();
        h.unicode_words().any(|w| w.starts_with(&stem))
    }

    fn extract_proper_entities(src: &str, src_lang: &str) -> Vec<String> {
        if src_lang == "de" {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        for (offset, word) in src.unicode_word_indices() {
            let at_start = src[..offset].trim_end().is_empty();
            if at_start || word.len() < 3 || !word.chars().all(char::is_alphabetic) {
                continue;
            }
            let mut chars = word.chars();
            if chars.next().is_some_and(char::is_uppercase)
                && chars.any(char::is_lowercase)
                && seen.insert(word.to_lowercase())
            {
                out.push(word.to_string());
            }
        }
        out
    }

    pub fn observe(
        &mut self,
        segment_index: usize,
        src: &str,
        tgt: &str,
        src_lang: &str,
    ) -> Vec<DiscourseWarning> {
        let mut warnings = Vec::new();

        // 1. Seeded TKG/glossary term locking across document segments.
        let src_lower = src.to_lowercase();
        for (term_lower, expected) in &self.seeded_terms {
            if src_lower.unicode_words().any(|w| w == term_lower)
                && !Self::stem_match(tgt, expected)
            {
                warnings.push(DiscourseWarning {
                    segment_index,
                    source_term: term_lower.clone(),
                    previous_target: expected.clone(),
                    current_target: tgt.trim().to_string(),
                    message: format!(
                        "Segment {}: source term `{}` expects TKG/glossary rendering `{}`.",
                        segment_index + 1,
                        term_lower,
                        expected
                    ),
                });
            }
        }

        // 2. Recurring mid-sentence proper-noun drift across document segments.
        for ent in Self::extract_proper_entities(src, src_lang) {
            let key = ent.to_lowercase();
            let matches_self = Self::stem_match(tgt, &ent);
            if let Some((prev_tgt, prev_idx)) = self.first_seen_entity.get(&key) {
                let prev_matched = Self::stem_match(prev_tgt, &ent);
                if prev_matched && !matches_self {
                    warnings.push(DiscourseWarning {
                        segment_index,
                        source_term: ent.clone(),
                        previous_target: prev_tgt.clone(),
                        current_target: tgt.trim().to_string(),
                        message: format!(
                            "Segment {}: proper entity `{}` matched segment {} rendering `{}` earlier, but is missing here.",
                            segment_index + 1,
                            ent,
                            prev_idx + 1,
                            prev_tgt
                        ),
                    });
                }
            } else {
                self.first_seen_entity
                    .insert(key, (tgt.trim().to_string(), segment_index));
            }
        }

        warnings
    }
}

pub fn check_discourse_coherence(
    pairs: &[(&str, &str)],
    src_lang: &str,
    _tgt_lang: &str,
    seeded_terms: &[(&str, &str)],
) -> Vec<DiscourseWarning> {
    let mut tracker = DiscourseTracker::default();
    for &(s, t) in seeded_terms {
        tracker.seed_term(s, t);
    }
    let mut out = Vec::new();
    for (idx, &(src, tgt)) in pairs.iter().enumerate() {
        out.extend(tracker.observe(idx, src, tgt, src_lang));
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObservedTermEntry {
    pub source_term: String,
    pub target_term: String,
    pub segment_index: usize,
    /// Always `"observed"`; entries stay provisional and never promote into confirmed TKG facts.
    pub status: String,
}

/// Provisional per-job ledger recording surface source->target pairs seen across segments.
#[derive(Debug, Default, Clone)]
pub struct ObservedTermLedger {
    entries: Vec<ObservedTermEntry>,
    by_source: BTreeMap<String, Vec<String>>,
}

impl ObservedTermLedger {
    /// Record an observed surface rendering with `status` fixed to `"observed"`.
    pub fn record(&mut self, segment_index: usize, source_term: &str, target_term: &str) {
        let src = source_term.trim();
        let tgt = target_term.trim();
        if src.is_empty() || tgt.is_empty() {
            return;
        }
        let key = src.to_lowercase();
        self.by_source.entry(key).or_default().push(tgt.to_string());
        self.entries.push(ObservedTermEntry {
            source_term: src.to_string(),
            target_term: tgt.to_string(),
            segment_index,
            status: "observed".to_string(),
        });
    }

    pub fn entries(&self) -> &[ObservedTermEntry] {
        &self.entries
    }

    /// Return normalized source terms observed more than once across the document.
    pub fn repeated_source_terms(&self) -> std::collections::BTreeSet<String> {
        self.by_source
            .iter()
            .filter(|(_, renderings)| renderings.len() > 1)
            .map(|(k, _)| k.clone())
            .collect()
    }

    /// Return `true` when `source_term` has drifted across distinct target renderings.
    pub fn has_conflict(&self, source_term: &str) -> bool {
        let key = source_term.trim().to_lowercase();
        let Some(renderings) = self.by_source.get(&key) else {
            return false;
        };
        let distinct: std::collections::BTreeSet<String> =
            renderings.iter().map(|r| r.to_lowercase()).collect();
        distinct.len() > 1
    }
}

/// Score `0..=100` indicating how strongly `source` depends on surrounding context, combining
/// `ut_core::prompt::discourse_dependency_score` with connective cues and repeated ledger terms.
pub fn score_context_dependency(
    source: &str,
    repeated_terms: &std::collections::BTreeSet<String>,
) -> u8 {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return 0;
    }
    let mut score = u16::from(ut_core::prompt::discourse_dependency_score(trimmed));
    let lower = trimmed.to_ascii_lowercase();
    let has_connective = trimmed.split_whitespace().any(|w| {
        let norm = w
            .trim_matches(|c: char| !c.is_alphanumeric())
            .to_ascii_lowercase();
        matches!(
            norm.as_str(),
            "however"
                | "therefore"
                | "moreover"
                | "furthermore"
                | "nevertheless"
                | "consequently"
                | "instead"
                | "meanwhile"
                | "otherwise"
                | "thus"
                | "jedoch"
                | "deshalb"
                | "trotzdem"
                | "cependant"
                | "toutefois"
                | "tuttavia"
                | "todavia"
        )
    }) || lower.starts_with("sin embargo")
        || lower.starts_with("por lo tanto");
    if has_connective {
        score += 20;
    }

    if trimmed.starts_with("...")
        || trimmed.starts_with('…')
        || trimmed.chars().next().is_some_and(|c| c.is_lowercase())
    {
        score += 15;
    }

    let term_hits = repeated_terms
        .iter()
        .filter(|term| !term.is_empty() && lower.contains(&term.to_lowercase()))
        .count()
        .min(2);
    score += (term_hits as u16) * 15;

    score.min(100) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_repair_when_initial_translation_is_clean() {
        let src = SegmentIr::plain("Pay 50 euros by Friday.");
        let tgt = SegmentIr::plain("Zahlen Sie 50 Euro bis Freitag.");
        let cfg = QaConfig::new("en", "de");
        let mut called = 0;
        let (out, receipt) =
            verifier_guided_repair(&src, &tgt, &cfg, None, &RepairConfig::default(), |_, _| {
                called += 1;
                Ok(tgt.clone())
            })
            .expect("clean");
        assert_eq!(called, 0);
        assert!(!receipt.attempted);
        assert_eq!(out.plain_text(), tgt.plain_text());
    }

    #[test]
    fn repairs_binding_violation_and_rejects_regressive_edits() {
        let src = SegmentIr::plain("Mara paid 50 euros and Nora paid 80 euros.");
        let bad = SegmentIr::plain("Mara zahlte 80 Euro und Nora zahlte 50 Euro.");
        let cfg = QaConfig::new("en", "de");

        // Good repair resolves BindingMismatch on attempt 1
        let (fixed, rep_ok) = verifier_guided_repair(
            &src,
            &bad,
            &cfg,
            None,
            &RepairConfig::default(),
            |_, evidence| {
                assert!(evidence.iter().any(|e| e.contains("BindingMismatch")));
                Ok(SegmentIr::plain(
                    "Mara zahlte 50 Euro und Nora zahlte 80 Euro.",
                ))
            },
        )
        .expect("repaired");
        assert!(rep_ok.attempted);
        assert!(rep_ok.accepted);
        assert_eq!(rep_ok.attempts, 1);
        assert_eq!(rep_ok.after_warnings, 0);
        assert_eq!(
            fixed.plain_text(),
            "Mara zahlte 50 Euro und Nora zahlte 80 Euro."
        );

        // Regressive candidate (drops number 80 -> Blocking NumberMismatch) must be rejected cleanly
        let (kept, rep_bad) =
            verifier_guided_repair(&src, &bad, &cfg, None, &RepairConfig::default(), |_, _| {
                Ok(SegmentIr::plain("Mara zahlte 50 Euro und Nora."))
            })
            .expect("rejected regression");
        assert!(rep_bad.attempted);
        assert!(!rep_bad.accepted);
        assert_eq!(kept.plain_text(), bad.plain_text());
    }

    #[test]
    fn detects_discourse_term_and_entity_drift_across_segments() {
        let pairs = [
            (
                "Train waits at Platform 4 for Soren.",
                "Der Zug wartet an Gleis 4 auf Soren.",
            ),
            (
                "Send Platform updates to Jonas.",
                "Senden Sie Plattform-Updates an Jonas.",
            ),
        ];
        let warnings = check_discourse_coherence(&pairs, "en", "de", &[("platform", "Gleis")]);
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].segment_index, 1);
        assert_eq!(warnings[0].source_term, "platform");

        let ent_drift = [
            ("Send report to Klara.", "Bericht an Klara senden."),
            (
                "Invite Klara to Berlin.",
                "Laden Sie Jonas nach Berlin ein.",
            ),
        ];
        let ent_warnings = check_discourse_coherence(&ent_drift, "en", "de", &[]);
        assert_eq!(ent_warnings.len(), 1);
        assert_eq!(ent_warnings[0].source_term, "Klara");
    }

    #[test]
    fn observed_term_ledger_stays_provisional_and_flags_conflicts() {
        let mut ledger = ObservedTermLedger::default();
        ledger.record(0, "Platform", "Gleis");
        ledger.record(1, "Gateway", "Portal");
        ledger.record(2, "platform", "Bahnsteig");
        ledger.record(3, "gateway", "Portal");

        assert_eq!(ledger.entries().len(), 4);
        assert!(
            ledger.entries().iter().all(|e| e.status == "observed"),
            "observed entries must never auto-promote: {:?}",
            ledger.entries()
        );
        let repeated = ledger.repeated_source_terms();
        assert!(repeated.contains("platform"));
        assert!(repeated.contains("gateway"));
        assert!(ledger.has_conflict("Platform"));
        assert!(!ledger.has_conflict("Gateway"));
        assert!(!ledger.has_conflict("Unknown"));
    }

    #[test]
    fn context_dependency_scorer_combines_discourse_and_repeated_terms() {
        let empty = std::collections::BTreeSet::new();
        let isolated = "The quarterly report covers twelve regional warehouses.";
        let dependent = "However, he updated it after the review.";
        assert!(
            score_context_dependency(dependent, &empty)
                > score_context_dependency(isolated, &empty)
        );

        let mut repeated = std::collections::BTreeSet::new();
        repeated.insert("platform".to_string());
        let with_term = "Check the platform schedule.";
        assert!(
            score_context_dependency(with_term, &repeated)
                > score_context_dependency(with_term, &empty)
        );
        assert!(score_context_dependency("... it?", &repeated) <= 100);
    }
}
