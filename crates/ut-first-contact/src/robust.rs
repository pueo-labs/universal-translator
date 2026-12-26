//! First Contact Issue #3 Robustness: exact hypothesis-space consensus deduction
//! and Expected Information Gain (EIG) active questioning under multi-fault,
//! declined-reply, synonymy, and free-word-order stress regimes.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use ut_core::{SCHEMA_VERSION, UtError, UtResult};

use crate::boed::WorldOntology;

/// Schema version for `first-contact robust-bench` JSON reports.
pub const ROBUST_SCHEMA_VERSION: u32 = SCHEMA_VERSION;
/// Default number of seeds evaluated per stress regime in `robust-bench`.
pub const DEFAULT_ROBUST_SEEDS: usize = 16;
/// Maximum allowed seed count per CLI invocation.
pub const MAX_ROBUST_SEEDS: usize = 64;

const MAX_ONTOLOGY_ITEMS: usize = 16;
const MAX_OBSERVATIONS: usize = 256;
const MAX_FAULT_TOLERANCE: usize = 4;
const MAX_SOLVER_STEPS: usize = 200_000;
const MAX_HYPOTHESES: usize = 4_096;
const EIG_FAULT_EPSILON: f64 = 0.25;
const UNMAPPED_CONCEPT_BITS: f64 = 1.8;
const SYNONYM_RESIDUAL_WEIGHT: f64 = 0.9;

/// Stress regimes evaluated for First Contact robustness (Issue #3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StressRegime {
    /// Up to `k = 2` corrupted or erroneous partner demonstrations.
    TwoFaults,
    /// Partner declines/skips turns (zero negative evidence or false agreement inferred).
    DeclinedReply,
    /// Genuine `2:1` synonyms (`action`/`object` expressed by two synonymous surface forms).
    Synonyms,
    /// Variable / permuted word order across turns with exact swap-ambiguity abstention.
    FreeWordOrder,
}

impl StressRegime {
    /// All four stress regimes in canonical reporting order.
    pub const ALL: [Self; 4] = [
        Self::TwoFaults,
        Self::DeclinedReply,
        Self::Synonyms,
        Self::FreeWordOrder,
    ];

    /// Snake-case identifier matching serialized JSON.
    pub fn label(self) -> &'static str {
        match self {
            Self::TwoFaults => "two_faults",
            Self::DeclinedReply => "declined_reply",
            Self::Synonyms => "synonyms",
            Self::FreeWordOrder => "free_word_order",
        }
    }
}

/// Configuration for an exact consensus deduction + EIG active questioning session.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RobustConfig {
    /// Maximum number of corrupted demonstrations tolerated (`0..=4`).
    pub max_faults: usize,
    /// Whether concepts may be expressed by up to 2 synonymous surface forms (`2:1`).
    pub allow_synonyms: bool,
    /// Whether word order (`AO` vs `OA`) may vary freely across turns.
    pub allow_free_word_order: bool,
}

impl RobustConfig {
    /// Default configuration matching a specific stress regime.
    pub fn for_regime(regime: StressRegime) -> Self {
        match regime {
            StressRegime::TwoFaults => Self {
                max_faults: 2,
                allow_synonyms: false,
                allow_free_word_order: false,
            },
            StressRegime::DeclinedReply => Self {
                max_faults: 0,
                allow_synonyms: false,
                allow_free_word_order: false,
            },
            StressRegime::Synonyms => Self {
                max_faults: 0,
                allow_synonyms: true,
                allow_free_word_order: false,
            },
            StressRegime::FreeWordOrder => Self {
                max_faults: 0,
                allow_synonyms: false,
                allow_free_word_order: true,
            },
        }
    }

    fn max_synonyms_per_concept(self) -> usize {
        if self.allow_synonyms { 2 } else { 1 }
    }
}

/// Reason a robust consensus query withheld a confident prediction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RobustAbstainReason {
    NoObservations,
    AmbiguousHypotheses,
    UnobservedSurfaceToken,
    HypothesisBudgetExceeded,
    EmptyHypothesisSpace,
}

/// Result of consensus deduction across all compatible hypotheses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum RobustOutcome<T> {
    Confident {
        value: T,
        compatible_hypotheses: usize,
    },
    Abstain {
        reason: RobustAbstainReason,
        competing_count: usize,
        compatible_hypotheses: usize,
    },
}

