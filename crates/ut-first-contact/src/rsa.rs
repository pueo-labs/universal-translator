//! Rational Speech Acts (RSA) & Collaborative Pragmatic Repair (`P_S(u|m) ∝ exp(α(U(u;m) - C(u)))`,
//! `P_L(m|u) ∝ P(m) P_S(u|m)`).
//!
//! Resolves scalar and ad-hoc referential implicatures and detects contrastive repair signals
//! (e.g., repeated high-emphasis `<focus>` utterances following a failed action) by updating
//! pragmatic speaker-listener posteriors cleanly without mutating the lexicon or inventing
//! spurious lexical entries.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::schema::{AbstentionReason, EquivalenceClass};

/// Utterance observed from or candidate for the speaker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RsaUtterance {
    pub id: String,
    pub tokens: Vec<String>,
    /// Base articulation/length cost `C_0(u) >= 0`.
    pub cost: f64,
    /// Prosodic emphasis multiplier (`1.0` = neutral, `> 1.0` = `<focus>` / elevated RMS+F0).
    pub emphasis: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focused_token_index: Option<usize>,
}

impl RsaUtterance {
    pub fn neutral(id: impl Into<String>, tokens: Vec<String>, cost: f64) -> Self {
        Self {
            id: id.into(),
            tokens,
            cost,
            emphasis: 1.0,
            focused_token_index: None,
        }
    }

    pub fn emphasized(
        id: impl Into<String>,
        tokens: Vec<String>,
        cost: f64,
        emphasis: f64,
        focused_token_index: Option<usize>,
    ) -> Self {
        Self {
            id: id.into(),
            tokens,
            cost,
            emphasis: emphasis.max(1.0),
            focused_token_index,
        }
    }
}

/// Candidate world referent / communicative meaning.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RsaMeaning {
    pub id: String,
    pub description: String,
    /// Structured semantic slots (e.g., `{"action": "give", "object": "cup"}`) for contrastive focus alignment.
    pub slots: BTreeMap<String, String>,
}

/// Context carried from the previous turn when an action failed or was rejected by the partner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepairContext {
    pub previous_utterance_id: String,
    pub attempted_meaning_id: String,
    pub task_failed: bool,
    /// Optional name of the focused semantic slot (`"action"`, `"object"`, etc.).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focused_slot: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RsaConfig {
    /// Speaker rationality / inverse temperature `α > 0`.
    pub alpha: f64,
    /// Recursive pragmatic reasoning depth (`1` => `L_0 -> S_1 -> L_1`, `2` => `L_2`).
    pub depth: usize,
    /// Cost weight per unit of prosodic emphasis above baseline `1.0`.
    pub emphasis_cost_weight: f64,
    /// Speaker utility penalty against the failed meaning when a signal is repeated with emphasis.
    pub contrastive_repair_penalty: f64,
    /// Speaker utility bonus for a minimal contrastive alternative matching non-focused slots.
    pub focus_contrast_bonus: f64,
    /// Posterior commit threshold below which the pragmatic listener abstains.
    pub commit_threshold: f64,
}

impl Default for RsaConfig {
    fn default() -> Self {
        Self {
            alpha: 4.0,
            depth: 1,
            emphasis_cost_weight: 0.35,
            contrastive_repair_penalty: 6.0,
            focus_contrast_bonus: 2.5,
            commit_threshold: 0.70,
        }
    }
}

/// Immutable literal semantic compatibility matrix `L(utterance_id, meaning_id) ∈ [0, 1]`.
/// Pragmatic inference MUST NOT invent or mutate lexical entries in this matrix.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RsaLexicon {
    /// Maps `utterance_id -> (meaning_id -> literal compatibility score in [0, 1])`.
    entries: BTreeMap<String, BTreeMap<String, f64>>,
}

impl RsaLexicon {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(
        &mut self,
        utterance_id: impl Into<String>,
        meaning_id: impl Into<String>,
        score: f64,
    ) {
        self.entries
            .entry(utterance_id.into())
            .or_default()
            .insert(meaning_id.into(), score.clamp(0.0, 1.0));
    }

    pub fn compatibility(&self, utterance_id: &str, meaning_id: &str) -> f64 {
        self.entries
            .get(utterance_id)
            .and_then(|m| m.get(meaning_id))
            .copied()
            .unwrap_or(0.0)
    }