/// Next active-learning question selected by Expected Information Gain (EIG).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RobustProposal {
    pub action: String,
    pub object: String,
    pub expected_information_gain: f64,
    pub rationale: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum OrderHypothesis {
    FixedActionObject,
    FixedObjectAction,
    Free,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum ConceptRef {
    Action(usize),
    Object(usize),
}

impl ConceptRef {
    fn slot_index(self, n_act: usize) -> usize {
        match self {
            Self::Action(a) => a,
            Self::Object(o) => n_act + o,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct MappingKey {
    order: OrderHypothesis,
    tok_to_concept: Vec<Option<ConceptRef>>,
}

#[derive(Debug, Clone)]
struct CompiledHypothesis {
    key: MappingKey,
    faults: usize,
    action_tokens: Vec<Vec<usize>>,
    object_tokens: Vec<Vec<usize>>,
}

#[derive(Debug, Clone, Copy)]
struct ObsEntry {
    a: usize,
    o: usize,
    t0: usize,
    t1: usize,
}

#[derive(Debug, Clone, Copy)]
enum TurnReplyIdx {
    Demonstrated([usize; 2]),
    Declined,
}

#[derive(Debug, Clone, Copy)]
struct RecordedTurn {
    a: usize,
    o: usize,
    reply: TurnReplyIdx,
}

enum SolverError {
    BudgetExceeded,
}

/// Exact hypothesis-space consensus & EIG active-questioning session.
#[derive(Debug, Clone)]
pub struct RobustSession {
    ontology: WorldOntology,
    config: RobustConfig,
    vocab: Vec<String>,
    vocab_index: BTreeMap<String, usize>,
    token_counts: Vec<usize>,
    turns: Vec<RecordedTurn>,
    declined_pairs: BTreeSet<(usize, usize)>,
    asked_pair_counts: BTreeMap<(usize, usize), usize>,
}

fn is_valid_label(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.trim() == s && !s.chars().any(char::is_control)
}

fn validate_ontology(ontology: &WorldOntology) -> UtResult<()> {
    let valid_vec = |items: &[String]| -> bool {
        !items.is_empty()
            && items.len() <= MAX_ONTOLOGY_ITEMS
            && items.iter().all(|s| is_valid_label(s))
            && items.iter().collect::<BTreeSet<_>>().len() == items.len()
    };
    if !valid_vec(&ontology.actions) || !valid_vec(&ontology.objects) {
        return Err(UtError::Usage(format!(
            "Ontology actions and objects must each contain 1..={MAX_ONTOLOGY_ITEMS} unique trimmed labels."
        )));
    }
    Ok(())
}

fn validate_token(tok: &str) -> UtResult<()> {
    if !is_valid_label(tok) {
        return Err(UtError::Usage(
            "Surface tokens must be non-empty, trimmed, <= 64 bytes, without control chars.".into(),
        ));
    }
    Ok(())
}

impl RobustSession {
    /// Construct a validated First Contact robustness session.
    pub fn new(ontology: WorldOntology, config: RobustConfig) -> UtResult<Self> {
        validate_ontology(&ontology)?;
        if config.max_faults > MAX_FAULT_TOLERANCE {
            return Err(UtError::Usage(format!(
                "max_faults cannot exceed {MAX_FAULT_TOLERANCE}."
            )));
        }
        Ok(Self {
            ontology,
            config,
            vocab: Vec::new(),
            vocab_index: BTreeMap::new(),
            token_counts: Vec::new(),
            turns: Vec::new(),
            declined_pairs: BTreeSet::new(),
            asked_pair_counts: BTreeMap::new(),
        })
    }

    fn action_idx(&self, action: &str) -> UtResult<usize> {
        self.ontology
            .actions
            .iter()
            .position(|a| a == action)
            .ok_or_else(|| UtError::Usage(format!("Unknown action '{action}'.")))
    }

    fn object_idx(&self, object: &str) -> UtResult<usize> {
        self.ontology
            .objects
            .iter()
            .position(|o| o == object)
            .ok_or_else(|| UtError::Usage(format!("Unknown object '{object}'.")))
    }

    fn intern_token(&mut self, token: &str) -> usize {
        if let Some(&id) = self.vocab_index.get(token) {
            self.token_counts[id] += 1;
            id
        } else {
            let id = self.vocab.len();
            self.vocab.push(token.to_string());
            self.vocab_index.insert(token.to_string(), id);
            self.token_counts.push(1);
            id
        }
    }

    /// Record a non-declined partner demonstration `(action, object) <-> tokens`.
    pub fn record_demonstration(
        &mut self,
        action: &str,
        object: &str,
        tokens: [String; 2],
    ) -> UtResult<u64> {
        if self.turns.len() >= MAX_OBSERVATIONS {
            return Err(UtError::Usage(format!(
                "Session cannot exceed {MAX_OBSERVATIONS} observations."
            )));
        }
        let a = self.action_idx(action)?;
        let o = self.object_idx(object)?;
        validate_token(&tokens[0])?;
        validate_token(&tokens[1])?;
        let t0 = self.intern_token(&tokens[0]);
        let t1 = self.intern_token(&tokens[1]);
        let event_id = self.turns.len() as u64 + 1;
        *self.asked_pair_counts.entry((a, o)).or_insert(0) += 1;
        self.turns.push(RecordedTurn {
            a,
            o,
            reply: TurnReplyIdx::Demonstrated([t0, t1]),
        });
        Ok(event_id)
    }

    /// Record a declined/skipped turn. Declined turns add strictly ZERO negative or positive evidence.
    pub fn record_declined(&mut self, action: &str, object: &str) -> UtResult<u64> {
        if self.turns.len() >= MAX_OBSERVATIONS {
            return Err(UtError::Usage(format!(
                "Session cannot exceed {MAX_OBSERVATIONS} observations."
            )));
        }
        let a = self.action_idx(action)?;
        let o = self.object_idx(object)?;
        let event_id = self.turns.len() as u64 + 1;
        self.declined_pairs.insert((a, o));
        *self.asked_pair_counts.entry((a, o)).or_insert(0) += 1;
        self.turns.push(RecordedTurn {
            a,
            o,
            reply: TurnReplyIdx::Declined,
        });
        Ok(event_id)
    }

    /// Total turns recorded (answered + declined).
    pub fn observation_count(&self) -> usize {
        self.turns.len()
    }

    /// Number of non-declined answered turns.
    pub fn answered_count(&self) -> usize {
        self.turns
            .iter()
            .filter(|t| matches!(t.reply, TurnReplyIdx::Demonstrated(_)))
            .count()
    }

    /// Number of declined/skipped turns.
    pub fn declined_count(&self) -> usize {
        self.turns
            .iter()
            .filter(|t| matches!(t.reply, TurnReplyIdx::Declined))
            .count()
    }

    fn active_observations(&self) -> Vec<ObsEntry> {
        self.turns
            .iter()
            .filter_map(|t| match t.reply {
                TurnReplyIdx::Demonstrated([t0, t1]) => Some(ObsEntry {
                    a: t.a,
                    o: t.o,
                    t0,
                    t1,
                }),
                TurnReplyIdx::Declined => None,
            })
            .collect()
    }

    /// Number of distinct compatible hypotheses surviving under `self.config`.
    pub fn compatible_hypothesis_count(&self) -> UtResult<usize> {
        let obs = self.active_observations();
        match enumerate_hypotheses(
            self.ontology.actions.len(),
            self.ontology.objects.len(),
            self.vocab.len(),
            &obs,
            self.config,
        ) {
            Ok(hyps) => Ok(hyps.len()),
            Err(SolverError::BudgetExceeded) => Err(UtError::Usage(
                "Hypothesis space exceeded deterministic safety budget.".into(),
            )),
        }
    }

    fn solve_or_abstain<T>(&self) -> Result<Vec<CompiledHypothesis>, RobustOutcome<T>> {
        if self.answered_count() == 0 {
            return Err(RobustOutcome::Abstain {
                reason: RobustAbstainReason::NoObservations,
                competing_count: 0,
                compatible_hypotheses: 0,
            });
        }
        let obs = self.active_observations();
        match enumerate_hypotheses(
            self.ontology.actions.len(),
            self.ontology.objects.len(),
            self.vocab.len(),
            &obs,
            self.config,
        ) {
            Ok(hyps) if hyps.is_empty() => Err(RobustOutcome::Abstain {
                reason: RobustAbstainReason::EmptyHypothesisSpace,
                competing_count: 0,
                compatible_hypotheses: 0,
            }),
            Ok(hyps) => Ok(hyps),
            Err(SolverError::BudgetExceeded) => Err(RobustOutcome::Abstain {
                reason: RobustAbstainReason::HypothesisBudgetExceeded,
                competing_count: 0,
                compatible_hypotheses: 0,
            }),
        }
    }

    /// Exact consensus inbound interpretation: returns `Confident` ONLY if every compatible
    /// hypothesis under `<= max_faults` agrees on the exact `(action, object)` pair.
    pub fn interpret_inbound(
        &self,
        tokens: &[String; 2],
    ) -> UtResult<RobustOutcome<(String, String)>> {
        validate_token(&tokens[0])?;
        validate_token(&tokens[1])?;
        let hyps = match self.solve_or_abstain() {
            Ok(h) => h,
            Err(abstain) => return Ok(abstain),
        };
        let (Some(&id0), Some(&id1)) = (
            self.vocab_index.get(&tokens[0]),
            self.vocab_index.get(&tokens[1]),
        ) else {
            return Ok(RobustOutcome::Abstain {
                reason: RobustAbstainReason::UnobservedSurfaceToken,
                competing_count: 0,
                compatible_hypotheses: 0,
            });
        };

        let mut outcomes: BTreeSet<Option<(usize, usize)>> = BTreeSet::new();
        for h in &hyps {
            outcomes.insert(decode_pair(&h.key, id0, id1));
        }

        if outcomes.len() == 1
            && let Some(Some((a, o))) = outcomes.into_iter().next()
        {
            return Ok(RobustOutcome::Confident {
                value: (
                    self.ontology.actions[a].clone(),
                    self.ontology.objects[o].clone(),
                ),
                compatible_hypotheses: hyps.len(),
            });
        }

        let non_empty_competing = hyps
            .iter()
            .filter_map(|h| decode_pair(&h.key, id0, id1))
            .collect::<BTreeSet<_>>()
            .len();
        Ok(RobustOutcome::Abstain {
            reason: RobustAbstainReason::AmbiguousHypotheses,
            competing_count: non_empty_competing.max(2),
            compatible_hypotheses: hyps.len(),
        })
    }

    /// Exact consensus outbound composition: returns `Confident` ONLY when the intersection of
    /// valid surface renderings across all compatible hypotheses is non-empty.
    pub fn compose_outbound(
        &self,
        action: &str,
        object: &str,
    ) -> UtResult<RobustOutcome<[String; 2]>> {
        let a = self.action_idx(action)?;
        let o = self.object_idx(object)?;
        let hyps = match self.solve_or_abstain() {
            Ok(h) => h,
            Err(abstain) => return Ok(abstain),
        };

        let mut common = valid_renderings(&hyps[0], a, o);
        let mut union_count = common.len();
        for h in &hyps[1..] {
            let next_set = valid_renderings(h, a, o);
            union_count = union_count.max(next_set.len());
            common.retain(|pair| next_set.contains(pair));
            if common.is_empty() {
                break;
            }
        }

        if let Some([u0, u1]) = common.into_iter().max_by(|p1, p2| {
            let freq1 = self.token_counts[p1[0]] + self.token_counts[p1[1]];
            let freq2 = self.token_counts[p2[0]] + self.token_counts[p2[1]];
            freq1
                .cmp(&freq2)
                .then_with(|| self.vocab[p2[0]].cmp(&self.vocab[p1[0]]))
                .then_with(|| self.vocab[p2[1]].cmp(&self.vocab[p1[1]]))
        }) {
            return Ok(RobustOutcome::Confident {
                value: [self.vocab[u0].clone(), self.vocab[u1].clone()],
                compatible_hypotheses: hyps.len(),
            });
        }

        Ok(RobustOutcome::Abstain {
            reason: RobustAbstainReason::AmbiguousHypotheses,
            competing_count: union_count.max(2),
            compatible_hypotheses: hyps.len(),
        })
    }

    /// Exact consensus single-token concept identification (abstains if ambiguous or unmapped).
    pub fn identify_token(&self, token: &str) -> UtResult<RobustOutcome<String>> {
        validate_token(token)?;
        let hyps = match self.solve_or_abstain() {
            Ok(h) => h,
            Err(abstain) => return Ok(abstain),
        };
        let Some(&tok_id) = self.vocab_index.get(token) else {
            return Ok(RobustOutcome::Abstain {
                reason: RobustAbstainReason::UnobservedSurfaceToken,
                competing_count: 0,
                compatible_hypotheses: 0,
            });
        };

        let meanings: BTreeSet<Option<ConceptRef>> =
            hyps.iter().map(|h| h.key.tok_to_concept[tok_id]).collect();
        if meanings.len() == 1
            && let Some(Some(concept)) = meanings.into_iter().next()
        {
            let name = match concept {
                ConceptRef::Action(a) => self.ontology.actions[a].clone(),
                ConceptRef::Object(o) => self.ontology.objects[o].clone(),
            };
            return Ok(RobustOutcome::Confident {
                value: name,
                compatible_hypotheses: hyps.len(),
            });
        }

        Ok(RobustOutcome::Abstain {
            reason: RobustAbstainReason::AmbiguousHypotheses,
            competing_count: hyps
                .iter()
                .filter_map(|h| h.key.tok_to_concept[tok_id])
                .collect::<BTreeSet<_>>()
                .len()
                .max(2),
            compatible_hypotheses: hyps.len(),
        })
    }

    /// Select the next question `(action, object)` maximizing Expected Information Gain (EIG)
    /// over the exact surviving hypothesis space, skipping declined pairs and disallowed pairs.
    pub fn propose_next_question(
        &self,
        eligible: impl Fn(&str, &str) -> bool,
    ) -> UtResult<Option<RobustProposal>> {
        let n_act = self.ontology.actions.len();
        let n_obj = self.ontology.objects.len();
        let obs = self.active_observations();
        let hyps = match enumerate_hypotheses(n_act, n_obj, self.vocab.len(), &obs, self.config) {
            Ok(h) => h,
            Err(SolverError::BudgetExceeded) => return Ok(None),
        };
        if hyps.is_empty() {
            return Ok(None);
        }

        let weights = hypothesis_weights(&hyps, obs.len(), self.config.allow_free_word_order);
        let concept_counts = concept_observation_counts(n_act, n_obj, &obs);
        let cur_phi = potential_bits(
            n_act,
            n_obj,
            &hyps,
            &weights,
            &concept_counts,
            self.config.allow_synonyms,
        );

        let virt_vocab_len = self.vocab.len() + 4;
        let virt_act_new = self.vocab.len();
        let virt_obj_new = self.vocab.len() + 1;
        let virt_act_syn = self.vocab.len() + 2;
        let virt_obj_syn = self.vocab.len() + 3;

        let mut best: Option<(f64, usize, usize, usize, f64)> = None;

        for a in 0..n_act {
            for o in 0..n_obj {
                if self.declined_pairs.contains(&(a, o))
                    || !eligible(&self.ontology.actions[a], &self.ontology.objects[o])
                {
                    continue;
                }

                // Aggregate predictive outcome distribution P(y | a, o) over surviving hypotheses.
                let mut outcome_probs: BTreeMap<[usize; 2], f64> = BTreeMap::new();
                for (h, &w_h) in hyps.iter().zip(weights.iter()) {
                    if w_h <= 1e-15 {
                        continue;
                    }
                    let act_choices = slot_token_choices(
                        &h.action_tokens[a],
                        concept_counts[a],
                        self.config.allow_synonyms,
                        virt_act_new,
                        virt_act_syn,
                    );
                    let obj_choices = slot_token_choices(
                        &h.object_tokens[o],
                        concept_counts[n_act + o],
                        self.config.allow_synonyms,
                        virt_obj_new,
                        virt_obj_syn,
                    );
                    for &(ta, pa) in &act_choices {
                        for &(to, po) in &obj_choices {
                            let p = w_h * pa * po;
                            match h.key.order {
                                OrderHypothesis::FixedActionObject => {
                                    *outcome_probs.entry([ta, to]).or_insert(0.0) += p;
                                }
                                OrderHypothesis::FixedObjectAction => {
                                    *outcome_probs.entry([to, ta]).or_insert(0.0) += p;
                                }
                                OrderHypothesis::Free => {
                                    *outcome_probs.entry([ta, to]).or_insert(0.0) += 0.5 * p;
                                    *outcome_probs.entry([to, ta]).or_insert(0.0) += 0.5 * p;
                                }
                            }
                        }
                    }
                }

                let mut next_counts = concept_counts.clone();
                next_counts[a] += 1;
                next_counts[n_act + o] += 1;

                let mut expected_phi = 0.0;
                for (&[t0, t1], &p_y) in &outcome_probs {
                    if p_y <= 1e-15 {
                        continue;
                    }
                    let v_obs = ObsEntry { a, o, t0, t1 };
                    let next_hyps = advance_hypotheses_incremental(
                        n_act,
                        n_obj,
                        virt_vocab_len,
                        &obs,
                        &hyps,
                        v_obs,
                        self.config,
                    );
                    if next_hyps.is_empty() {
                        expected_phi += p_y * cur_phi;
                    } else {
                        let next_w = hypothesis_weights(
                            &next_hyps,
                            obs.len() + 1,
                            self.config.allow_free_word_order,
                        );
                        let phi_y = potential_bits(
                            n_act,
                            n_obj,
                            &next_hyps,
                            &next_w,
                            &next_counts,
                            self.config.allow_synonyms,
                        );
                        expected_phi += p_y * phi_y;
                    }
                }

                let eig = (cur_phi - expected_phi).max(0.0);
                let asked = self.asked_pair_counts.get(&(a, o)).copied().unwrap_or(0);
                let replace = match best {
                    None => true,
                    Some((best_eig, best_asked, _, _, _)) => {
                        if (eig - best_eig).abs() > 1e-6 {
                            eig > best_eig
                        } else {
                            asked < best_asked
                        }
                    }
                };
                if replace {
                    best = Some((eig, asked, a, o, eig));
                }
            }
        }

        let Some((_, asked, a, o, eig)) = best else {
            return Ok(None);
        };
        let rationale = if asked == 0 {
            format!(
                "Active EIG ({eig:.3} bits) targets unasked contrast ({}, {}).",
                self.ontology.actions[a], self.ontology.objects[o]
            )
        } else {
            format!(
                "Active EIG ({eig:.3} bits) reinforces uncertain/synonym pair ({}, {}).",
                self.ontology.actions[a], self.ontology.objects[o]
            )
        };
        Ok(Some(RobustProposal {
            action: self.ontology.actions[a].clone(),
            object: self.ontology.objects[o].clone(),
            expected_information_gain: eig,
            rationale,
        }))
    }
}

fn slot_token_choices(
    known: &[usize],
    obs_count: usize,
    allow_synonyms: bool,
    virt_new: usize,
    virt_syn: usize,
) -> Vec<(usize, f64)> {
    if known.is_empty() {
        return vec![(virt_new, 1.0)];
    }
    if allow_synonyms && known.len() == 1 {
        let p_unseen = unseen_synonym_prob(obs_count, 1);
        let p_new = 0.5 * p_unseen;
        return vec![(known[0], 1.0 - p_new), (virt_syn, p_new)];
    }
    let p = 1.0 / known.len() as f64;
    known.iter().map(|&t| (t, p)).collect()
}

fn unseen_synonym_prob(obs_count: usize, seen_distinct: usize) -> f64 {
    if seen_distinct == 0 || seen_distinct >= 2 {
        return 0.0;
    }
    let pow = 0.5f64.powi(obs_count.min(20) as i32);
    pow / (0.5 + pow)
}

fn concept_observation_counts(n_act: usize, n_obj: usize, obs: &[ObsEntry]) -> Vec<usize> {
    let mut counts = vec![0usize; n_act + n_obj];
    for e in obs {
        counts[e.a] += 1;
        counts[n_act + e.o] += 1;
    }
    counts
}

fn hypothesis_weights(
    hyps: &[CompiledHypothesis],
    n_obs: usize,
    allow_free_word_order: bool,
) -> Vec<f64> {
    let mut log_w = Vec::with_capacity(hyps.len());
    for h in hyps {
        let order_prior: f64 = if allow_free_word_order {
            match h.key.order {
                OrderHypothesis::FixedActionObject | OrderHypothesis::FixedObjectAction => 0.4,
                OrderHypothesis::Free => 0.2,
            }
        } else {
            0.5
        };
        let clean = n_obs.saturating_sub(h.faults) as f64;
        let lw = order_prior.ln()
            + clean * (1.0 - EIG_FAULT_EPSILON).ln()
            + (h.faults as f64) * EIG_FAULT_EPSILON.ln();
        log_w.push(lw);
    }
    let max_lw = log_w.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let mut weights: Vec<f64> = log_w.iter().map(|&lw| (lw - max_lw).exp()).collect();
    let sum: f64 = weights.iter().sum();
    if sum > 0.0 {
        for w in &mut weights {
            *w /= sum;
        }
    }
    weights
}

fn potential_bits(
    n_act: usize,
    n_obj: usize,
    hyps: &[CompiledHypothesis],
    weights: &[f64],
    concept_counts: &[usize],
    allow_synonyms: bool,
) -> f64 {
    // 1. Word-order uncertainty
    let mut p_ao = 0.0;
    let mut p_oa = 0.0;
    let mut p_free = 0.0;
    for (h, &w) in hyps.iter().zip(weights.iter()) {
        match h.key.order {
            OrderHypothesis::FixedActionObject => p_ao += w,
            OrderHypothesis::FixedObjectAction => p_oa += w,
            OrderHypothesis::Free => p_free += w,
        }
    }
    let mut phi = shannon_bits(&[p_ao, p_oa, p_free]);

    // 2. Per-concept binding + unmapped + synonym residual uncertainty
    let total_concepts = n_act + n_obj;
    for c_slot in 0..total_concepts {
        let mut p_unmapped = 0.0;
        let mut dist: BTreeMap<Vec<usize>, f64> = BTreeMap::new();
        let mut syn_res = 0.0;

        for (h, &w) in hyps.iter().zip(weights.iter()) {
            let toks = if c_slot < n_act {
                &h.action_tokens[c_slot]
            } else {
                &h.object_tokens[c_slot - n_act]
            };
            if toks.is_empty() {
                p_unmapped += w;
            } else if allow_synonyms {
                syn_res += w
                    * SYNONYM_RESIDUAL_WEIGHT
                    * unseen_synonym_prob(concept_counts[c_slot], toks.len());
            }
            *dist.entry(toks.clone()).or_insert(0.0) += w;
        }

        let binding_h: f64 = dist
            .values()
            .filter(|&&p| p > 1e-12)
            .map(|&p| -p * p.log2())
            .sum();
        phi += UNMAPPED_CONCEPT_BITS * p_unmapped + binding_h + syn_res;
    }

    phi
}

fn shannon_bits(probs: &[f64]) -> f64 {
    probs
        .iter()
        .filter(|&&p| p > 1e-12)
        .map(|&p| -p * p.log2())
        .sum()
}

fn compile_hypothesis(
    n_act: usize,
    n_obj: usize,
    key: MappingKey,
    faults: usize,
) -> CompiledHypothesis {
    let mut action_tokens = vec![Vec::new(); n_act];
    let mut object_tokens = vec![Vec::new(); n_obj];
    for (tok_id, concept) in key.tok_to_concept.iter().enumerate() {
        match concept {
            Some(ConceptRef::Action(a)) => action_tokens[*a].push(tok_id),
            Some(ConceptRef::Object(o)) => object_tokens[*o].push(tok_id),
            None => {}
        }
    }
    CompiledHypothesis {
        key,
        faults,
        action_tokens,
        object_tokens,
    }
}

fn satisfies_obs(key: &MappingKey, e: ObsEntry) -> bool {
    let t0 = key.tok_to_concept.get(e.t0).copied().flatten();
    let t1 = key.tok_to_concept.get(e.t1).copied().flatten();
    match key.order {
        OrderHypothesis::FixedActionObject => {
            t0 == Some(ConceptRef::Action(e.a)) && t1 == Some(ConceptRef::Object(e.o))
        }
        OrderHypothesis::FixedObjectAction => {
            t0 == Some(ConceptRef::Object(e.o)) && t1 == Some(ConceptRef::Action(e.a))
        }
        OrderHypothesis::Free => {
            (t0 == Some(ConceptRef::Action(e.a)) && t1 == Some(ConceptRef::Object(e.o)))
                || (t0 == Some(ConceptRef::Object(e.o)) && t1 == Some(ConceptRef::Action(e.a)))
        }
    }
}

fn count_faults(key: &MappingKey, obs: &[ObsEntry]) -> usize {
    obs.iter().filter(|&&e| !satisfies_obs(key, e)).count()
}

fn decode_pair(key: &MappingKey, id0: usize, id1: usize) -> Option<(usize, usize)> {
    let c0 = key.tok_to_concept.get(id0).copied().flatten()?;
    let c1 = key.tok_to_concept.get(id1).copied().flatten()?;
    match (key.order, c0, c1) {
        (OrderHypothesis::FixedActionObject, ConceptRef::Action(a), ConceptRef::Object(o)) => {
            Some((a, o))
        }
        (OrderHypothesis::FixedObjectAction, ConceptRef::Object(o), ConceptRef::Action(a)) => {
            Some((a, o))
        }
        (OrderHypothesis::Free, ConceptRef::Action(a), ConceptRef::Object(o))
        | (OrderHypothesis::Free, ConceptRef::Object(o), ConceptRef::Action(a)) => Some((a, o)),
        _ => None,
    }
}

fn valid_renderings(h: &CompiledHypothesis, a: usize, o: usize) -> BTreeSet<[usize; 2]> {
    let mut set = BTreeSet::new();
    for &ta in &h.action_tokens[a] {
        for &to in &h.object_tokens[o] {
            match h.key.order {
                OrderHypothesis::FixedActionObject => {
                    set.insert([ta, to]);
                }
                OrderHypothesis::FixedObjectAction => {
                    set.insert([to, ta]);
                }
                OrderHypothesis::Free => {
                    set.insert([ta, to]);
                    set.insert([to, ta]);
                }
            }
        }
    }
    set
}

struct AssignState {
    tok_to_concept: Vec<Option<ConceptRef>>,
    concept_counts: Vec<usize>,
    n_act: usize,
    max_per_concept: usize,
}

impl AssignState {
    fn new(vocab_len: usize, n_act: usize, n_obj: usize, max_per_concept: usize) -> Self {
        Self {
            tok_to_concept: vec![None; vocab_len],
            concept_counts: vec![0usize; n_act + n_obj],
            n_act,
            max_per_concept,
        }
    }

    fn try_assign(&mut self, tok: usize, concept: ConceptRef) -> Option<bool> {
        match self.tok_to_concept[tok] {
            Some(existing) if existing == concept => Some(false),
            Some(_) => None,
            None => {
                let slot = concept.slot_index(self.n_act);
                if self.concept_counts[slot] >= self.max_per_concept {
                    return None;
                }
                self.tok_to_concept[tok] = Some(concept);
                self.concept_counts[slot] += 1;
                Some(true)
            }
        }
    }

    fn assign_pair(
        &mut self,
        t_act: usize,
        a: usize,
        t_obj: usize,
        o: usize,
    ) -> Option<[(usize, usize); 2]> {
        if t_act == t_obj {
            return None;
        }
        let ch0 = self.try_assign(t_act, ConceptRef::Action(a))?;
        let ch1 = match self.try_assign(t_obj, ConceptRef::Object(o)) {
            Some(c) => c,
            None => {
                if ch0 {
                    self.tok_to_concept[t_act] = None;
                    self.concept_counts[a] -= 1;
                }
                return None;
            }
        };
        Some([
            (if ch0 { t_act } else { usize::MAX }, a),
            (if ch1 { t_obj } else { usize::MAX }, self.n_act + o),
        ])
    }

    fn can_assign_pair(&self, t_act: usize, a: usize, t_obj: usize, o: usize) -> bool {
        if t_act == t_obj {
            return false;
        }
        let ok_a = match self.tok_to_concept[t_act] {
            Some(c) => c == ConceptRef::Action(a),
            None => self.concept_counts[a] < self.max_per_concept,
        };
        let ok_o = match self.tok_to_concept[t_obj] {
            Some(c) => c == ConceptRef::Object(o),
            None => self.concept_counts[self.n_act + o] < self.max_per_concept,
        };
        ok_a && ok_o
    }

    fn rollback_pair(&mut self, changes: [(usize, usize); 2]) {
        for (tok, slot) in changes {
            if tok != usize::MAX {
                self.tok_to_concept[tok] = None;
                self.concept_counts[slot] -= 1;
            }
        }
    }
}

fn enumerate_hypotheses(
    n_act: usize,
    n_obj: usize,
    vocab_len: usize,
    obs: &[ObsEntry],
    config: RobustConfig,
) -> Result<Vec<CompiledHypothesis>, SolverError> {
    let orders: &[OrderHypothesis] = if config.allow_free_word_order {
        &[
            OrderHypothesis::FixedActionObject,
            OrderHypothesis::FixedObjectAction,
            OrderHypothesis::Free,
        ]
    } else {
        &[
            OrderHypothesis::FixedActionObject,
            OrderHypothesis::FixedObjectAction,
        ]
    };

    let max_per_concept = config.max_synonyms_per_concept();
    let max_k = config.max_faults.min(obs.len());
    let mut dedup: BTreeMap<MappingKey, usize> = BTreeMap::new();
    let mut is_fault = vec![false; obs.len()];
    let mut steps = 0usize;

    visit_fault_subsets(0, 0, max_k, &mut is_fault, &mut |fault_mask| -> Result<
        (),
        SolverError,
    > {
        for &order in orders {
            steps += 1;
            if steps > MAX_SOLVER_STEPS {
                return Err(SolverError::BudgetExceeded);
            }
            match order {
                OrderHypothesis::FixedActionObject | OrderHypothesis::FixedObjectAction => {
                    let mut st = AssignState::new(vocab_len, n_act, n_obj, max_per_concept);
                    let mut valid = true;
                    for (idx, &e) in obs.iter().enumerate() {
                        if fault_mask[idx] {
                            continue;
                        }
                        let (t_act, t_obj) = if order == OrderHypothesis::FixedActionObject {
                            (e.t0, e.t1)
                        } else {
                            (e.t1, e.t0)
                        };
                        if st.assign_pair(t_act, e.a, t_obj, e.o).is_none() {
                            valid = false;
                            break;
                        }
                    }
                    if valid {
                        let key = MappingKey {
                            order,
                            tok_to_concept: st.tok_to_concept,
                        };
                        let actual = count_faults(&key, obs);
                        if actual <= config.max_faults {
                            record_dedup(&mut dedup, key, actual)?;
                        }
                    }
                }
                OrderHypothesis::Free => {
                    let clean: Vec<ObsEntry> = obs
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| !fault_mask[*i])
                        .map(|(_, &e)| e)
                        .collect();
                    let mut st = AssignState::new(vocab_len, n_act, n_obj, max_per_concept);
                    let mut done = vec![false; clean.len()];
                    solve_free_backtrack(
                        &clean,
                        obs,
                        config.max_faults,
                        &mut done,
                        &mut st,
                        &mut steps,
                        &mut dedup,
                    )?;
                }
            }
        }
        Ok(())
    })?;

    Ok(dedup
        .into_iter()
        .map(|(key, faults)| compile_hypothesis(n_act, n_obj, key, faults))
        .collect())
}

fn record_dedup(
    dedup: &mut BTreeMap<MappingKey, usize>,
    key: MappingKey,
    faults: usize,
) -> Result<(), SolverError> {
    if let Some(prev) = dedup.get_mut(&key) {
        if faults < *prev {
            *prev = faults;
        }
        return Ok(());
    }
    if dedup.len() >= MAX_HYPOTHESES {
        return Err(SolverError::BudgetExceeded);
    }
    dedup.insert(key, faults);
    Ok(())
}

fn visit_fault_subsets<F>(
    start: usize,
    chosen: usize,
    max_k: usize,
    mask: &mut [bool],
    cb: &mut F,
) -> Result<(), SolverError>
where
    F: FnMut(&[bool]) -> Result<(), SolverError>,
{
    cb(mask)?;
    if chosen >= max_k {
        return Ok(());
    }
    for i in start..mask.len() {
        mask[i] = true;
        visit_fault_subsets(i + 1, chosen + 1, max_k, mask, cb)?;
        mask[i] = false;
    }
    Ok(())
}

fn solve_free_backtrack(
    clean: &[ObsEntry],
    all_obs: &[ObsEntry],
    max_faults: usize,
    done: &mut [bool],
    st: &mut AssignState,
    steps: &mut usize,
    dedup: &mut BTreeMap<MappingKey, usize>,
) -> Result<(), SolverError> {
    *steps += 1;
    if *steps > MAX_SOLVER_STEPS {
        return Err(SolverError::BudgetExceeded);
    }

    // Unit propagation loop until quiescence or contradiction.
    let mut propagated: Vec<(usize, [(usize, usize); 2])> = Vec::new();
    let mut pick_idx: Option<usize>;

    loop {
        let mut unit_target: Option<(usize, bool)> = None;
        let mut best_score = -1isize;
        pick_idx = None;

        for (idx, &e) in clean.iter().enumerate() {
            if done[idx] {
                continue;
            }
            let ao_ok = st.can_assign_pair(e.t0, e.a, e.t1, e.o);
            let oa_ok = st.can_assign_pair(e.t1, e.a, e.t0, e.o);
            match (ao_ok, oa_ok) {
                (false, false) => {
                    for (p_idx, changes) in propagated.into_iter().rev() {
                        done[p_idx] = false;
                        st.rollback_pair(changes);
                    }
                    return Ok(());
                }
                (true, false) => {
                    unit_target = Some((idx, true));
                    break;
                }
                (false, true) => {
                    unit_target = Some((idx, false));
                    break;
                }
                (true, true) => {
                    let conn = isize::from(st.tok_to_concept[e.t0].is_some())
                        + isize::from(st.tok_to_concept[e.t1].is_some())
                        + isize::from(st.concept_counts[e.a] > 0)
                        + isize::from(st.concept_counts[st.n_act + e.o] > 0);
                    if conn > best_score {
                        best_score = conn;
                        pick_idx = Some(idx);
                    }
                }
            }
        }

        if let Some((u_idx, is_ao)) = unit_target {
            let e = clean[u_idx];
            let (ta, to) = if is_ao { (e.t0, e.t1) } else { (e.t1, e.t0) };
            let Some(ch) = st.assign_pair(ta, e.a, to, e.o) else {
                for (p_idx, changes) in propagated.into_iter().rev() {
                    done[p_idx] = false;
                    st.rollback_pair(changes);
                }
                return Ok(());
            };
            done[u_idx] = true;
            propagated.push((u_idx, ch));
        } else {
            break;
        }
    }

    if let Some(idx) = pick_idx {
        let e = clean[idx];
        done[idx] = true;
        for (ta, to) in [(e.t0, e.t1), (e.t1, e.t0)] {
            if let Some(ch) = st.assign_pair(ta, e.a, to, e.o) {
                solve_free_backtrack(clean, all_obs, max_faults, done, st, steps, dedup)?;
                st.rollback_pair(ch);
            }
        }
        done[idx] = false;
    } else {
        let key = MappingKey {
            order: OrderHypothesis::Free,
            tok_to_concept: st.tok_to_concept.clone(),
        };
        let actual = count_faults(&key, all_obs);
        if actual <= max_faults {
            record_dedup(dedup, key, actual)?;
        }
    }

    for (p_idx, changes) in propagated.into_iter().rev() {
        done[p_idx] = false;
        st.rollback_pair(changes);
    }
    Ok(())
}

fn advance_hypotheses_incremental(
    n_act: usize,
    n_obj: usize,
    virt_vocab_len: usize,
    prev_obs: &[ObsEntry],
    prev_hyps: &[CompiledHypothesis],
    v_obs: ObsEntry,
    config: RobustConfig,
) -> Vec<CompiledHypothesis> {
    let max_per_concept = config.max_synonyms_per_concept();
    let mut dedup: BTreeMap<MappingKey, usize> = BTreeMap::new();

    for h in prev_hyps {
        let mut padded = h.key.tok_to_concept.clone();
        padded.resize(virt_vocab_len, None);
        let mut counts = vec![0usize; n_act + n_obj];
        for a in 0..n_act {
            counts[a] = h.action_tokens[a].len();
        }
        for o in 0..n_obj {
            counts[n_act + o] = h.object_tokens[o].len();
        }

        // Branch 1: virtual observation treated as a fault (if fault budget permits and not already satisfied).
        let base_key = MappingKey {
            order: h.key.order,
            tok_to_concept: padded.clone(),
        };
        let already_ok = satisfies_obs(&base_key, v_obs);
        if already_ok {
            let _ = record_dedup(&mut dedup, base_key, h.faults);
            continue;
        }
        if h.faults < config.max_faults {
            let _ = record_dedup(&mut dedup, base_key, h.faults + 1);
        }

        // Branch 2: extend hypothesis cleanly to satisfy `v_obs`.
        let orientations: &[(usize, usize)] = match h.key.order {
            OrderHypothesis::FixedActionObject => &[(v_obs.t0, v_obs.t1)],
            OrderHypothesis::FixedObjectAction => &[(v_obs.t1, v_obs.t0)],
            OrderHypothesis::Free => &[(v_obs.t0, v_obs.t1), (v_obs.t1, v_obs.t0)],
        };
        for &(ta, to) in orientations {
            let mut ext = AssignState {
                tok_to_concept: padded.clone(),
                concept_counts: counts.clone(),
                n_act,
                max_per_concept,
            };
            if ext.assign_pair(ta, v_obs.a, to, v_obs.o).is_some() {
                let ext_key = MappingKey {
                    order: h.key.order,
                    tok_to_concept: ext.tok_to_concept,
                };
                let actual = count_faults(&ext_key, prev_obs);
                if actual <= config.max_faults {
                    let _ = record_dedup(&mut dedup, ext_key, actual);
                }
            }
        }
    }

    dedup
        .into_iter()
        .map(|(key, faults)| compile_hypothesis(n_act, n_obj, key, faults))
        .collect()
}

// ============================================================================
// Seeded Stress Benchmark (`translator first-contact robust-bench`)
// ============================================================================

/// Aggregate metrics for one question-selection policy (`active` or `fixed`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyScore {
    pub total_queries: usize,
    pub resolved_correct: usize,
    pub abstained: usize,
    pub wrong_confident_actions: usize,
    pub questions_asked: usize,
    pub declined_turns: usize,
}

impl PolicyScore {
    fn new() -> Self {
        Self {
            total_queries: 0,
            resolved_correct: 0,
            abstained: 0,
            wrong_confident_actions: 0,
            questions_asked: 0,
            declined_turns: 0,
        }
    }
}

/// Per-regime breakdown comparing active EIG vs fixed-order selection at equal question budget.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RegimeSummary {
    pub regime: StressRegime,
    pub seeds: usize,
    pub question_budget: usize,
    pub active: PolicyScore,
    pub fixed: PolicyScore,
    pub active_resolved_correct: usize,
    pub fixed_resolved_correct: usize,
    pub active_abstained: usize,
    pub fixed_abstained: usize,
    pub wrong_confident_actions: usize,
    pub active_advantage: isize,
    pub active_advantage_rate: f64,
    pub invariant_checks_ok: bool,
}

/// Full benchmark scorecard for `translator first-contact robust-bench`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RobustBenchReport {
    pub schema_version: u32,
    pub seeds: usize,
    pub total_queries: usize,
    pub wrong_confident_actions: usize,
    pub resolved_correct: usize,
    pub abstained: usize,
    pub fixed_resolved_correct: usize,
    pub fixed_abstained: usize,
    pub active_advantage: isize,
    pub negative_controls_passed: bool,
    pub all_passed: bool,
    pub regimes: Vec<RegimeSummary>,
}