    pub fn entry_count(&self) -> usize {
        self.entries.values().map(BTreeMap::len).sum()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum PragmaticOutcome {
    Confident { meaning_id: String, posterior: f64 },
    Abstain { equivalence_class: EquivalenceClass },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RsaTurnResult {
    pub utterance_id: String,
    pub repair_detected: bool,
    pub contrastive_target_id: Option<String>,
    pub literal_listener: BTreeMap<String, f64>,
    pub pragmatic_listener: BTreeMap<String, f64>,
    pub outcome: PragmaticOutcome,
    /// Explicitly tracks that RSA updates belief strictly without inventing new lexical entries.
    pub lexicon_entries_before: usize,
    pub lexicon_entries_after: usize,
}

/// Stateful Collaborative Rational Speech Acts (CRSA) pragmatic engine.
#[derive(Debug, Clone)]
pub struct RsaEngine {
    pub meanings: Vec<RsaMeaning>,
    pub candidate_utterances: Vec<RsaUtterance>,
    lexicon: RsaLexicon,
    pub meaning_prior: BTreeMap<String, f64>,
    pub config: RsaConfig,
}

impl RsaEngine {
    pub fn new(
        meanings: Vec<RsaMeaning>,
        candidate_utterances: Vec<RsaUtterance>,
        lexicon: RsaLexicon,
        config: RsaConfig,
    ) -> Self {
        let mut meaning_prior = BTreeMap::new();
        let n = meanings.len().max(1) as f64;
        for m in &meanings {
            meaning_prior.insert(m.id.clone(), 1.0 / n);
        }
        Self {
            meanings,
            candidate_utterances,
            lexicon,
            meaning_prior,
            config,
        }
    }

    pub fn lexicon(&self) -> &RsaLexicon {
        &self.lexicon
    }

    pub fn reset_uniform_prior(&mut self) {
        let n = self.meanings.len().max(1) as f64;
        for m in &self.meanings {
            self.meaning_prior.insert(m.id.clone(), 1.0 / n);
        }
    }

    /// Literal listener `P_{L0}(m | u) ∝ P(m) · L(u, m)`.
    pub fn literal_listener(&self, utterance_id: &str) -> BTreeMap<String, f64> {
        let mut dist = BTreeMap::new();
        let mut sum = 0.0;
        for m in &self.meanings {
            let p_m = self.meaning_prior.get(&m.id).copied().unwrap_or(0.0);
            let lit = self.lexicon.compatibility(utterance_id, &m.id);
            let w = p_m * lit;
            dist.insert(m.id.clone(), w);
            sum += w;
        }
        if sum > 0.0 {
            for v in dist.values_mut() {
                *v /= sum;
            }
        }
        dist
    }

    fn effective_cost(&self, u: &RsaUtterance) -> f64 {
        u.cost + self.config.emphasis_cost_weight * (u.emphasis - 1.0).max(0.0)
    }

    fn is_contrastive_repair_utterance(u: &RsaUtterance, repair: Option<&RepairContext>) -> bool {
        let Some(r) = repair else {
            return false;
        };
        r.task_failed && u.emphasis > 1.15 && u.id == r.previous_utterance_id
    }

    /// Evaluate pragmatic speaker `P_S(u | m) ∝ exp(α(U(u; m) - C(u)))` across `utterances`
    /// given listener distribution slice `listener_table[u_idx] -> P_L(m | u_idx)`.
    fn speaker_distribution(
        &self,
        utterances: &[RsaUtterance],
        listener_table: &[BTreeMap<String, f64>],
        meaning_id: &str,
        repair: Option<&RepairContext>,
    ) -> Vec<(usize, f64)> {
        let attempted_slots = repair.and_then(|r| {
            self.meanings
                .iter()
                .find(|m| m.id == r.attempted_meaning_id)
                .map(|m| &m.slots)
        });
        let target_slots = self
            .meanings
            .iter()
            .find(|m| m.id == meaning_id)
            .map(|m| &m.slots);

        let mut log_scores = Vec::with_capacity(utterances.len());
        let mut max_ls = f64::NEG_INFINITY;

        for (idx, u) in utterances.iter().enumerate() {
            let p_l = listener_table
                .get(idx)
                .and_then(|d| d.get(meaning_id))
                .copied()
                .unwrap_or(0.0);
            let lit_compat = self.lexicon.compatibility(&u.id, meaning_id);
            if p_l <= 1e-12 || lit_compat <= 1e-12 {
                log_scores.push((idx, f64::NEG_INFINITY));
                continue;
            }
            let mut utility = p_l.ln();

            if Self::is_contrastive_repair_utterance(u, repair)
                && let Some(r) = repair
            {
                if meaning_id == r.attempted_meaning_id {
                    utility -= self.config.contrastive_repair_penalty;
                } else if let (Some(att_s), Some(tgt_s)) = (attempted_slots, target_slots)
                    && let Some(foc_slot) = &r.focused_slot
                {
                    let non_focused_match = att_s
                        .iter()
                        .filter(|(k, _)| *k != foc_slot)
                        .all(|(k, v)| tgt_s.get(k) == Some(v));
                    let focused_differs = tgt_s.get(foc_slot) != att_s.get(foc_slot);
                    if non_focused_match && focused_differs {
                        utility += self.config.focus_contrast_bonus;
                    }
                }
            }

            let score = self.config.alpha * (utility - self.effective_cost(u));
            if score > max_ls {
                max_ls = score;
            }
            log_scores.push((idx, score));
        }

        if !max_ls.is_finite() {
            return log_scores.into_iter().map(|(i, _)| (i, 0.0)).collect();
        }
        let mut probs: Vec<(usize, f64)> = log_scores
            .into_iter()
            .map(|(i, s)| {
                if s.is_finite() {
                    (i, (s - max_ls).exp())
                } else {
                    (i, 0.0)
                }
            })
            .collect();
        let sum: f64 = probs.iter().map(|(_, p)| *p).sum();
        if sum > 0.0 {
            for (_, p) in &mut probs {
                *p /= sum;
            }
        }
        probs
    }

    /// Compute `P_S(u | m)` and `P_L(m | u)` up to `config.depth`, returning the full posterior for `obs_utt`.
    pub fn infer_pragmatic(
        &self,
        obs_utt: &RsaUtterance,
        repair: Option<&RepairContext>,
    ) -> RsaTurnResult {
        let lex_count = self.lexicon.entry_count();
        let l0_obs = self.literal_listener(&obs_utt.id);

        // Assemble active utterance pool, ensuring both neutral baseline and emphasized repair variant compete.
        let mut pool = self.candidate_utterances.clone();
        if let Some(pos) = pool
            .iter()
            .position(|u| u.id == obs_utt.id && (u.emphasis - obs_utt.emphasis).abs() < 1e-6)
        {
            pool[pos] = obs_utt.clone();
        } else {
            pool.push(obs_utt.clone());
        }
        let obs_pool_idx = pool
            .iter()
            .position(|u| u.id == obs_utt.id && (u.emphasis - obs_utt.emphasis).abs() < 1e-6)
            .unwrap_or(pool.len() - 1);

        // Base listener table L_0(m | u_idx) per pool entry
        let mut listener_table: Vec<BTreeMap<String, f64>> =
            pool.iter().map(|u| self.literal_listener(&u.id)).collect();

        let depth = self.config.depth.max(1);
        let mut final_obs_listener = l0_obs.clone();

        for level in 0..depth {
            // Speaker P_S(u | m) for each meaning m
            let mut speaker_by_meaning: BTreeMap<String, Vec<(usize, f64)>> = BTreeMap::new();
            for m in &self.meanings {
                let sp = self.speaker_distribution(&pool, &listener_table, &m.id, repair);
                speaker_by_meaning.insert(m.id.clone(), sp);
            }

            // Listener P_L(m | u_idx) ∝ P(m) · P_S(u_idx | m)
            let mut next_listener_table: Vec<BTreeMap<String, f64>> =
                Vec::with_capacity(pool.len());
            for u_idx in 0..pool.len() {
                let mut post = BTreeMap::new();
                let mut sum = 0.0;
                for m in &self.meanings {
                    let p_m = self.meaning_prior.get(&m.id).copied().unwrap_or(0.0);
                    let p_u_given_m = speaker_by_meaning
                        .get(&m.id)
                        .and_then(|v| v.iter().find(|(i, _)| *i == u_idx))
                        .map(|(_, p)| *p)
                        .unwrap_or(0.0);
                    let w = p_m * p_u_given_m;
                    post.insert(m.id.clone(), w);
                    sum += w;
                }
                if sum > 0.0 {
                    for v in post.values_mut() {
                        *v /= sum;
                    }
                }
                if u_idx == obs_pool_idx {
                    final_obs_listener = post.clone();
                }
                next_listener_table.push(post);
            }
            if level + 1 < depth {
                listener_table = next_listener_table;
            }
        }

        let outcome = decide_pragmatic_outcome(&final_obs_listener, self.config.commit_threshold);
        let repair_detected = Self::is_contrastive_repair_utterance(obs_utt, repair);
        let contrastive_target_id = if repair_detected {
            match &outcome {
                PragmaticOutcome::Confident { meaning_id, .. } => Some(meaning_id.clone()),
                PragmaticOutcome::Abstain { .. } => None,
            }
        } else {
            None
        };

        RsaTurnResult {
            utterance_id: obs_utt.id.clone(),
            repair_detected,
            contrastive_target_id,
            literal_listener: l0_obs,
            pragmatic_listener: final_obs_listener,
            outcome,
            lexicon_entries_before: lex_count,
            lexicon_entries_after: self.lexicon.entry_count(),
        }
    }

    /// Infer pragmatic posterior and update `self.meaning_prior` sequentially across turns,
    /// guaranteed never to modify `self.lexicon`.
    pub fn update_pragmatic_belief(
        &mut self,
        obs_utt: &RsaUtterance,
        repair: Option<&RepairContext>,
    ) -> RsaTurnResult {
        let res = self.infer_pragmatic(obs_utt, repair);
        let nonzero_sum: f64 = res.pragmatic_listener.values().sum();
        if nonzero_sum > 0.0 {
            // Smooth slightly with epsilon floor so future turns can recover if context shifts.
            let n = self.meanings.len().max(1) as f64;
            let eps = 1e-4;
            for m in &self.meanings {
                let p = res.pragmatic_listener.get(&m.id).copied().unwrap_or(0.0);
                self.meaning_prior
                    .insert(m.id.clone(), (1.0 - eps) * p + eps / n);
            }
        }
        res
    }
}

fn decide_pragmatic_outcome(
    dist: &BTreeMap<String, f64>,
    commit_threshold: f64,
) -> PragmaticOutcome {
    let mut ranked: Vec<(&String, f64)> = dist.iter().map(|(k, &v)| (k, v)).collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));

    let Some((top_id, top_p)) = ranked.first().copied() else {
        return PragmaticOutcome::Abstain {
            equivalence_class: EquivalenceClass {
                class_id: "rsa-empty".into(),
                competing_interpretations: vec![],
                combined_posterior: 0.0,
                reason: AbstentionReason::InsufficientContrast,
                distinguishing_experiment: None,
            },
        };
    };

    if top_p <= 1e-9 {
        return PragmaticOutcome::Abstain {
            equivalence_class: EquivalenceClass {
                class_id: "rsa-ungrounded".into(),
                competing_interpretations: vec!["no literally compatible meanings".into()],
                combined_posterior: 0.0,
                reason: AbstentionReason::InsufficientContrast,
                distinguishing_experiment: None,
            },
        };
    }

    let tied: Vec<String> = ranked
        .iter()
        .filter(|(_, p)| (top_p - *p).abs() < 1e-4 && *p > 1e-6)
        .map(|(k, _)| (*k).clone())
        .collect();
    if tied.len() > 1 {
        let combined: f64 = ranked
            .iter()
            .filter(|(_, p)| (top_p - *p).abs() < 1e-4)
            .map(|(_, p)| *p)
            .sum();
        return PragmaticOutcome::Abstain {
            equivalence_class: EquivalenceClass {
                class_id: format!("rsa-tie-{}", tied.len()),
                competing_interpretations: tied,
                combined_posterior: combined,
                reason: AbstentionReason::SymmetricUnobservedFactors,
                distinguishing_experiment: None,
            },
        };
    }

    if top_p < commit_threshold {
        let rivals = ranked
            .iter()
            .take(3)
            .filter(|(_, p)| *p > 0.05)
            .map(|(k, p)| format!("{k} ({:.0}%)", p * 100.0))
            .collect();
        return PragmaticOutcome::Abstain {
            equivalence_class: EquivalenceClass {
                class_id: "rsa-low-confidence".into(),
                competing_interpretations: rivals,
                combined_posterior: top_p,
                reason: AbstentionReason::BelowConfidenceThreshold,
                distinguishing_experiment: None,
            },
        };
    }

    PragmaticOutcome::Confident {
        meaning_id: top_id.clone(),
        posterior: top_p,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meaning(id: &str, slots: &[(&str, &str)]) -> RsaMeaning {
        RsaMeaning {
            id: id.into(),
            description: id.into(),
            slots: slots
                .iter()
                .map(|(k, v)| ((*k).into(), (*v).into()))
                .collect(),
        }
    }

    #[test]
    fn scalar_implicature_resolves_some_to_not_all() {
        let meanings = vec![
            meaning("some_not_all", &[("qty", "partial")]),
            meaning("all", &[("qty", "total")]),
        ];
        let utts = vec![
            RsaUtterance::neutral("some", vec!["some".into()], 0.0),
            RsaUtterance::neutral("all", vec!["all".into()], 0.0),
        ];
        let mut lex = RsaLexicon::new();
        lex.insert("some", "some_not_all", 1.0);
        lex.insert("some", "all", 1.0);
        lex.insert("all", "all", 1.0);

        let engine = RsaEngine::new(meanings, utts.clone(), lex, RsaConfig::default());
        let res = engine.infer_pragmatic(&utts[0], None);

        // Literal listener is 50/50, while RSA pragmatic listener resolves "some" -> some_not_all!
        let lit_partial = res.literal_listener["some_not_all"];
        assert!((lit_partial - 0.5).abs() < 1e-6);

        let prag_partial = res.pragmatic_listener["some_not_all"];
        assert!(
            prag_partial > 0.85,
            "expected scalar implicature > 0.85, got {prag_partial:.3}"
        );
        assert!(matches!(
            res.outcome,
            PragmaticOutcome::Confident { ref meaning_id, .. } if meaning_id == "some_not_all"
        ));
    }

    #[test]
    fn ad_hoc_referential_implicature_disambiguates_plain_vs_marked_referent() {
        // Frank & Goodman (2012) referential game:
        // m1 = blue_circle (only "blue" or "circle"), m2 = blue_square (also "square"), m3 = green_circle
        let meanings = vec![
            meaning("blue_circle", &[("color", "blue"), ("shape", "circle")]),
            meaning("blue_square", &[("color", "blue"), ("shape", "square")]),
            meaning("green_circle", &[("color", "green"), ("shape", "circle")]),
        ];
        let utts = vec![
            RsaUtterance::neutral("blue", vec!["blue".into()], 0.0),
            RsaUtterance::neutral("square", vec!["square".into()], 0.0),
            RsaUtterance::neutral("green", vec!["green".into()], 0.0),
            RsaUtterance::neutral("circle", vec!["circle".into()], 0.0),
        ];
        let mut lex = RsaLexicon::new();
        lex.insert("blue", "blue_circle", 1.0);
        lex.insert("blue", "blue_square", 1.0);
        lex.insert("square", "blue_square", 1.0);
        lex.insert("green", "green_circle", 1.0);
        lex.insert("circle", "blue_circle", 1.0);
        lex.insert("circle", "green_circle", 1.0);

        let engine = RsaEngine::new(meanings, utts.clone(), lex, RsaConfig::default());
        // Hearing "blue" should pragmatically favor blue_circle (since blue_square had unambiguous "square")!
        let res = engine.infer_pragmatic(&utts[0], None);
        assert!(
            res.pragmatic_listener["blue_circle"] > res.pragmatic_listener["blue_square"] + 0.15,
            "expected blue -> blue_circle ({:.3}) > blue_square ({:.3})",
            res.pragmatic_listener["blue_circle"],
            res.pragmatic_listener["blue_square"]
        );
    }

    #[test]
    fn contrastive_repair_updates_belief_without_inventing_lexical_entries() {
        // Partner utters "ka" which literally covers two candidate actions (give_cup vs give_stone).
        // Learner initially guesses give_stone and fails; partner repeats "ka" with <focus> emphasis!
        let meanings = vec![
            meaning("give_stone", &[("action", "give"), ("object", "stone")]),
            meaning("give_cup", &[("action", "give"), ("object", "cup")]),
        ];
        let utt_neutral = RsaUtterance::neutral("ka", vec!["ka".into()], 0.0);
        let utt_emph = RsaUtterance::emphasized("ka", vec!["ka".into()], 0.0, 2.4, Some(0));

        let mut lex = RsaLexicon::new();
        lex.insert("ka", "give_stone", 1.0);
        lex.insert("ka", "give_cup", 1.0);
        let initial_lex_count = lex.entry_count();

        let mut engine = RsaEngine::new(
            meanings,
            vec![utt_neutral.clone()],
            lex,
            RsaConfig::default(),
        );

        // Turn 1: neutral "ka" is ambiguous (tied!) -> Abstain cleanly
        let turn1 = engine.update_pragmatic_belief(&utt_neutral, None);
        assert!(!turn1.repair_detected);
        assert!(matches!(turn1.outcome, PragmaticOutcome::Abstain { .. }));

        // Turn 2: listener tried give_stone, task failed, partner repeats "ka" with high emphasis!
        let repair = RepairContext {
            previous_utterance_id: "ka".into(),
            attempted_meaning_id: "give_stone".into(),
            task_failed: true,
            focused_slot: Some("object".into()),
        };
        let turn2 = engine.update_pragmatic_belief(&utt_emph, Some(&repair));
        assert!(turn2.repair_detected);
        assert_eq!(turn2.contrastive_target_id.as_deref(), Some("give_cup"));
        assert_eq!(turn2.lexicon_entries_before, initial_lex_count);
        assert_eq!(turn2.lexicon_entries_after, initial_lex_count);
        assert_eq!(engine.lexicon().entry_count(), initial_lex_count);
        assert!(
            turn2.pragmatic_listener["give_cup"] > 0.95,
            "expected repair shift onto give_cup > 0.95, got {:.4}",
            turn2.pragmatic_listener["give_cup"]
        );
        assert!(matches!(
            turn2.outcome,
            PragmaticOutcome::Confident { ref meaning_id, .. } if meaning_id == "give_cup"
        ));
    }

    #[test]
    fn ungrounded_and_symmetric_signals_abstain_cleanly() {
        let meanings = vec![meaning("m1", &[("x", "a")]), meaning("m2", &[("x", "b")])];
        let utts = vec![RsaUtterance::neutral("sym", vec!["sym".into()], 0.0)];
        let mut lex = RsaLexicon::new();
        lex.insert("sym", "m1", 1.0);
        lex.insert("sym", "m2", 1.0);

        let engine = RsaEngine::new(meanings, utts.clone(), lex, RsaConfig::default());
        assert!(matches!(
            engine.infer_pragmatic(&utts[0], None).outcome,
            PragmaticOutcome::Abstain { .. }
        ));
        let unknown = RsaUtterance::neutral("unseen", vec!["unseen".into()], 0.0);
        assert!(matches!(
            engine.infer_pragmatic(&unknown, None).outcome,
            PragmaticOutcome::Abstain { .. }
        ));
    }

    #[test]
    fn depth_two_and_multiword_focused_repair_work_without_spurious_lexicon_growth() {
        let meanings = vec![
            meaning("give_stone", &[("action", "give"), ("object", "stone")]),
            meaning("give_cup", &[("action", "give"), ("object", "cup")]),
            meaning("take_cup", &[("action", "take"), ("object", "cup")]),
        ];
        let utt_give_x = RsaUtterance::neutral("give_x", vec!["give".into(), "x".into()], 0.0);
        let utt_give_focus =
            RsaUtterance::emphasized("give_x", vec!["give".into(), "x".into()], 0.0, 2.5, Some(1));
        let utt_take_cup =
            RsaUtterance::neutral("take_cup", vec!["take".into(), "cup".into()], 0.0);

        let mut lex = RsaLexicon::new();
        lex.insert("give_x", "give_stone", 1.0);
        lex.insert("give_x", "give_cup", 1.0);
        lex.insert("take_cup", "take_cup", 1.0);

        let cfg = RsaConfig {
            depth: 2,
            ..RsaConfig::default()
        };
        let mut engine = RsaEngine::new(meanings, vec![utt_give_x, utt_take_cup], lex, cfg);
        let before = engine.lexicon().entry_count();
        let repair = RepairContext {
            previous_utterance_id: "give_x".into(),
            attempted_meaning_id: "give_stone".into(),
            task_failed: true,
            focused_slot: Some("object".into()),
        };
        let res = engine.update_pragmatic_belief(&utt_give_focus, Some(&repair));
        assert!(res.repair_detected);
        assert_eq!(res.contrastive_target_id.as_deref(), Some("give_cup"));
        assert_eq!(res.lexicon_entries_before, before);
        assert_eq!(res.lexicon_entries_after, before);
    }
}