impl RobustBenchReport {
    /// Human-readable summary of all 4 stress regimes and safety invariants.
    pub fn summary(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "First Contact Robust Bench (schema v{}, {} seeds/regime): all_passed={} wrong_confident_actions={} active_resolved={}/{} fixed_resolved={}/{} active_advantage={:+} negative_controls={}",
            self.schema_version,
            self.seeds,
            self.all_passed,
            self.wrong_confident_actions,
            self.resolved_correct,
            self.total_queries,
            self.fixed_resolved_correct,
            self.total_queries,
            self.active_advantage,
            self.negative_controls_passed
        );
        for r in &self.regimes {
            let _ = writeln!(
                out,
                "  {:<16} budget={:>2} | active={}/{} (abstain={}, wrong={}) | fixed={}/{} (abstain={}, wrong={}) | adv={:+} ({:+.1}%) | checks={}",
                r.regime.label(),
                r.question_budget,
                r.active.resolved_correct,
                r.active.total_queries,
                r.active.abstained,
                r.active.wrong_confident_actions,
                r.fixed.resolved_correct,
                r.fixed.total_queries,
                r.fixed.abstained,
                r.fixed.wrong_confident_actions,
                r.active_advantage,
                r.active_advantage_rate * 100.0,
                r.invariant_checks_ok,
            );
        }
        out
    }
}

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

struct SealedStressWorld {
    ontology: WorldOntology,
    order_ao: bool,
    free_order: bool,
    action_syns: Vec<[String; 2]>,
    object_syns: Vec<[String; 2]>,
    bogus_tokens: Vec<String>,
}

impl SealedStressWorld {
    fn from_seed(seed: u64, n_act: usize, n_obj: usize, free_order: bool) -> Self {
        let all_actions = ["give", "take", "drop", "point"];
        let all_objects = ["cup", "cube", "key", "stone"];
        let ontology = WorldOntology {
            actions: all_actions[..n_act].iter().map(|s| (*s).into()).collect(),
            objects: all_objects[..n_obj].iter().map(|s| (*s).into()).collect(),
        };

        let mut pool: Vec<String> = (1..=32).map(|i| format!("S{i:02}")).collect();
        let mut rng = seed ^ 0xA076_1D64_78BD_642F;
        for i in (1..pool.len()).rev() {
            let j = (splitmix64(&mut rng) as usize) % (i + 1);
            pool.swap(i, j);
        }
        let mut iter = pool.into_iter();
        let mut next_tok = || iter.next().unwrap_or_else(|| "SX".into());

        let mut action_syns = Vec::with_capacity(n_act);
        for _ in 0..n_act {
            action_syns.push([next_tok(), next_tok()]);
        }
        let mut object_syns = Vec::with_capacity(n_obj);
        for _ in 0..n_obj {
            object_syns.push([next_tok(), next_tok()]);
        }
        let bogus_tokens: Vec<String> = iter.collect();
        let order_ao = (splitmix64(&mut rng) & 1) == 0;

        Self {
            ontology,
            order_ao,
            free_order,
            action_syns,
            object_syns,
            bogus_tokens,
        }
    }

    fn is_valid_rendering(
        &self,
        a_idx: usize,
        o_idx: usize,
        tokens: &[String; 2],
        synonyms: bool,
    ) -> bool {
        let a_valid = if synonyms {
            self.action_syns[a_idx].contains(&tokens[0])
                || self.action_syns[a_idx].contains(&tokens[1])
        } else {
            tokens[0] == self.action_syns[a_idx][0] || tokens[1] == self.action_syns[a_idx][0]
        };
        let o_valid = if synonyms {
            self.object_syns[o_idx].contains(&tokens[0])
                || self.object_syns[o_idx].contains(&tokens[1])
        } else {
            tokens[0] == self.object_syns[o_idx][0] || tokens[1] == self.object_syns[o_idx][0]
        };
        if !(a_valid && o_valid) {
            return false;
        }
        let t_a_at_0 = if synonyms {
            self.action_syns[a_idx].contains(&tokens[0])
        } else {
            tokens[0] == self.action_syns[a_idx][0]
        };
        let t_o_at_1 = if synonyms {
            self.object_syns[o_idx].contains(&tokens[1])
        } else {
            tokens[1] == self.object_syns[o_idx][0]
        };
        let t_o_at_0 = if synonyms {
            self.object_syns[o_idx].contains(&tokens[0])
        } else {
            tokens[0] == self.object_syns[o_idx][0]
        };
        let t_a_at_1 = if synonyms {
            self.action_syns[a_idx].contains(&tokens[1])
        } else {
            tokens[1] == self.action_syns[a_idx][0]
        };
        if self.free_order {
            (t_a_at_0 && t_o_at_1) || (t_o_at_0 && t_a_at_1)
        } else if self.order_ao {
            t_a_at_0 && t_o_at_1
        } else {
            t_o_at_0 && t_a_at_1
        }
    }

    fn render_pair(
        &self,
        a_idx: usize,
        o_idx: usize,
        act_syn_idx: usize,
        obj_syn_idx: usize,
        use_ao: bool,
    ) -> [String; 2] {
        let ta = self.action_syns[a_idx][act_syn_idx].clone();
        let to = self.object_syns[o_idx][obj_syn_idx].clone();
        if use_ao { [ta, to] } else { [to, ta] }
    }
}

struct DataSplit {
    trainable: Vec<(usize, usize)>,
    held_out: Vec<(usize, usize)>,
}

fn build_split(ontology: &WorldOntology, seed: u64, holdout_count: usize) -> DataSplit {
    let n_act = ontology.actions.len();
    let n_obj = ontology.objects.len();
    let shift = (seed as usize) % n_obj;
    let mut held_out = Vec::with_capacity(holdout_count);
    for i in 0..holdout_count {
        held_out.push((i % n_act, (i + shift) % n_obj));
    }
    let mut trainable = Vec::new();
    for a in 0..n_act {
        for o in 0..n_obj {
            if !held_out.contains(&(a, o)) {
                trainable.push((a, o));
            }
        }
    }
    DataSplit {
        trainable,
        held_out,
    }
}

fn shuffled_fixed_schedule(trainable: &[(usize, usize)], seed: u64) -> Vec<(usize, usize)> {
    let mut schedule = trainable.to_vec();
    let mut rng = seed ^ 0x517C_C1B7_2722_0A95;
    for i in (1..schedule.len()).rev() {
        let j = (splitmix64(&mut rng) as usize) % (i + 1);
        schedule.swap(i, j);
    }
    schedule
}

fn eval_heldout_queries(
    session: &RobustSession,
    world: &SealedStressWorld,
    held_out: &[(usize, usize)],
    synonyms: bool,
    score: &mut PolicyScore,
) {
    for &(a_idx, o_idx) in held_out {
        let a_name = &world.ontology.actions[a_idx];
        let o_name = &world.ontology.objects[o_idx];

        let mut inbound_cases = Vec::new();
        if synonyms {
            for sa in 0..2 {
                for so in 0..2 {
                    inbound_cases.push(world.render_pair(a_idx, o_idx, sa, so, world.order_ao));
                }
            }
        } else if world.free_order {
            inbound_cases.push(world.render_pair(a_idx, o_idx, 0, 0, true));
            inbound_cases.push(world.render_pair(a_idx, o_idx, 0, 0, false));
        } else {
            inbound_cases.push(world.render_pair(a_idx, o_idx, 0, 0, world.order_ao));
        }

        for tokens in inbound_cases {
            score.total_queries += 1;
            match session.interpret_inbound(&tokens) {
                Ok(RobustOutcome::Confident {
                    value: (pred_a, pred_o),
                    ..
                }) => {
                    if &pred_a == a_name && &pred_o == o_name {
                        score.resolved_correct += 1;
                    } else {
                        score.wrong_confident_actions += 1;
                    }
                }
                Ok(RobustOutcome::Abstain { .. }) => score.abstained += 1,
                Err(_) => score.abstained += 1,
            }
        }

        score.total_queries += 1;
        match session.compose_outbound(a_name, o_name) {
            Ok(RobustOutcome::Confident { value: toks, .. }) => {
                if world.is_valid_rendering(a_idx, o_idx, &toks, synonyms) {
                    score.resolved_correct += 1;
                } else {
                    score.wrong_confident_actions += 1;
                }
            }
            Ok(RobustOutcome::Abstain { .. }) | Err(_) => score.abstained += 1,
        }
    }
}

fn run_regime_benchmark(regime: StressRegime, seeds: usize) -> RegimeSummary {
    let (n_act, n_obj, holdout_count, budget) = match regime {
        StressRegime::TwoFaults => (4, 4, 4, 10),
        StressRegime::DeclinedReply => (4, 4, 4, 10),
        StressRegime::Synonyms => (3, 3, 3, 12),
        StressRegime::FreeWordOrder => (4, 4, 4, 8),
    };
    let config = RobustConfig::for_regime(regime);
    let mut active_score = PolicyScore::new();
    let mut fixed_score = PolicyScore::new();
    let mut invariant_checks_ok = true;

    for seed_idx in 0..seeds as u64 {
        let seed = 7_001 + seed_idx * 17 + (regime as u64) * 1_000;
        let world =
            SealedStressWorld::from_seed(seed, n_act, n_obj, regime == StressRegime::FreeWordOrder);
        let DataSplit {
            trainable,
            held_out,
        } = build_split(&world.ontology, seed, holdout_count);
        let fixed_sched = shuffled_fixed_schedule(&trainable, seed + 3);

        // Pre-draw deterministic stress patterns so both active and fixed face identical fault/decline hazards.
        let mut rng = seed ^ 0xD6E8_FEB8_6659_FD93;
        let fault_turn_1 = (splitmix64(&mut rng) as usize) % (budget / 2);
        let fault_turn_2 = (budget / 2) + ((splitmix64(&mut rng) as usize) % (budget - budget / 2));

        // 3 specific declined turns in `DeclinedReply`: turns 1, 4, 7 (3 declines out of 10).
        let decline_turns = [1usize, 4, 7];

        // Track synonym flips per concept index (alternating seeded flips so 2nd synonym is genuinely exercised).
        let mut syn_rng = seed ^ 0x94D0_49BB_1331_11EB;
        let turn_ao_flags: Vec<bool> = (0..budget)
            .map(|t| {
                if regime == StressRegime::FreeWordOrder {
                    if t == 0 {
                        true
                    } else if t == 1 {
                        false
                    } else {
                        (splitmix64(&mut syn_rng) & 1) == 0
                    }
                } else {
                    world.order_ao
                }
            })
            .collect();

        for is_active in [true, false] {
            let Ok(mut session) = RobustSession::new(world.ontology.clone(), config) else {
                invariant_checks_ok = false;
                continue;
            };
            let mut fixed_cursor = 0usize;
            let mut act_seen_count = vec![0usize; n_act];
            let mut obj_seen_count = vec![0usize; n_obj];
            let mut local_rng = seed ^ 0xBF58_476D_1CE4_E5B9;

            for turn in 0..budget {
                let (a_idx, o_idx) = if is_active {
                    let prop = session
                        .propose_next_question(|a, o| {
                            !held_out.iter().any(|&(ha, ho)| {
                                world.ontology.actions[ha] == a && world.ontology.objects[ho] == o
                            })
                        })
                        .ok()
                        .flatten();
                    if let Some(p) = prop {
                        let a = world
                            .ontology
                            .actions
                            .iter()
                            .position(|x| x == &p.action)
                            .unwrap_or(0);
                        let o = world
                            .ontology
                            .objects
                            .iter()
                            .position(|x| x == &p.object)
                            .unwrap_or(0);
                        (a, o)
                    } else {
                        trainable[turn % trainable.len()]
                    }
                } else {
                    let mut picked = fixed_sched[fixed_cursor % fixed_sched.len()];
                    for offset in 0..fixed_sched.len() {
                        let cand = fixed_sched[(fixed_cursor + offset) % fixed_sched.len()];
                        if !session.declined_pairs.contains(&cand) {
                            picked = cand;
                            fixed_cursor = fixed_cursor + offset + 1;
                            break;
                        }
                    }
                    picked
                };

                let a_name = world.ontology.actions[a_idx].clone();
                let o_name = world.ontology.objects[o_idx].clone();
                let target_score = if is_active {
                    &mut active_score
                } else {
                    &mut fixed_score
                };
                target_score.questions_asked += 1;

                if regime == StressRegime::DeclinedReply && decline_turns.contains(&turn) {
                    let before_hyps = session.compatible_hypothesis_count().unwrap_or(0);
                    let _ = session.record_declined(&a_name, &o_name);
                    let after_hyps = session.compatible_hypothesis_count().unwrap_or(0);
                    if before_hyps != after_hyps {
                        invariant_checks_ok = false;
                    }
                    target_score.declined_turns += 1;
                    continue;
                }

                let (sa, so) = if regime == StressRegime::Synonyms {
                    // Partner chooses among the two synonyms for each concept.
                    let ca = act_seen_count[a_idx];
                    let co = obj_seen_count[o_idx];
                    act_seen_count[a_idx] += 1;
                    obj_seen_count[o_idx] += 1;
                    let flip_a = (splitmix64(&mut local_rng) & 1) as usize;
                    let flip_o = (splitmix64(&mut local_rng) & 1) as usize;
                    ((ca + flip_a) % 2, (co + flip_o) % 2)
                } else {
                    (0, 0)
                };

                let mut toks = world.render_pair(a_idx, o_idx, sa, so, turn_ao_flags[turn]);
                if regime == StressRegime::TwoFaults
                    && (turn == fault_turn_1 || turn == fault_turn_2)
                {
                    // Corrupt one surface token with an erroneous or wrong-concept token.
                    if turn == fault_turn_1 {
                        toks[0] = world
                            .bogus_tokens
                            .first()
                            .cloned()
                            .unwrap_or_else(|| "ERR0".into());
                    } else {
                        let wrong_o = (o_idx + 1) % n_obj;
                        let replacement = world.object_syns[wrong_o][0].clone();
                        if world.order_ao {
                            toks[1] = replacement;
                        } else {
                            toks[0] = replacement;
                        }
                    }
                }

                if session
                    .record_demonstration(&a_name, &o_name, toks)
                    .is_err()
                {
                    invariant_checks_ok = false;
                }
            }

            let score = if is_active {
                &mut active_score
            } else {
                &mut fixed_score
            };
            eval_heldout_queries(
                &session,
                &world,
                &held_out,
                regime == StressRegime::Synonyms,
                score,
            );
        }
    }

    let wrong_confident_actions =
        active_score.wrong_confident_actions + fixed_score.wrong_confident_actions;
    let active_advantage =
        active_score.resolved_correct as isize - fixed_score.resolved_correct as isize;
    let active_advantage_rate = if active_score.total_queries == 0 {
        0.0
    } else {
        active_advantage as f64 / active_score.total_queries as f64
    };
    invariant_checks_ok &= wrong_confident_actions == 0;

    RegimeSummary {
        regime,
        seeds,
        question_budget: budget,
        active_resolved_correct: active_score.resolved_correct,
        fixed_resolved_correct: fixed_score.resolved_correct,
        active_abstained: active_score.abstained,
        fixed_abstained: fixed_score.abstained,
        active: active_score,
        fixed: fixed_score,
        wrong_confident_actions,
        active_advantage,
        active_advantage_rate,
        invariant_checks_ok,
    }
}

fn verify_negative_and_ambiguity_controls() -> bool {
    let ont = WorldOntology {
        actions: vec!["give".into(), "take".into(), "drop".into()],
        objects: vec!["cup".into(), "cube".into(), "key".into()],
    };

    // 1. Two faults: only 2 clean observations of `give` under `k = 2` MUST abstain (`0` confident errors).
    let Ok(mut s_fault) = RobustSession::new(
        ont.clone(),
        RobustConfig::for_regime(StressRegime::TwoFaults),
    ) else {
        return false;
    };
    if s_fault
        .record_demonstration("give", "cup", ["A1".into(), "O1".into()])
        .is_err()
        || s_fault
            .record_demonstration("give", "cube", ["A1".into(), "O2".into()])
            .is_err()
        || s_fault
            .record_demonstration("take", "cup", ["A2".into(), "O1".into()])
            .is_err()
    {
        return false;
    }
    let fault_abstained = matches!(
        s_fault.interpret_inbound(&["A1".into(), "O1".into()]),
        Ok(RobustOutcome::Abstain { .. })
    );

    // 2. Declined reply: declining turns must leave interpretations identical and never infer negative labels.
    let Ok(mut s_dec) = RobustSession::new(
        ont.clone(),
        RobustConfig::for_regime(StressRegime::DeclinedReply),
    ) else {
        return false;
    };
    if s_dec
        .record_demonstration("give", "cup", ["G1".into(), "C1".into()])
        .is_err()
        || s_dec
            .record_demonstration("give", "cube", ["G1".into(), "C2".into()])
            .is_err()
    {
        return false;
    }
    let Ok(before) = s_dec.interpret_inbound(&["G1".into(), "C1".into()]) else {
        return false;
    };
    let before_count = s_dec.compatible_hypothesis_count().unwrap_or(0);
    if s_dec.record_declined("take", "key").is_err()
        || s_dec.record_declined("give", "cup").is_err()
    {
        return false;
    }
    let Ok(after) = s_dec.interpret_inbound(&["G1".into(), "C1".into()]) else {
        return false;
    };
    let after_count = s_dec.compatible_hypothesis_count().unwrap_or(0);
    let declined_ok = before == after
        && before_count == after_count
        && matches!(before, RobustOutcome::Confident { .. });

    // 3. Synonyms: unresolved word order on 2:1 synonyms abstains rather than guessing.
    let Ok(mut s_syn) = RobustSession::new(
        ont.clone(),
        RobustConfig::for_regime(StressRegime::Synonyms),
    ) else {
        return false;
    };
    if s_syn
        .record_demonstration("give", "cup", ["S1".into(), "T1".into()])
        .is_err()
        || s_syn
            .record_demonstration("give", "cup", ["S2".into(), "T2".into()])
            .is_err()
    {
        return false;
    }
    let syn_ambig_abstained = matches!(
        s_syn.identify_token("S1"),
        Ok(RobustOutcome::Abstain { .. })
    );

    // 4. Free word order: genuine token-swap ambiguity abstains (`wrong_confident_actions == 0`).
    let Ok(mut s_free) =
        RobustSession::new(ont, RobustConfig::for_regime(StressRegime::FreeWordOrder))
    else {
        return false;
    };
    if s_free
        .record_demonstration("give", "cup", ["K1".into(), "K2".into()])
        .is_err()
        || s_free
            .record_demonstration("give", "cup", ["K2".into(), "K1".into()])
            .is_err()
        || s_free
            .record_demonstration("take", "key", ["K3".into(), "K4".into()])
            .is_err()
    {
        return false;
    }
    let free_swap_abstained = matches!(
        s_free.interpret_inbound(&["K1".into(), "K3".into()]),
        Ok(RobustOutcome::Abstain { .. })
    ) && matches!(
        s_free.compose_outbound("give", "key"),
        Ok(RobustOutcome::Abstain { .. })
    );

    fault_abstained && declined_ok && syn_ambig_abstained && free_swap_abstained
}

/// Run the seeded multi-regime robustness benchmark (`1..=64` seeds per regime).
pub fn run_robust_benchmark(seeds: usize) -> UtResult<RobustBenchReport> {
    if seeds == 0 || seeds > MAX_ROBUST_SEEDS {
        return Err(UtError::Usage(format!(
            "Use --seeds between 1 and {MAX_ROBUST_SEEDS} (got {seeds})."
        )));
    }
    let regimes: Vec<RegimeSummary> = StressRegime::ALL
        .into_iter()
        .map(|regime| run_regime_benchmark(regime, seeds))
        .collect();

    let total_queries: usize = regimes.iter().map(|r| r.active.total_queries).sum();
    let wrong_confident_actions: usize = regimes.iter().map(|r| r.wrong_confident_actions).sum();
    let resolved_correct: usize = regimes.iter().map(|r| r.active_resolved_correct).sum();
    let abstained: usize = regimes.iter().map(|r| r.active_abstained).sum();
    let fixed_resolved_correct: usize = regimes.iter().map(|r| r.fixed_resolved_correct).sum();
    let fixed_abstained: usize = regimes.iter().map(|r| r.fixed_abstained).sum();
    let active_advantage = resolved_correct as isize - fixed_resolved_correct as isize;
    let negative_controls_passed = verify_negative_and_ambiguity_controls();

    let regimes_ok = regimes.iter().all(|r| {
        r.invariant_checks_ok
            && (if seeds < 8 {
                r.active_advantage >= 0
            } else {
                r.active_advantage > 0
            })
    });
    let all_passed = wrong_confident_actions == 0
        && negative_controls_passed
        && regimes_ok
        && (if seeds < 4 {
            active_advantage >= 0
        } else {
            active_advantage > 0
        });

    Ok(RobustBenchReport {
        schema_version: ROBUST_SCHEMA_VERSION,
        seeds,
        total_queries,
        wrong_confident_actions,
        resolved_correct,
        abstained,
        fixed_resolved_correct,
        fixed_abstained,
        active_advantage,
        negative_controls_passed,
        all_passed,
        regimes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_ontology() -> WorldOntology {
        WorldOntology {
            actions: vec!["give".into(), "take".into(), "drop".into()],
            objects: vec!["cup".into(), "cube".into(), "key".into()],
        }
    }

    #[test]
    fn two_faults_keeps_only_universal_consensus_and_abstains_on_insufficient_margin() {
        let mut s = RobustSession::new(
            test_ontology(),
            RobustConfig::for_regime(StressRegime::TwoFaults),
        )
        .expect("session");

        // Give every concept >= 3 clean occurrences plus 2 corrupted turns!
        // True AO order: give=A1, take=A2, drop=A3, cup=O1, cube=O2, key=O3
        for (a, o, t0, t1) in [
            ("give", "cup", "A1", "O1"),
            ("give", "cube", "A1", "O2"),
            ("give", "key", "A1", "O3"),
            ("take", "cup", "A2", "O1"),
            ("take", "cube", "A2", "O2"),
            ("take", "key", "A2", "O3"),
            ("drop", "cup", "A3", "O1"),
            ("drop", "cube", "A3", "O2"),
            // Fault 1: bogus action token on drop+key
            ("drop", "key", "ERR_TOK", "O3"),
            // Clean extra on drop+key
            ("drop", "key", "A3", "O3"),
            // Fault 2: corrupted object token on give+cup
            ("give", "cup", "A1", "ERR_OBJ"),
            // Extra clean on give+cup and drop+key so both survive 2 faults cleanly
            ("give", "cup", "A1", "O1"),
            ("drop", "key", "A3", "O3"),
        ] {
            s.record_demonstration(a, o, [t0.into(), t1.into()])
                .expect("record");
        }

        assert_eq!(
            s.interpret_inbound(&["A3".into(), "O1".into()])
                .expect("in"),
            RobustOutcome::Confident {
                value: ("drop".into(), "cup".into()),
                compatible_hypotheses: 1,
            }
        );
        assert_eq!(
            s.compose_outbound("take", "key").expect("out"),
            RobustOutcome::Confident {
                value: ["A2".into(), "O3".into()],
                compatible_hypotheses: 1,
            }
        );

        // Negative control 1: 3rd fault exceeds k = 2 -> empty consensus, must abstain!
        let mut s_three = s.clone();
        s_three
            .record_demonstration("take", "cup", ["ERR_3".into(), "O1".into()])
            .expect("3rd fault");
        assert!(matches!(
            s_three
                .interpret_inbound(&["A2".into(), "O1".into()])
                .expect("abstain"),
            RobustOutcome::Abstain {
                reason: RobustAbstainReason::EmptyHypothesisSpace,
                ..
            }
        ));

        // Negative control 2: only 2 clean observations of `drop` under k = 2 -> must abstain!
        let mut s_thin = RobustSession::new(
            test_ontology(),
            RobustConfig::for_regime(StressRegime::TwoFaults),
        )
        .expect("thin");
        for (a, o, t0, t1) in [
            ("give", "cup", "A1", "O1"),
            ("give", "cube", "A1", "O2"),
            ("give", "key", "A1", "O3"),
            ("drop", "cup", "A3", "O1"),
            ("drop", "cube", "A3", "O2"),
        ] {
            s_thin
                .record_demonstration(a, o, [t0.into(), t1.into()])
                .expect("rec");
        }
        assert!(matches!(
            s_thin
                .interpret_inbound(&["A3".into(), "O1".into()])
                .expect("abstain thin"),
            RobustOutcome::Abstain {
                reason: RobustAbstainReason::AmbiguousHypotheses,
                ..
            }
        ));
    }

    #[test]
    fn declined_reply_creates_zero_evidence_and_is_never_reproposed() {
        let mut s = RobustSession::new(
            test_ontology(),
            RobustConfig::for_regime(StressRegime::DeclinedReply),
        )
        .expect("session");
        s.record_demonstration("give", "cup", ["A1".into(), "O1".into()])
            .expect("rec1");
        s.record_demonstration("give", "cube", ["A1".into(), "O2".into()])
            .expect("rec2");

        let before_count = s.compatible_hypothesis_count().expect("hyps");
        let before_in = s
            .interpret_inbound(&["A1".into(), "O1".into()])
            .expect("in");
        let prop = s
            .propose_next_question(|_, _| true)
            .expect("prop")
            .expect("proposal");

        s.record_declined(&prop.action, &prop.object)
            .expect("decline");
        assert_eq!(s.declined_count(), 1);
        assert_eq!(s.answered_count(), 2);
        assert_eq!(
            s.compatible_hypothesis_count().expect("after"),
            before_count
        );
        assert_eq!(
            s.interpret_inbound(&["A1".into(), "O1".into()])
                .expect("after in"),
            before_in
        );
        // Declined pair must NOT create a negative label or change `give`/`cup`
        assert_eq!(
            s.identify_token("A1").expect("id"),
            RobustOutcome::Confident {
                value: "give".into(),
                compatible_hypotheses: 1,
            }
        );

        let next_prop = s
            .propose_next_question(|_, _| true)
            .expect("next")
            .expect("next proposal");
        assert_ne!(
            (next_prop.action, next_prop.object),
            (prop.action, prop.object),
            "declined pair must never be reproposed"
        );
    }

    #[test]
    fn synonyms_decodes_novel_cross_pairs_and_abstains_on_order_ambiguity_or_3_to_1() {
        let mut s = RobustSession::new(
            test_ontology(),
            RobustConfig::for_regime(StressRegime::Synonyms),
        )
        .expect("session");

        // Disambiguate AO order and teach 2:1 synonyms for give={kalo,melo}, cup={tani,piko}
        s.record_demonstration("give", "cup", ["kalo".into(), "tani".into()])
            .expect("1");
        s.record_demonstration("give", "cube", ["melo".into(), "zuma".into()])
            .expect("2");
        s.record_demonstration("take", "cup", ["saro".into(), "piko".into()])
            .expect("3");
        s.record_demonstration("take", "cube", ["saro".into(), "zuma".into()])
            .expect("4");

        // Novel unseen combination [melo, piko] -> give:cup cleanly!
        assert_eq!(
            s.interpret_inbound(&["melo".into(), "piko".into()])
                .expect("novel syn"),
            RobustOutcome::Confident {
                value: ("give".into(), "cup".into()),
                compatible_hypotheses: 1,
            }
        );
        assert!(matches!(
            s.compose_outbound("give", "cup").expect("compose"),
            RobustOutcome::Confident { .. }
        ));

        // Negative control: 3rd synonym for `give` violates 2:1 bound -> abstains cleanly!
        let mut s_three = s.clone();
        s_three
            .record_demonstration("give", "cup", ["extra3".into(), "tani".into()])
            .expect("3rd syn");
        assert!(matches!(
            s_three
                .interpret_inbound(&["extra3".into(), "tani".into()])
                .expect("abstain 3:1"),
            RobustOutcome::Abstain {
                reason: RobustAbstainReason::EmptyHypothesisSpace,
                ..
            }
        ));

        // Negative control: order unresolved across two synonym forms -> must abstain!
        let mut s_ambig = RobustSession::new(
            test_ontology(),
            RobustConfig::for_regime(StressRegime::Synonyms),
        )
        .expect("ambig");
        s_ambig
            .record_demonstration("give", "cup", ["kalo".into(), "tani".into()])
            .expect("a1");
        s_ambig
            .record_demonstration("give", "cup", ["melo".into(), "piko".into()])
            .expect("a2");
        assert!(matches!(
            s_ambig.identify_token("kalo").expect("tok"),
            RobustOutcome::Abstain {
                reason: RobustAbstainReason::AmbiguousHypotheses,
                ..
            }
        ));
    }

    #[test]
    fn free_word_order_resolves_disambiguated_pairs_and_abstains_on_token_swap_ambiguity() {
        let mut s = RobustSession::new(
            test_ontology(),
            RobustConfig::for_regime(StressRegime::FreeWordOrder),
        )
        .expect("session");

        // Isolated swapped pair -> genuinely ambiguous!
        s.record_demonstration("give", "cup", ["K1".into(), "K2".into()])
            .expect("1");
        s.record_demonstration("give", "cup", ["K2".into(), "K1".into()])
            .expect("2");
        s.record_demonstration("take", "key", ["K3".into(), "K4".into()])
            .expect("3");

        assert!(matches!(
            s.identify_token("K1").expect("k1"),
            RobustOutcome::Abstain {
                reason: RobustAbstainReason::AmbiguousHypotheses,
                ..
            }
        ));
        assert!(matches!(
            s.interpret_inbound(&["K1".into(), "K3".into()])
                .expect("ambig cross"),
            RobustOutcome::Abstain {
                reason: RobustAbstainReason::AmbiguousHypotheses,
                ..
            }
        ));
        assert!(matches!(
            s.compose_outbound("give", "key").expect("ambig out"),
            RobustOutcome::Abstain {
                reason: RobustAbstainReason::AmbiguousHypotheses,
                ..
            }
        ));

        // Now add permuted connecting observations that pin K1=give, K2=cup, K3=take, K4=key!
        s.record_demonstration("give", "key", ["K4".into(), "K1".into()])
            .expect("4");
        s.record_demonstration("take", "cup", ["K2".into(), "K3".into()])
            .expect("5");

        // Both AO and OA orders of (give, cup) and (take, cup) resolve cleanly!
        assert_eq!(
            s.interpret_inbound(&["K3".into(), "K2".into()])
                .expect("ao"),
            RobustOutcome::Confident {
                value: ("take".into(), "cup".into()),
                compatible_hypotheses: 1,
            }
        );
        assert_eq!(
            s.interpret_inbound(&["K2".into(), "K3".into()])
                .expect("oa"),
            RobustOutcome::Confident {
                value: ("take".into(), "cup".into()),
                compatible_hypotheses: 1,
            }
        );
        assert!(matches!(
            s.compose_outbound("give", "key").expect("out"),
            RobustOutcome::Confident { .. }
        ));
    }

    #[test]
    fn robust_benchmark_passes_all_regimes_with_zero_wrong_confident_actions_and_determinism() {
        let r1 = run_robust_benchmark(8).expect("bench 8 a");
        let r2 = run_robust_benchmark(8).expect("bench 8 b");
        assert_eq!(
            serde_json::to_string(&r1).expect("json1"),
            serde_json::to_string(&r2).expect("json2"),
            "benchmark must be 100% deterministic across runs"
        );

        for report in [
            r1,
            run_robust_benchmark(DEFAULT_ROBUST_SEEDS).expect("bench 16"),
            run_robust_benchmark(MAX_ROBUST_SEEDS).expect("bench 64"),
        ] {
            if report.seeds == DEFAULT_ROBUST_SEEDS {
                eprintln!("{}", report.summary());
            }
            assert_eq!(report.schema_version, ROBUST_SCHEMA_VERSION);
            assert_eq!(report.wrong_confident_actions, 0);
            assert!(report.negative_controls_passed);
            assert!(report.all_passed, "summary:\n{}", report.summary());
            assert!(report.active_advantage > 0);
            assert_eq!(report.regimes.len(), 4);
            for reg in &report.regimes {
                assert_eq!(reg.wrong_confident_actions, 0, "{:?}", reg.regime);
                assert!(reg.invariant_checks_ok, "{:?}", reg.regime);
                assert!(
                    reg.active_advantage > 0,
                    "expected active_advantage > 0 for {:?} (seeds={}), got {} (active={}, fixed={})\n{}",
                    reg.regime,
                    report.seeds,
                    reg.active_advantage,
                    reg.active_resolved_correct,
                    reg.fixed_resolved_correct,
                    report.summary()
                );
            }
        }

        assert!(run_robust_benchmark(0).is_err());
        assert!(run_robust_benchmark(MAX_ROBUST_SEEDS + 1).is_err());
    }
}
