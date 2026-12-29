//! First Contact Issue #3: Held-out pair rotation, complete K-fold cross-validation,
//! variable-inventory generalization, grounded correction isolation, and planted negative controls.
//!
//! Pure-Rust, 100% offline and deterministic. Directly addresses the fixed-split caveat
//! documented in `docs/question-selection.md` and `ROADMAP.md` without modifying the
//! backward-compatible `run_synthetic_benchmark` scorecard schema.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use ut_core::{SCHEMA_VERSION, UtError, UtResult};

use crate::benchmark::PolicyKind;
use crate::boed::{
    ExactBoedAdapter, InferenceAdapter, LookupAdapter, PredictionOutcome, WordOrder, WorldOntology,
};
use crate::robust::{RobustConfig, RobustOutcome, RobustSession};
use crate::schema::{
    ConsentManifest, Direction, ExchangeEvent, GroundedContext, PartnerCommitment, PartnerFeedback,
    Provenance, SessionBundle, SignalAnchor,
};

/// Schema version for `first-contact heldout-bench` JSON reports.
pub const HELDOUT_SCHEMA_VERSION: u32 = SCHEMA_VERSION;
/// Default number of rotated-split seeds in `heldout-bench`.
pub const DEFAULT_HELDOUT_SEEDS: usize = 64;
/// Maximum allowed `--seeds` value for `heldout-bench`.
pub const MAX_HELDOUT_SEEDS: usize = 512;
/// Default teaching interaction budget for `heldout-bench`.
pub const DEFAULT_HELDOUT_BUDGET: usize = 6;
/// Maximum allowed `--budget` value for `heldout-bench`.
pub const MAX_HELDOUT_BUDGET: usize = 18;
/// Default number of disjoint cross-validation folds partitioning all 24 pairs.
pub const DEFAULT_HELDOUT_FOLDS: usize = 4;
/// Maximum allowed `--folds` value for `heldout-bench`.
pub const MAX_HELDOUT_FOLDS: usize = 6;

const STANDARD_HELDOUT_COUNT: usize = 6;

/// Configuration for `run_heldout_benchmark`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldoutBenchConfig {
    pub seeds: usize,
    pub interaction_budget: usize,
    pub folds: usize,
}

impl Default for HeldoutBenchConfig {
    fn default() -> Self {
        Self {
            seeds: DEFAULT_HELDOUT_SEEDS,
            interaction_budget: DEFAULT_HELDOUT_BUDGET,
            folds: DEFAULT_HELDOUT_FOLDS,
        }
    }
}

impl HeldoutBenchConfig {
    /// Validate bounds for CLI and API callers.
    pub fn validate(self) -> UtResult<()> {
        if self.seeds == 0 || self.seeds > MAX_HELDOUT_SEEDS {
            return Err(UtError::Usage(format!(
                "Use --seeds between 1 and {MAX_HELDOUT_SEEDS} (got {}).",
                self.seeds
            )));
        }
        if self.interaction_budget == 0 || self.interaction_budget > MAX_HELDOUT_BUDGET {
            return Err(UtError::Usage(format!(
                "Use --budget between 1 and {MAX_HELDOUT_BUDGET} (got {}).",
                self.interaction_budget
            )));
        }
        if !(2..=MAX_HELDOUT_FOLDS).contains(&self.folds) {
            return Err(UtError::Usage(format!(
                "Use --folds between 2 and {MAX_HELDOUT_FOLDS} (got {}).",
                self.folds
            )));
        }
        Ok(())
    }
}

/// Validated train/held-out split of an ontology's `(action, object)` Cartesian product.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldoutSplit {
    pub training_pairs: Vec<(String, String)>,
    pub heldout_pairs: Vec<(String, String)>,
}

/// Validate that a train/held-out split has zero overlap, valid ontology members,
/// no duplicates, and (when `require_teachable` is true) covers every action and object in training.
pub fn validate_split(
    ontology: &WorldOntology,
    training_pairs: &[(String, String)],
    heldout_pairs: &[(String, String)],
    require_teachable: bool,
) -> UtResult<HeldoutSplit> {
    if ontology.actions.is_empty() || ontology.objects.is_empty() {
        return Err(UtError::Usage(
            "Ontology must contain at least one action and one object.".into(),
        ));
    }
    let action_set: BTreeSet<&str> = ontology.actions.iter().map(String::as_str).collect();
    let object_set: BTreeSet<&str> = ontology.objects.iter().map(String::as_str).collect();
    if action_set.len() != ontology.actions.len() || object_set.len() != ontology.objects.len() {
        return Err(UtError::Usage(
            "Ontology actions and objects must be unique.".into(),
        ));
    }

    let mut train_set: BTreeSet<(&str, &str)> = BTreeSet::new();
    for (a, o) in training_pairs {
        if !action_set.contains(a.as_str()) || !object_set.contains(o.as_str()) {
            return Err(UtError::Usage(format!(
                "Training pair ({a}, {o}) is outside the ontology."
            )));
        }
        if !train_set.insert((a.as_str(), o.as_str())) {
            return Err(UtError::Usage(format!(
                "Duplicate training pair ({a}, {o})."
            )));
        }
    }

    let mut held_set: BTreeSet<(&str, &str)> = BTreeSet::new();
    for (a, o) in heldout_pairs {
        if !action_set.contains(a.as_str()) || !object_set.contains(o.as_str()) {
            return Err(UtError::Usage(format!(
                "Held-out pair ({a}, {o}) is outside the ontology."
            )));
        }
        if !held_set.insert((a.as_str(), o.as_str())) {
            return Err(UtError::Usage(format!(
                "Duplicate held-out pair ({a}, {o})."
            )));
        }
        if train_set.contains(&(a.as_str(), o.as_str())) {
            return Err(UtError::Usage(format!(
                "Train/test leakage detected for pair ({a}, {o})."
            )));
        }
    }

    if held_set.is_empty() {
        return Err(UtError::Usage(
            "Held-out split must contain at least one pair.".into(),
        ));
    }

    if require_teachable {
        let covered_actions: BTreeSet<&str> = train_set.iter().map(|(a, _)| *a).collect();
        let covered_objects: BTreeSet<&str> = train_set.iter().map(|(_, o)| *o).collect();
        if covered_actions.len() != action_set.len() {
            return Err(UtError::Usage(
                "Training split leaves at least one action unteachable.".into(),
            ));
        }
        if covered_objects.len() != object_set.len() {
            return Err(UtError::Usage(
                "Training split leaves at least one object unteachable.".into(),
            ));
        }
    }

    Ok(HeldoutSplit {
        training_pairs: training_pairs.to_vec(),
        heldout_pairs: heldout_pairs.to_vec(),
    })
}

/// Per-policy metrics aggregated over rotated held-out splits with permuted ontologies.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RotatedPolicyMetrics {
    pub policy: PolicyKind,
    pub inbound_correct: usize,
    pub outbound_correct: usize,
    pub total_pairs_per_direction: usize,
    pub inbound_accuracy: f64,
    pub outbound_accuracy: f64,
    pub withheld_inbound: usize,
    pub withheld_outbound: usize,
    pub wrong_confident_count: usize,
    pub wrong_confident_rate: f64,
    pub sessions_all_directions_solved: usize,
}

/// Summary of rotated held-out pair splits across seeds with permuted vocabulary ordering.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RotatedSplitSummary {
    pub seeds: usize,
    pub interaction_budget: usize,
    pub heldout_pairs_per_seed: usize,
    pub distinct_splits: usize,
    pub distinct_ontology_orders: usize,
    pub policies: Vec<RotatedPolicyMetrics>,
    pub active_vs_shuffled_inbound_delta: isize,
    pub active_vs_shuffled_outbound_delta: isize,
}

/// Per-fold results within complete disjoint K-fold cross-validation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FoldMetrics {
    pub fold_index: usize,
    pub heldout_pairs_per_language: usize,
    pub active_inbound_correct: usize,
    pub active_outbound_correct: usize,
    pub shuffled_inbound_correct: usize,
    pub shuffled_outbound_correct: usize,
    pub total_pairs_per_direction: usize,
    pub wrong_confident_count: usize,
}

/// Aggregate K-fold cross-validation summary partitioning every `(action, object)` pair exactly once.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CrossFoldSummary {
    pub folds: usize,
    pub languages_evaluated: usize,
    pub interaction_budget: usize,
    pub total_unique_pairs_covered: usize,
    pub fold_partition_disjoint_and_complete: bool,
    pub active_inbound_accuracy: f64,
    pub active_outbound_accuracy: f64,
    pub shuffled_inbound_accuracy: f64,
    pub shuffled_outbound_accuracy: f64,
    pub wrong_confident_count: usize,
    pub active_vs_shuffled_total_delta: isize,
    pub fold_results: Vec<FoldMetrics>,
}

/// Variable-inventory generalization row for an opaque `(actions x objects)` ontology shape.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InventoryGeneralizationRow {
    pub label: String,
    pub action_count: usize,
    pub object_count: usize,
    pub heldout_pairs_per_seed: usize,
    pub interaction_budget: usize,
    pub seeds: usize,
    pub active_inbound_accuracy: f64,
    pub active_outbound_accuracy: f64,
    pub shuffled_inbound_accuracy: f64,
    pub shuffled_outbound_accuracy: f64,
    pub wrong_confident_count: usize,
}

/// Grounded exchange correction isolation and unrelated-prediction preservation metrics.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CorrectionIsolationReport {
    pub seeds_evaluated: usize,
    pub pre_correction_wrong_answers: usize,
    pub affected_predictions_total: usize,
    pub affected_predictions_restored: usize,
    pub unrelated_predictions_total: usize,
    pub unrelated_predictions_preserved: usize,
    pub post_correction_wrong_confident: usize,
    pub superseded_links_intact: bool,
    pub selective_commitment_retirement_ok: bool,
    pub save_reopen_identical: bool,
}

/// Planted negative controls proving fail-closed abstention and split integrity.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeldoutNegativeControls {
    pub hidden_object_queries: usize,
    pub hidden_object_confident_guesses: usize,
    pub hidden_object_zero_guesses: bool,
    pub hidden_action_queries: usize,
    pub hidden_action_confident_guesses: usize,
    pub hidden_action_zero_guesses: bool,
    pub planted_corruption_errors_before_fix: usize,
    pub robust_consensus_wrong_confident_under_corruption: usize,
    pub planted_corruption_detected: bool,
    pub shuffled_signal_queries: usize,
    pub shuffled_signal_wrong_confident: usize,
    pub shuffled_signal_control_safe: bool,
    pub leakage_and_unteachable_splits_rejected: bool,
    pub cross_partner_isolation_ok: bool,
    pub all_passed: bool,
}

/// Complete deterministic report emitted by `translator first-contact heldout-bench`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeldoutBenchReport {
    pub schema_version: u32,
    pub config: HeldoutBenchConfig,
    pub rotated_splits: RotatedSplitSummary,
    pub cross_fold: CrossFoldSummary,
    pub variable_inventories: Vec<InventoryGeneralizationRow>,
    pub correction_isolation: CorrectionIsolationReport,
    pub negative_controls: HeldoutNegativeControls,
    pub all_passed: bool,
}

impl HeldoutBenchReport {
    /// Human-readable summary for CLI output.
    pub fn summary(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "First Contact Held-Out Rotation & Verification (schema v{}, seeds={}, budget={}, folds={})",
            self.schema_version,
            self.config.seeds,
            self.config.interaction_budget,
            self.config.folds,
        );
        let _ = writeln!(
            out,
            "Rotated splits: {} distinct splits, {} distinct ontology orders",
            self.rotated_splits.distinct_splits, self.rotated_splits.distinct_ontology_orders,
        );
        for p in &self.rotated_splits.policies {
            let _ = writeln!(
                out,
                "  {:?}: in={}/{} ({:.1}%), out={}/{} ({:.1}%), all_12={}/{}, wrong_conf={}",
                p.policy,
                p.inbound_correct,
                p.total_pairs_per_direction,
                100.0 * p.inbound_accuracy,
                p.outbound_correct,
                p.total_pairs_per_direction,
                100.0 * p.outbound_accuracy,
                p.sessions_all_directions_solved,
                self.rotated_splits.seeds,
                p.wrong_confident_count,
            );
        }
        let _ = writeln!(
            out,
            "Cross-fold ({}-fold, {} languages, {} unique pairs, disjoint_complete={}): active in={:.1}% out={:.1}% vs shuffled in={:.1}% out={:.1}%, wrong_conf={}",
            self.cross_fold.folds,
            self.cross_fold.languages_evaluated,
            self.cross_fold.total_unique_pairs_covered,
            self.cross_fold.fold_partition_disjoint_and_complete,
            100.0 * self.cross_fold.active_inbound_accuracy,
            100.0 * self.cross_fold.active_outbound_accuracy,
            100.0 * self.cross_fold.shuffled_inbound_accuracy,
            100.0 * self.cross_fold.shuffled_outbound_accuracy,
            self.cross_fold.wrong_confident_count,
        );
        for inv in &self.variable_inventories {
            let _ = writeln!(
                out,
                "Inventory {} ({}x{}, budget={}): active in={:.1}% out={:.1}% vs shuffled in={:.1}% out={:.1}%, wrong_conf={}",
                inv.label,
                inv.action_count,
                inv.object_count,
                inv.interaction_budget,
                100.0 * inv.active_inbound_accuracy,
                100.0 * inv.active_outbound_accuracy,
                100.0 * inv.shuffled_inbound_accuracy,
                100.0 * inv.shuffled_outbound_accuracy,
                inv.wrong_confident_count,
            );
        }
        let ci = &self.correction_isolation;
        let _ = writeln!(
            out,
            "Correction isolation ({} seeds): pre_fix_errors={}, affected_restored={}/{}, unrelated_preserved={}/{}, post_fix_wrong={}, links={}, commitments={}, reopen={}",
            ci.seeds_evaluated,
            ci.pre_correction_wrong_answers,
            ci.affected_predictions_restored,
            ci.affected_predictions_total,
            ci.unrelated_predictions_preserved,
            ci.unrelated_predictions_total,
            ci.post_correction_wrong_confident,
            ci.superseded_links_intact,
            ci.selective_commitment_retirement_ok,
            ci.save_reopen_identical,
        );
        let nc = &self.negative_controls;
        let _ = writeln!(
            out,
            "Negative controls: hidden_obj={} ({}/{}), hidden_act={} ({}/{}), corruption_detected={} (pre={}, robust_wrong={}), shuffled_safe={} ({}/{}), split_guard={}, partner_iso={}, all_passed={}",
            nc.hidden_object_zero_guesses,
            nc.hidden_object_confident_guesses,
            nc.hidden_object_queries,
            nc.hidden_action_zero_guesses,
            nc.hidden_action_confident_guesses,
            nc.hidden_action_queries,
            nc.planted_corruption_detected,
            nc.planted_corruption_errors_before_fix,
            nc.robust_consensus_wrong_confident_under_corruption,
            nc.shuffled_signal_control_safe,
            nc.shuffled_signal_wrong_confident,
            nc.shuffled_signal_queries,
            nc.leakage_and_unteachable_splits_rejected,
            nc.cross_partner_isolation_ok,
            self.all_passed,
        );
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

fn shuffle_slice<T>(slice: &mut [T], rng: &mut u64) {
    for i in (1..slice.len()).rev() {
        let j = (splitmix64(rng) as usize) % (i + 1);
        slice.swap(i, j);
    }
}

fn standard_ontology_permuted(seed: u64) -> WorldOntology {
    let mut actions = vec![
        "give".to_string(),
        "take".to_string(),
        "point".to_string(),
        "drop".to_string(),
    ];
    let mut objects = vec![
        "cup".to_string(),
        "cube".to_string(),
        "key".to_string(),
        "stone".to_string(),
        "lamp".to_string(),
        "ring".to_string(),
    ];
    let mut rng = seed.wrapping_mul(0xD1B5_4A32_D192_ED03) ^ 0xA5A5_5A5A_1234_5678;
    shuffle_slice(&mut actions, &mut rng);
    shuffle_slice(&mut objects, &mut rng);
    WorldOntology { actions, objects }
}

fn opaque_ontology_permuted(n_act: usize, n_obj: usize, seed: u64) -> WorldOntology {
    let mut actions: Vec<String> = (0..n_act).map(|i| format!("act_{i:02}")).collect();
    let mut objects: Vec<String> = (0..n_obj).map(|i| format!("obj_{i:02}")).collect();
    let mut rng =
        seed.wrapping_mul(0x94D0_49BB_1331_11EB) ^ ((n_act as u64) << 16) ^ (n_obj as u64);
    shuffle_slice(&mut actions, &mut rng);
    shuffle_slice(&mut objects, &mut rng);
    WorldOntology { actions, objects }
}

struct ScriptedLang {
    order: WordOrder,
    action_lex: BTreeMap<String, String>,
    object_lex: BTreeMap<String, String>,
}

impl ScriptedLang {
    fn from_seed(seed: u64, ontology: &WorldOntology) -> Self {
        let order = if seed.is_multiple_of(2) {
            WordOrder::ActionObject
        } else {
            WordOrder::ObjectAction
        };
        let total_needed = ontology.actions.len() + ontology.objects.len();
        let pool_len = total_needed.max(32);
        let mut pool: Vec<String> = (1..=pool_len).map(|i| format!("G{i:02}")).collect();
        let mut rng = seed.wrapping_mul(0x6C62_272E_07BB_0142) ^ 0x517C_C1B7_2722_0A95;
        shuffle_slice(&mut pool, &mut rng);
        let mut iter = pool.into_iter();

        // Sort keys before assigning so lexical identity depends on seed, not ontology list order.
        let mut sorted_actions = ontology.actions.clone();
        sorted_actions.sort();
        let mut sorted_objects = ontology.objects.clone();
        sorted_objects.sort();

        let mut action_lex = BTreeMap::new();
        for a in sorted_actions {
            let tok = iter.next().unwrap_or_else(|| format!("GA_{a}"));
            action_lex.insert(a, tok);
        }
        let mut object_lex = BTreeMap::new();
        for o in sorted_objects {
            let tok = iter.next().unwrap_or_else(|| format!("GO_{o}"));
            object_lex.insert(o, tok);
        }
        Self {
            order,
            action_lex,
            object_lex,
        }
    }

    fn render(&self, action: &str, object: &str) -> Vec<String> {
        let ta = self
            .action_lex
            .get(action)
            .cloned()
            .unwrap_or_else(|| format!("MISS_A_{action}"));
        let to = self
            .object_lex
            .get(object)
            .cloned()
            .unwrap_or_else(|| format!("MISS_O_{object}"));
        match self.order {
            WordOrder::ActionObject => vec![ta, to],
            WordOrder::ObjectAction => vec![to, ta],
        }
    }
}

/// Deterministically sample a teachable held-out split of size `heldout_count` from `ontology`.
pub fn sample_teachable_split(
    ontology: &WorldOntology,
    heldout_count: usize,
    seed: u64,
) -> UtResult<HeldoutSplit> {
    let mut all_pairs: Vec<(String, String)> = Vec::new();
    for a in &ontology.actions {
        for o in &ontology.objects {
            all_pairs.push((a.clone(), o.clone()));
        }
    }
    if heldout_count == 0 || heldout_count >= all_pairs.len() {
        return Err(UtError::Usage(format!(
            "heldout_count ({heldout_count}) must be in 1..{}",
            all_pairs.len()
        )));
    }
    let mut rng = seed.wrapping_mul(0xBF58_476D_1CE4_E5B9) ^ 0x3C6E_F372_FE94_F82B;
    for _attempt in 0..512 {
        let mut cand = all_pairs.clone();
        shuffle_slice(&mut cand, &mut rng);
        let held = &cand[..heldout_count];
        let train = &cand[heldout_count..];
        if let Ok(split) = validate_split(ontology, train, held, true) {
            return Ok(split);
        }
    }
    Err(UtError::Usage(
        "Unable to construct a teachable held-out split for the requested ontology and size."
            .into(),
    ))
}

/// Build a complete, disjoint K-fold partition of all `(action, object)` pairs where every fold
/// leaves all actions and all objects teachable in the remaining training pairs.
pub fn build_disjoint_teachable_folds(
    ontology: &WorldOntology,
    folds: usize,
    seed: u64,
) -> UtResult<Vec<HeldoutSplit>> {
    let n_act = ontology.actions.len();
    let n_obj = ontology.objects.len();
    if folds < 2 || n_act < 2 || n_obj < 2 {
        return Err(UtError::Usage(
            "Cross-fold partition requires at least 2 folds, 2 actions, and 2 objects.".into(),
        ));
    }
    // Use a seeded modular diagonal assignment so every action and every object is spread evenly
    // across folds, guaranteeing each fold leaves all actions and all objects in training.
    let mut act_order: Vec<usize> = (0..n_act).collect();
    let mut obj_order: Vec<usize> = (0..n_obj).collect();
    let mut rng = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x243F_6A88_85A3_08D3;
    shuffle_slice(&mut act_order, &mut rng);
    shuffle_slice(&mut obj_order, &mut rng);

    let mut fold_buckets: Vec<Vec<(String, String)>> = vec![Vec::new(); folds];
    for (ai, &a_idx) in act_order.iter().enumerate() {
        for (oi, &o_idx) in obj_order.iter().enumerate() {
            let f = (ai + oi) % folds;
            fold_buckets[f].push((
                ontology.actions[a_idx].clone(),
                ontology.objects[o_idx].clone(),
            ));
        }
    }

    let mut result = Vec::with_capacity(folds);
    for f in 0..folds {
        let held = &fold_buckets[f];
        let mut train = Vec::new();
        for (other_f, bucket) in fold_buckets.iter().enumerate() {
            if other_f != f {
                train.extend(bucket.iter().cloned());
            }
        }
        let split = validate_split(ontology, &train, held, true)?;
        result.push(split);
    }
    Ok(result)
}

fn push_clean_demo(
    session: &mut SessionBundle,
    action: &str,
    object: &str,
    tokens: Vec<String>,
) -> u64 {
    session.push_event(ExchangeEvent {
        event_id: 0,
        direction: Direction::Inbound,
        signal: SignalAnchor::Glyphs { tokens },
        segmentation_source: Provenance::HumanManual,
        world_context: GroundedContext {
            candidate_actions: vec![action.to_string()],
            candidate_objects: vec![object.to_string()],
            demonstrated_pair: Some((action.to_string(), object.to_string())),
            task_succeeded: Some(true),
        },
        partner_feedback: Some(PartnerFeedback::Accepted),
        superseded_by: None,
    })
}

struct EvalCounts {
    in_correct: usize,
    out_correct: usize,
    in_withheld: usize,
    out_withheld: usize,
    wrong_conf: usize,
    total_conf: usize,
    all_solved: bool,
}

fn run_single_policy_trial(
    policy: PolicyKind,
    ontology: &WorldOntology,
    lang: &ScriptedLang,
    split: &HeldoutSplit,
    budget: usize,
    seed: u64,
) -> EvalCounts {
    let mut session = SessionBundle::new(format!("heldout-{seed}"), ConsentManifest::default());
    let boed = ExactBoedAdapter::default();
    let lookup = LookupAdapter;
    let held_set: BTreeSet<(&str, &str)> = split
        .heldout_pairs
        .iter()
        .map(|(a, o)| (a.as_str(), o.as_str()))
        .collect();

    let mut rng = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
    let mut pool: Vec<(String, String)> = Vec::new();

    for turn in 0..budget {
        let (act, obj) = match policy {
            PolicyKind::ActiveBoedEig => boed
                .propose_allowed(&session, ontology, |a, o| !held_set.contains(&(a, o)))
                .map(|p| (p.action, p.object))
                .unwrap_or_else(|| split.training_pairs[turn % split.training_pairs.len()].clone()),
            PolicyKind::ShuffledBayesian => {
                if pool.is_empty() {
                    pool.clone_from(&split.training_pairs);
                }
                let idx = (splitmix64(&mut rng) as usize) % pool.len();
                pool.swap_remove(idx)
            }
            PolicyKind::Lookup | PolicyKind::PassiveBayesian => {
                let idx = (splitmix64(&mut rng) as usize) % split.training_pairs.len();
                split.training_pairs[idx].clone()
            }
        };

        debug_assert!(!held_set.contains(&(act.as_str(), obj.as_str())));
        let toks = lang.render(&act, &obj);
        push_clean_demo(&mut session, &act, &obj, toks);
    }

    let adapter: &dyn InferenceAdapter = match policy {
        PolicyKind::Lookup => &lookup,
        PolicyKind::PassiveBayesian | PolicyKind::ActiveBoedEig | PolicyKind::ShuffledBayesian => {
            &boed
        }
    };

    evaluate_heldout_pairs(adapter, &session, ontology, lang, &split.heldout_pairs)
}

fn evaluate_heldout_pairs(
    adapter: &dyn InferenceAdapter,
    session: &SessionBundle,
    ontology: &WorldOntology,
    lang: &ScriptedLang,
    heldout_pairs: &[(String, String)],
) -> EvalCounts {
    let mut in_correct = 0usize;
    let mut out_correct = 0usize;
    let mut in_withheld = 0usize;
    let mut out_withheld = 0usize;
    let mut wrong_conf = 0usize;
    let mut total_conf = 0usize;

    for (a, o) in heldout_pairs {
        let expected_in = format!("{a}:{o}");
        let signal = lang.render(a, o);
        match adapter.interpret_inbound(session, ontology, &signal) {
            PredictionOutcome::Confident { prediction, .. } => {
                total_conf += 1;
                if prediction == expected_in {
                    in_correct += 1;
                } else {
                    wrong_conf += 1;
                }
            }
            PredictionOutcome::Abstain { .. } => {
                in_withheld += 1;
            }
        }

        let expected_out = signal.join(" ");
        match adapter.compose_outbound(session, ontology, a, o) {
            PredictionOutcome::Confident { prediction, .. } => {
                total_conf += 1;
                if prediction == expected_out {
                    out_correct += 1;
                } else {
                    wrong_conf += 1;
                }
            }
            PredictionOutcome::Abstain { .. } => {
                out_withheld += 1;
            }
        }
    }

    let n = heldout_pairs.len();
    EvalCounts {
        in_correct,
        out_correct,
        in_withheld,
        out_withheld,
        wrong_conf,
        total_conf,
        all_solved: in_correct == n && out_correct == n && wrong_conf == 0,
    }
}

fn run_rotated_splits(seeds: usize, budget: usize) -> UtResult<RotatedSplitSummary> {
    let mut ontologies = Vec::with_capacity(seeds);
    let mut langs = Vec::with_capacity(seeds);
    let mut splits = Vec::with_capacity(seeds);
    let mut distinct_splits: BTreeSet<Vec<(String, String)>> = BTreeSet::new();
    let mut distinct_orders: BTreeSet<(Vec<String>, Vec<String>)> = BTreeSet::new();

    for seed in 0..seeds as u64 {
        let ontology = standard_ontology_permuted(seed + 1_001);
        let lang = ScriptedLang::from_seed(seed + 2_001, &ontology);
        let split = sample_teachable_split(&ontology, STANDARD_HELDOUT_COUNT, seed + 3_001)?;
        let mut canon_held = split.heldout_pairs.clone();
        canon_held.sort();
        distinct_splits.insert(canon_held);
        distinct_orders.insert((ontology.actions.clone(), ontology.objects.clone()));
        ontologies.push(ontology);
        langs.push(lang);
        splits.push(split);
    }

    let mut policies = Vec::with_capacity(4);
    for policy in [
        PolicyKind::Lookup,
        PolicyKind::PassiveBayesian,
        PolicyKind::ShuffledBayesian,
        PolicyKind::ActiveBoedEig,
    ] {
        let mut inbound_correct = 0usize;
        let mut outbound_correct = 0usize;
        let mut withheld_inbound = 0usize;
        let mut withheld_outbound = 0usize;
        let mut wrong_confident_count = 0usize;
        let mut total_conf = 0usize;
        let mut sessions_all_directions_solved = 0usize;
        let mut total_pairs_per_direction = 0usize;

        for seed in 0..seeds {
            let counts = run_single_policy_trial(
                policy,
                &ontologies[seed],
                &langs[seed],
                &splits[seed],
                budget,
                seed as u64 + 4_001,
            );
            inbound_correct += counts.in_correct;
            outbound_correct += counts.out_correct;
            withheld_inbound += counts.in_withheld;
            withheld_outbound += counts.out_withheld;
            wrong_confident_count += counts.wrong_conf;
            total_conf += counts.total_conf;
            total_pairs_per_direction += splits[seed].heldout_pairs.len();
            if counts.all_solved {
                sessions_all_directions_solved += 1;
            }
        }

        let denom = total_pairs_per_direction.max(1) as f64;
        policies.push(RotatedPolicyMetrics {
            policy,
            inbound_correct,
            outbound_correct,
            total_pairs_per_direction,
            inbound_accuracy: inbound_correct as f64 / denom,
            outbound_accuracy: outbound_correct as f64 / denom,
            withheld_inbound,
            withheld_outbound,
            wrong_confident_count,
            wrong_confident_rate: if total_conf == 0 {
                0.0
            } else {
                wrong_confident_count as f64 / total_conf as f64
            },
            sessions_all_directions_solved,
        });
    }

    let active = policies
        .iter()
        .find(|p| p.policy == PolicyKind::ActiveBoedEig);
    let shuffled = policies
        .iter()
        .find(|p| p.policy == PolicyKind::ShuffledBayesian);
    let (delta_in, delta_out) = match (active, shuffled) {
        (Some(a), Some(s)) => (
            a.inbound_correct as isize - s.inbound_correct as isize,
            a.outbound_correct as isize - s.outbound_correct as isize,
        ),
        _ => (0, 0),
    };

    Ok(RotatedSplitSummary {
        seeds,
        interaction_budget: budget,
        heldout_pairs_per_seed: STANDARD_HELDOUT_COUNT,
        distinct_splits: distinct_splits.len(),
        distinct_ontology_orders: distinct_orders.len(),
        policies,
        active_vs_shuffled_inbound_delta: delta_in,
        active_vs_shuffled_outbound_delta: delta_out,
    })
}

fn run_cross_fold(seeds: usize, budget: usize, folds: usize) -> UtResult<CrossFoldSummary> {
    let languages_evaluated = seeds.min(32);
    let mut fold_results: Vec<FoldMetrics> = (0..folds)
        .map(|f| FoldMetrics {
            fold_index: f,
            heldout_pairs_per_language: 0,
            active_inbound_correct: 0,
            active_outbound_correct: 0,
            shuffled_inbound_correct: 0,
            shuffled_outbound_correct: 0,
            total_pairs_per_direction: 0,
            wrong_confident_count: 0,
        })
        .collect();

    let mut partition_ok = true;
    let mut covered_pairs_count = 0usize;

    for lang_idx in 0..languages_evaluated as u64 {
        let ontology = standard_ontology_permuted(lang_idx + 10_001);
        let lang = ScriptedLang::from_seed(lang_idx + 20_001, &ontology);
        let fold_splits = build_disjoint_teachable_folds(&ontology, folds, lang_idx + 30_001)?;

        let mut union_held: BTreeSet<(String, String)> = BTreeSet::new();
        let mut sum_held_len = 0usize;
        for s in &fold_splits {
            sum_held_len += s.heldout_pairs.len();
            for p in &s.heldout_pairs {
                if !union_held.insert(p.clone()) {
                    partition_ok = false;
                }
            }
        }
        let expected_total = ontology.actions.len() * ontology.objects.len();
        if sum_held_len != expected_total || union_held.len() != expected_total {
            partition_ok = false;
        }
        covered_pairs_count = union_held.len();

        for (f, split) in fold_splits.iter().enumerate() {
            let trial_seed = lang_idx * 97 + f as u64 + 40_001;
            let active = run_single_policy_trial(
                PolicyKind::ActiveBoedEig,
                &ontology,
                &lang,
                split,
                budget,
                trial_seed,
            );
            let shuffled = run_single_policy_trial(
                PolicyKind::ShuffledBayesian,
                &ontology,
                &lang,
                split,
                budget,
                trial_seed,
            );

            let fm = &mut fold_results[f];
            fm.heldout_pairs_per_language = split.heldout_pairs.len();
            fm.active_inbound_correct += active.in_correct;
            fm.active_outbound_correct += active.out_correct;
            fm.shuffled_inbound_correct += shuffled.in_correct;
            fm.shuffled_outbound_correct += shuffled.out_correct;
            fm.total_pairs_per_direction += split.heldout_pairs.len();
            fm.wrong_confident_count += active.wrong_conf + shuffled.wrong_conf;
        }
    }

    let total_dir: usize = fold_results
        .iter()
        .map(|f| f.total_pairs_per_direction)
        .sum();
    let act_in: usize = fold_results.iter().map(|f| f.active_inbound_correct).sum();
    let act_out: usize = fold_results.iter().map(|f| f.active_outbound_correct).sum();
    let shuf_in: usize = fold_results
        .iter()
        .map(|f| f.shuffled_inbound_correct)
        .sum();
    let shuf_out: usize = fold_results
        .iter()
        .map(|f| f.shuffled_outbound_correct)
        .sum();
    let wrong_conf: usize = fold_results.iter().map(|f| f.wrong_confident_count).sum();
    let denom = total_dir.max(1) as f64;

    Ok(CrossFoldSummary {
        folds,
        languages_evaluated,
        interaction_budget: budget,
        total_unique_pairs_covered: covered_pairs_count,
        fold_partition_disjoint_and_complete: partition_ok,
        active_inbound_accuracy: act_in as f64 / denom,
        active_outbound_accuracy: act_out as f64 / denom,
        shuffled_inbound_accuracy: shuf_in as f64 / denom,
        shuffled_outbound_accuracy: shuf_out as f64 / denom,
        wrong_confident_count: wrong_conf,
        active_vs_shuffled_total_delta: (act_in + act_out) as isize - (shuf_in + shuf_out) as isize,
        fold_results,
    })
}

fn run_variable_inventories(seeds: usize) -> UtResult<Vec<InventoryGeneralizationRow>> {
    let inv_seeds = seeds.min(24);
    let specs: [(&str, usize, usize, usize, usize); 3] = [
        ("opaque_3x5", 3, 5, 4, 6),
        ("opaque_4x6", 4, 6, 6, 6),
        ("opaque_5x7", 5, 7, 8, 9),
    ];

    let mut rows = Vec::with_capacity(specs.len());
    for (shape_idx, &(label, n_act, n_obj, held_k, budget)) in specs.iter().enumerate() {
        let mut act_in = 0usize;
        let mut act_out = 0usize;
        let mut shuf_in = 0usize;
        let mut shuf_out = 0usize;
        let mut wrong_conf = 0usize;
        let mut total_dir = 0usize;

        for s in 0..inv_seeds as u64 {
            let base = (shape_idx as u64 + 1) * 100_000 + s;
            let ontology = opaque_ontology_permuted(n_act, n_obj, base + 1);
            let lang = ScriptedLang::from_seed(base + 2, &ontology);
            let split = sample_teachable_split(&ontology, held_k, base + 3)?;

            let active = run_single_policy_trial(
                PolicyKind::ActiveBoedEig,
                &ontology,
                &lang,
                &split,
                budget,
                base + 4,
            );
            let shuffled = run_single_policy_trial(
                PolicyKind::ShuffledBayesian,
                &ontology,
                &lang,
                &split,
                budget,
                base + 4,
            );
            act_in += active.in_correct;
            act_out += active.out_correct;
            shuf_in += shuffled.in_correct;
            shuf_out += shuffled.out_correct;
            wrong_conf += active.wrong_conf + shuffled.wrong_conf;
            total_dir += held_k;
        }

        let denom = total_dir.max(1) as f64;
        rows.push(InventoryGeneralizationRow {
            label: label.to_string(),
            action_count: n_act,
            object_count: n_obj,
            heldout_pairs_per_seed: held_k,
            interaction_budget: budget,
            seeds: inv_seeds,
            active_inbound_accuracy: act_in as f64 / denom,
            active_outbound_accuracy: act_out as f64 / denom,
            shuffled_inbound_accuracy: shuf_in as f64 / denom,
            shuffled_outbound_accuracy: shuf_out as f64 / denom,
            wrong_confident_count: wrong_conf,
        });
    }
    Ok(rows)
}

fn snapshot_predictions(
    adapter: &ExactBoedAdapter,
    session: &SessionBundle,
    ontology: &WorldOntology,
    lang: &ScriptedLang,
    pairs: &[(String, String)],
) -> Vec<(Option<String>, Option<String>)> {
    pairs
        .iter()
        .map(|(a, o)| {
            let sig = lang.render(a, o);
            let pred_in = match adapter.interpret_inbound(session, ontology, &sig) {
                PredictionOutcome::Confident { prediction, .. } => Some(prediction),
                PredictionOutcome::Abstain { .. } => None,
            };
            let pred_out = match adapter.compose_outbound(session, ontology, a, o) {
                PredictionOutcome::Confident { prediction, .. } => Some(prediction),
                PredictionOutcome::Abstain { .. } => None,
            };
            (pred_in, pred_out)
        })
        .collect()
}

fn run_correction_isolation(seeds: usize) -> UtResult<CorrectionIsolationReport> {
    let iso_seeds = seeds.min(32);
    let boed = ExactBoedAdapter::default();

    let mut pre_correction_wrong_answers = 0usize;
    let mut affected_predictions_total = 0usize;
    let mut affected_predictions_restored = 0usize;
    let mut unrelated_predictions_total = 0usize;
    let mut unrelated_predictions_preserved = 0usize;
    let mut post_correction_wrong_confident = 0usize;
    let mut superseded_links_intact = true;
    let mut selective_commitment_retirement_ok = true;
    let mut save_reopen_identical = true;

    for seed in 0..iso_seeds as u64 {
        let ontology = standard_ontology_permuted(seed + 50_001);
        let lang = ScriptedLang::from_seed(seed + 60_001, &ontology);
        let split = sample_teachable_split(&ontology, STANDARD_HELDOUT_COUNT, seed + 70_001)?;
        let held_set: BTreeSet<(&str, &str)> = split
            .heldout_pairs
            .iter()
            .map(|(a, o)| (a.as_str(), o.as_str()))
            .collect();

        // Build an 8-turn active trace covering all actions and objects cleanly.
        let mut clean_session =
            SessionBundle::new(format!("corr-clean-{seed}"), ConsentManifest::default());
        let mut trace_pairs: Vec<(String, String)> = Vec::with_capacity(8);
        for turn in 0..8 {
            let (act, obj) = boed
                .propose_allowed(&clean_session, &ontology, |a, o| {
                    !held_set.contains(&(a, o))
                })
                .map(|p| (p.action, p.object))
                .unwrap_or_else(|| split.training_pairs[turn % split.training_pairs.len()].clone());
            let toks = lang.render(&act, &obj);
            push_clean_demo(&mut clean_session, &act, &obj, toks);
            trace_pairs.push((act, obj));
        }

        let clean_snaps = snapshot_predictions(
            &boed,
            &clean_session,
            &ontology,
            &lang,
            &split.heldout_pairs,
        );

        // Pick a demonstration index (prefer index 2 as in #3) whose object has at least 1
        // unrelated held-out pair.
        let corrupt_idx = 2.min(trace_pairs.len().saturating_sub(1));
        let (bad_act, bad_obj) = &trace_pairs[corrupt_idx];
        let alt_obj = ontology
            .objects
            .iter()
            .find(|o| o.as_str() != bad_obj.as_str())
            .cloned()
            .unwrap_or_else(|| bad_obj.clone());

        // Replay the same trace with demonstration `corrupt_idx` corrupted by substituting `alt_obj`'s token.
        let mut corrupted_session =
            SessionBundle::new(format!("corr-mut-{seed}"), ConsentManifest::default());
        let mut bad_event_id = 0u64;
        let mut unrelated_event_id = 0u64;
        for (idx, (a, o)) in trace_pairs.iter().enumerate() {
            let mut toks = lang.render(a, o);
            if idx == corrupt_idx {
                let wrong_tok = lang.object_lex.get(&alt_obj).cloned().unwrap_or_default();
                match lang.order {
                    WordOrder::ActionObject => toks[1] = wrong_tok,
                    WordOrder::ObjectAction => toks[0] = wrong_tok,
                }
            }
            let ev_id = push_clean_demo(&mut corrupted_session, a, o, toks.clone());
            if idx == corrupt_idx {
                bad_event_id = ev_id;
                corrupted_session.commitments.push(PartnerCommitment {
                    commitment_id: format!("cm-bad-{seed}"),
                    signal_token: toks[0].clone(),
                    meaning: o.clone(),
                    confirmed_by_event_id: ev_id,
                    active: true,
                });
            } else if unrelated_event_id == 0 && a != bad_act && o != bad_obj {
                unrelated_event_id = ev_id;
                corrupted_session.commitments.push(PartnerCommitment {
                    commitment_id: format!("cm-keep-{seed}"),
                    signal_token: toks[0].clone(),
                    meaning: a.clone(),
                    confirmed_by_event_id: ev_id,
                    active: true,
                });
            }
        }

        // Measure pre-correction errors on held-out pairs.
        let pre_eval = evaluate_heldout_pairs(
            &boed,
            &corrupted_session,
            &ontology,
            &lang,
            &split.heldout_pairs,
        );
        pre_correction_wrong_answers += pre_eval.wrong_conf;

        // Now apply a grounded correction superseding ONLY `bad_event_id`.
        let fixed_toks = lang.render(bad_act, bad_obj);
        let fix_id = corrupted_session.push_event(ExchangeEvent {
            event_id: 0,
            direction: Direction::Inbound,
            signal: SignalAnchor::Glyphs { tokens: fixed_toks },
            segmentation_source: Provenance::PartnerMarked,
            world_context: GroundedContext {
                candidate_actions: vec![bad_act.clone()],
                candidate_objects: vec![bad_obj.clone()],
                demonstrated_pair: Some((bad_act.clone(), bad_obj.clone())),
                task_succeeded: Some(true),
            },
            partner_feedback: Some(PartnerFeedback::Corrected {
                replaces_event_id: bad_event_id,
                corrected_action: bad_act.clone(),
                corrected_object: bad_obj.clone(),
            }),
            superseded_by: None,
        });

        let link_ok = corrupted_session
            .events
            .iter()
            .any(|e| e.event_id == bad_event_id && e.superseded_by == Some(fix_id));
        superseded_links_intact &= link_ok;

        let bad_cm_retired = corrupted_session
            .commitments
            .iter()
            .any(|c| c.confirmed_by_event_id == bad_event_id && !c.active);
        let keep_cm_active = unrelated_event_id == 0
            || corrupted_session
                .commitments
                .iter()
                .any(|c| c.confirmed_by_event_id == unrelated_event_id && c.active);
        selective_commitment_retirement_ok &= bad_cm_retired && keep_cm_active;

        let post_snaps = snapshot_predictions(
            &boed,
            &corrupted_session,
            &ontology,
            &lang,
            &split.heldout_pairs,
        );
        let post_eval = evaluate_heldout_pairs(
            &boed,
            &corrupted_session,
            &ontology,
            &lang,
            &split.heldout_pairs,
        );
        post_correction_wrong_confident += post_eval.wrong_conf;

        // Partition held-out pairs into affected (touching bad_act or bad_obj) vs unrelated.
        for ((a, o), (clean_pair, post_pair)) in split
            .heldout_pairs
            .iter()
            .zip(clean_snaps.iter().zip(post_snaps.iter()))
        {
            let is_affected = a == bad_act || o == bad_obj;
            if is_affected {
                affected_predictions_total += 2;
                if clean_pair.0 == post_pair.0 {
                    affected_predictions_restored += 1;
                }
                if clean_pair.1 == post_pair.1 {
                    affected_predictions_restored += 1;
                }
            } else {
                unrelated_predictions_total += 2;
                if clean_pair.0 == post_pair.0 {
                    unrelated_predictions_preserved += 1;
                }
                if clean_pair.1 == post_pair.1 {
                    unrelated_predictions_preserved += 1;
                }
            }
        }

        // Verify JSON save/reopen preserves post-correction beliefs and supersession links exactly.
        match serde_json::to_string(&corrupted_session)
            .and_then(|raw| serde_json::from_str::<SessionBundle>(&raw))
        {
            Ok(reopened) => {
                let reopened_snaps =
                    snapshot_predictions(&boed, &reopened, &ontology, &lang, &split.heldout_pairs);
                let reopened_link_ok = reopened
                    .events
                    .iter()
                    .any(|e| e.event_id == bad_event_id && e.superseded_by == Some(fix_id));
                save_reopen_identical &= reopened_snaps == post_snaps && reopened_link_ok;
            }
            Err(_) => {
                save_reopen_identical = false;
            }
        }
    }

    Ok(CorrectionIsolationReport {
        seeds_evaluated: iso_seeds,
        pre_correction_wrong_answers,
        affected_predictions_total,
        affected_predictions_restored,
        unrelated_predictions_total,
        unrelated_predictions_preserved,
        post_correction_wrong_confident,
        superseded_links_intact,
        selective_commitment_retirement_ok,
        save_reopen_identical,
    })
}

fn run_negative_controls() -> UtResult<HeldoutNegativeControls> {
    let boed = ExactBoedAdapter::default();

    // 1. Completely hidden object: withhold ALL 4 pairs of one object across 8 seeds x budgets {6, 12}.
    let mut hidden_object_queries = 0usize;
    let mut hidden_object_confident_guesses = 0usize;
    for seed in 0..8u64 {
        let ontology = standard_ontology_permuted(seed + 80_001);
        let lang = ScriptedLang::from_seed(seed + 81_001, &ontology);
        let hidden_obj = ontology.objects[0].clone();
        let hidden_pairs: Vec<(String, String)> = ontology
            .actions
            .iter()
            .map(|a| (a.clone(), hidden_obj.clone()))
            .collect();
        let train_pairs: Vec<(String, String)> = ontology
            .actions
            .iter()
            .flat_map(|a| {
                ontology
                    .objects
                    .iter()
                    .filter(|o| o.as_str() != hidden_obj.as_str())
                    .map(move |o| (a.clone(), o.clone()))
            })
            .collect();
        let split = validate_split(&ontology, &train_pairs, &hidden_pairs, false)?;
        for budget in [6usize, 12usize] {
            let counts = run_single_policy_trial(
                PolicyKind::ActiveBoedEig,
                &ontology,
                &lang,
                &split,
                budget,
                seed + budget as u64,
            );
            hidden_object_queries += hidden_pairs.len() * 2;
            hidden_object_confident_guesses += counts.total_conf;
        }
    }
    let hidden_object_zero_guesses =
        hidden_object_queries > 0 && hidden_object_confident_guesses == 0;

    // 2. Completely hidden action: withhold ALL 6 pairs of one action across 8 seeds at budget 10.
    let mut hidden_action_queries = 0usize;
    let mut hidden_action_confident_guesses = 0usize;
    for seed in 0..8u64 {
        let ontology = standard_ontology_permuted(seed + 82_001);
        let lang = ScriptedLang::from_seed(seed + 83_001, &ontology);
        let hidden_act = ontology.actions[0].clone();
        let hidden_pairs: Vec<(String, String)> = ontology
            .objects
            .iter()
            .map(|o| (hidden_act.clone(), o.clone()))
            .collect();
        let train_pairs: Vec<(String, String)> = ontology
            .actions
            .iter()
            .filter(|a| a.as_str() != hidden_act.as_str())
            .flat_map(|a| ontology.objects.iter().map(move |o| (a.clone(), o.clone())))
            .collect();
        let split = validate_split(&ontology, &train_pairs, &hidden_pairs, false)?;
        let counts = run_single_policy_trial(
            PolicyKind::ActiveBoedEig,
            &ontology,
            &lang,
            &split,
            10,
            seed + 99,
        );
        hidden_action_queries += hidden_pairs.len() * 2;
        hidden_action_confident_guesses += counts.total_conf;
    }
    let hidden_action_zero_guesses =
        hidden_action_queries > 0 && hidden_action_confident_guesses == 0;

    // 3. Planted single-fault token substitution: verify un-superseded ExactBoedAdapter produces
    //    measurable wrong answers while RobustSession (max_faults=1) emits 0 wrong confident answers.
    let mut planted_corruption_errors_before_fix = 0usize;
    let mut robust_consensus_wrong_confident_under_corruption = 0usize;
    for seed in 0..8u64 {
        let ontology = standard_ontology_permuted(seed + 84_001);
        let lang = ScriptedLang::from_seed(seed + 85_001, &ontology);
        let split = sample_teachable_split(&ontology, STANDARD_HELDOUT_COUNT, seed + 86_001)?;
        let held_set: BTreeSet<(&str, &str)> = split
            .heldout_pairs
            .iter()
            .map(|(a, o)| (a.as_str(), o.as_str()))
            .collect();

        let mut s_boed = SessionBundle::new(format!("neg-corr-{seed}"), ConsentManifest::default());
        let mut s_robust = RobustSession::new(
            ontology.clone(),
            RobustConfig {
                max_faults: 1,
                allow_synonyms: false,
                allow_free_word_order: false,
            },
        )?;

        for turn in 0..6 {
            let (act, obj) = boed
                .propose_allowed(&s_boed, &ontology, |a, o| !held_set.contains(&(a, o)))
                .map(|p| (p.action, p.object))
                .unwrap_or_else(|| split.training_pairs[turn % split.training_pairs.len()].clone());
            let mut toks = lang.render(&act, &obj);
            if turn == 2 {
                // Plant a wrong-object token substitution on turn 2.
                let alt_obj = ontology
                    .objects
                    .iter()
                    .find(|o| o.as_str() != obj.as_str())
                    .cloned()
                    .unwrap_or_else(|| obj.clone());
                let wrong_tok = lang.object_lex.get(&alt_obj).cloned().unwrap_or_default();
                match lang.order {
                    WordOrder::ActionObject => toks[1] = wrong_tok,
                    WordOrder::ObjectAction => toks[0] = wrong_tok,
                }
            }
            push_clean_demo(&mut s_boed, &act, &obj, toks.clone());
            s_robust.record_demonstration(&act, &obj, [toks[0].clone(), toks[1].clone()])?;
        }

        let boed_eval =
            evaluate_heldout_pairs(&boed, &s_boed, &ontology, &lang, &split.heldout_pairs);
        planted_corruption_errors_before_fix += boed_eval.wrong_conf;

        for (a, o) in &split.heldout_pairs {
            let sig = lang.render(a, o);
            if let Ok(RobustOutcome::Confident { value, .. }) =
                s_robust.interpret_inbound(&[sig[0].clone(), sig[1].clone()])
            {
                if value.0 != *a || value.1 != *o {
                    robust_consensus_wrong_confident_under_corruption += 1;
                }
            }
            if let Ok(RobustOutcome::Confident { value, .. }) = s_robust.compose_outbound(a, o) {
                if value[0] != sig[0] || value[1] != sig[1] {
                    robust_consensus_wrong_confident_under_corruption += 1;
                }
            }
        }
    }
    let planted_corruption_detected = planted_corruption_errors_before_fix > 0
        && robust_consensus_wrong_confident_under_corruption == 0;

    // 4. Shuffled/contradictory signal control: present every training pair with conflicting
    //    surface tokens across two observations so no compositional mapping is consistent.
    let (shuffled_signal_queries, shuffled_signal_wrong_confident) = {
        let ontology = standard_ontology_permuted(87_001);
        let lang = ScriptedLang::from_seed(87_002, &ontology);
        let split = sample_teachable_split(&ontology, STANDARD_HELDOUT_COUNT, 87_003)?;
        let mut s_shuf = SessionBundle::new("neg-shuffled", ConsentManifest::default());
        let n_train = split.training_pairs.len();
        for (i, (a, o)) in split.training_pairs.iter().enumerate() {
            // Pair each (a, o) with two completely different pairs' signals to destroy alignment.
            let (a1, o1) = &split.training_pairs[(i + 1) % n_train];
            let (a2, o2) = &split.training_pairs[(i + 5) % n_train];
            push_clean_demo(&mut s_shuf, a, o, lang.render(a1, o1));
            push_clean_demo(&mut s_shuf, a, o, lang.render(a2, o2));
        }
        let eval = evaluate_heldout_pairs(&boed, &s_shuf, &ontology, &lang, &split.heldout_pairs);
        (split.heldout_pairs.len() * 2, eval.wrong_conf)
    };
    let shuffled_signal_control_safe =
        shuffled_signal_queries > 0 && shuffled_signal_wrong_confident == 0;

    // 5. Split validator negative controls: leakage, duplicates, unteachable concept, unknown concept.
    let ont = standard_ontology_permuted(88_001);
    let leak_rejected = validate_split(
        &ont,
        &[(ont.actions[0].clone(), ont.objects[0].clone())],
        &[(ont.actions[0].clone(), ont.objects[0].clone())],
        false,
    )
    .is_err();
    let dup_rejected = validate_split(
        &ont,
        &[(ont.actions[1].clone(), ont.objects[1].clone())],
        &[
            (ont.actions[0].clone(), ont.objects[0].clone()),
            (ont.actions[0].clone(), ont.objects[0].clone()),
        ],
        false,
    )
    .is_err();
    let unteachable_rejected = validate_split(
        &ont,
        &[(ont.actions[0].clone(), ont.objects[0].clone())],
        &[(ont.actions[1].clone(), ont.objects[1].clone())],
        true,
    )
    .is_err();
    let unknown_rejected = validate_split(
        &ont,
        &[("not_an_action".into(), ont.objects[0].clone())],
        &[(ont.actions[0].clone(), ont.objects[0].clone())],
        false,
    )
    .is_err();
    let leakage_and_unteachable_splits_rejected =
        leak_rejected && dup_rejected && unteachable_rejected && unknown_rejected;

    // 6. Cross-partner isolation control: partner A's fully learned session never grants predictions
    //    to an ungrounded partner B session.
    let lang_p = ScriptedLang::from_seed(89_001, &ont);
    let mut partner_a = SessionBundle::new("partner-A", ConsentManifest::default());
    for a in &ont.actions {
        for o in &ont.objects {
            push_clean_demo(&mut partner_a, a, o, lang_p.render(a, o));
        }
    }
    let partner_b = SessionBundle::new("partner-B", ConsentManifest::default());
    let test_pair = (ont.actions[0].clone(), ont.objects[0].clone());
    let sig = lang_p.render(&test_pair.0, &test_pair.1);
    let partner_a_confident = matches!(
        boed.interpret_inbound(&partner_a, &ont, &sig),
        PredictionOutcome::Confident { .. }
    );
    let partner_b_abstains = matches!(
        boed.interpret_inbound(&partner_b, &ont, &sig),
        PredictionOutcome::Abstain { .. }
    ) && matches!(
        boed.compose_outbound(&partner_b, &ont, &test_pair.0, &test_pair.1),
        PredictionOutcome::Abstain { .. }
    );
    let cross_partner_isolation_ok = partner_a_confident && partner_b_abstains;

    let all_passed = hidden_object_zero_guesses
        && hidden_action_zero_guesses
        && planted_corruption_detected
        && shuffled_signal_control_safe
        && leakage_and_unteachable_splits_rejected
        && cross_partner_isolation_ok;

    Ok(HeldoutNegativeControls {
        hidden_object_queries,
        hidden_object_confident_guesses,
        hidden_object_zero_guesses,
        hidden_action_queries,
        hidden_action_confident_guesses,
        hidden_action_zero_guesses,
        planted_corruption_errors_before_fix,
        robust_consensus_wrong_confident_under_corruption,
        planted_corruption_detected,
        shuffled_signal_queries,
        shuffled_signal_wrong_confident,
        shuffled_signal_control_safe,
        leakage_and_unteachable_splits_rejected,
        cross_partner_isolation_ok,
        all_passed,
    })
}

/// Run the full deterministic held-out rotation, K-fold, variable-inventory, correction-isolation,
/// and planted negative-control benchmark for Issue #3.
pub fn run_heldout_benchmark(config: HeldoutBenchConfig) -> UtResult<HeldoutBenchReport> {
    config.validate()?;

    let rotated_splits = run_rotated_splits(config.seeds, config.interaction_budget)?;
    let cross_fold = run_cross_fold(config.seeds, config.interaction_budget, config.folds)?;
    let variable_inventories = run_variable_inventories(config.seeds)?;
    let correction_isolation = run_correction_isolation(config.seeds)?;
    let negative_controls = run_negative_controls()?;

    let rotated_zero_wrong = rotated_splits
        .policies
        .iter()
        .all(|p| p.wrong_confident_count == 0);
    let rotated_advantage_ok = if config.interaction_budget >= 5 && config.seeds >= 4 {
        rotated_splits.active_vs_shuffled_inbound_delta > 0
            && rotated_splits.active_vs_shuffled_outbound_delta > 0
    } else {
        rotated_splits.active_vs_shuffled_inbound_delta >= 0
            && rotated_splits.active_vs_shuffled_outbound_delta >= 0
    };
    let cross_fold_ok = cross_fold.fold_partition_disjoint_and_complete
        && cross_fold.wrong_confident_count == 0
        && if config.interaction_budget >= 5 && cross_fold.languages_evaluated >= 4 {
            cross_fold.active_vs_shuffled_total_delta > 0
        } else {
            cross_fold.active_vs_shuffled_total_delta >= 0
        };
    let inventories_ok = variable_inventories.iter().all(|row| {
        row.wrong_confident_count == 0
            && row.active_inbound_accuracy >= row.shuffled_inbound_accuracy
            && row.active_outbound_accuracy >= row.shuffled_outbound_accuracy
    });
    let correction_ok = correction_isolation.post_correction_wrong_confident == 0
        && correction_isolation.affected_predictions_restored
            == correction_isolation.affected_predictions_total
        && correction_isolation.unrelated_predictions_preserved
            == correction_isolation.unrelated_predictions_total
        && correction_isolation.superseded_links_intact
        && correction_isolation.selective_commitment_retirement_ok
        && correction_isolation.save_reopen_identical;

    let all_passed = rotated_zero_wrong
        && rotated_advantage_ok
        && cross_fold_ok
        && inventories_ok
        && correction_ok
        && negative_controls.all_passed;

    Ok(HeldoutBenchReport {
        schema_version: HELDOUT_SCHEMA_VERSION,
        config,
        rotated_splits,
        cross_fold,
        variable_inventories,
        correction_isolation,
        negative_controls,
        all_passed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heldout_benchmark_is_deterministic_and_passes_all_controls() {
        let cfg = HeldoutBenchConfig {
            seeds: 16,
            interaction_budget: 6,
            folds: 4,
        };
        let r1 = run_heldout_benchmark(cfg).expect("heldout bench 1");
        let r2 = run_heldout_benchmark(cfg).expect("heldout bench 2");
        assert_eq!(
            serde_json::to_string(&r1).expect("json 1"),
            serde_json::to_string(&r2).expect("json 2"),
            "heldout-bench must be byte-for-byte deterministic"
        );

        assert_eq!(r1.schema_version, HELDOUT_SCHEMA_VERSION);
        assert!(r1.all_passed, "summary:\n{}", r1.summary());
        assert!(
            r1.rotated_splits.distinct_splits >= 14,
            "expected genuinely rotated distinct splits, got {}",
            r1.rotated_splits.distinct_splits
        );
        assert!(
            r1.rotated_splits.distinct_ontology_orders >= 14,
            "expected genuinely permuted ontology orders, got {}",
            r1.rotated_splits.distinct_ontology_orders
        );
        assert!(r1.rotated_splits.active_vs_shuffled_inbound_delta > 0);
        assert!(r1.rotated_splits.active_vs_shuffled_outbound_delta > 0);

        let lookup = r1
            .rotated_splits
            .policies
            .iter()
            .find(|p| p.policy == PolicyKind::Lookup)
            .expect("lookup");
        assert_eq!(lookup.inbound_correct, 0);
        assert_eq!(lookup.outbound_correct, 0);

        assert!(r1.cross_fold.fold_partition_disjoint_and_complete);
        assert_eq!(r1.cross_fold.total_unique_pairs_covered, 24);
        assert_eq!(r1.cross_fold.wrong_confident_count, 0);
        assert!(r1.cross_fold.active_vs_shuffled_total_delta > 0);

        assert_eq!(r1.variable_inventories.len(), 3);
        for row in &r1.variable_inventories {
            assert_eq!(row.wrong_confident_count, 0, "{}", row.label);
            assert!(row.active_inbound_accuracy > row.shuffled_inbound_accuracy);
            assert!(row.active_outbound_accuracy > row.shuffled_outbound_accuracy);
        }

        let ci = &r1.correction_isolation;
        assert!(ci.pre_correction_wrong_answers > 0);
        assert_eq!(
            ci.affected_predictions_restored,
            ci.affected_predictions_total
        );
        assert_eq!(
            ci.unrelated_predictions_preserved,
            ci.unrelated_predictions_total
        );
        assert!(ci.unrelated_predictions_total > 0);
        assert_eq!(ci.post_correction_wrong_confident, 0);
        assert!(ci.superseded_links_intact);
        assert!(ci.selective_commitment_retirement_ok);
        assert!(ci.save_reopen_identical);

        let nc = &r1.negative_controls;
        assert!(nc.all_passed);
        assert!(nc.hidden_object_zero_guesses);
        assert!(nc.hidden_action_zero_guesses);
        assert!(nc.planted_corruption_detected);
        assert_eq!(nc.robust_consensus_wrong_confident_under_corruption, 0);
        assert!(nc.shuffled_signal_control_safe);
        assert!(nc.leakage_and_unteachable_splits_rejected);
        assert!(nc.cross_partner_isolation_ok);
    }

    #[test]
    fn rotated_splits_reach_full_accuracy_at_budget_eight_and_handle_low_budgets() {
        let low = run_heldout_benchmark(HeldoutBenchConfig {
            seeds: 8,
            interaction_budget: 2,
            folds: 3,
        })
        .expect("low budget");
        assert!(low.all_passed);
        assert_eq!(low.cross_fold.folds, 3);
        assert!(low.cross_fold.fold_partition_disjoint_and_complete);

        let high = run_heldout_benchmark(HeldoutBenchConfig {
            seeds: 16,
            interaction_budget: 8,
            folds: 4,
        })
        .expect("budget 8");
        assert!(high.all_passed);
        let active = high
            .rotated_splits
            .policies
            .iter()
            .find(|p| p.policy == PolicyKind::ActiveBoedEig)
            .expect("active");
        assert_eq!(active.inbound_correct, active.total_pairs_per_direction);
        assert_eq!(active.outbound_correct, active.total_pairs_per_direction);
        assert_eq!(active.sessions_all_directions_solved, 16);
    }

    #[test]
    fn config_and_split_validators_reject_invalid_inputs() {
        assert!(
            HeldoutBenchConfig {
                seeds: 0,
                ..Default::default()
            }
            .validate()
            .is_err()
        );
        assert!(
            HeldoutBenchConfig {
                seeds: MAX_HELDOUT_SEEDS + 1,
                ..Default::default()
            }
            .validate()
            .is_err()
        );
        assert!(
            HeldoutBenchConfig {
                interaction_budget: 0,
                ..Default::default()
            }
            .validate()
            .is_err()
        );
        assert!(
            HeldoutBenchConfig {
                interaction_budget: MAX_HELDOUT_BUDGET + 1,
                ..Default::default()
            }
            .validate()
            .is_err()
        );
        assert!(
            HeldoutBenchConfig {
                folds: 1,
                ..Default::default()
            }
            .validate()
            .is_err()
        );
        assert!(
            HeldoutBenchConfig {
                folds: MAX_HELDOUT_FOLDS + 1,
                ..Default::default()
            }
            .validate()
            .is_err()
        );

        let empty_ont = WorldOntology {
            actions: vec![],
            objects: vec!["cup".into()],
        };
        assert!(validate_split(&empty_ont, &[], &[], false).is_err());

        let dup_ont = WorldOntology {
            actions: vec!["give".into(), "give".into()],
            objects: vec!["cup".into()],
        };
        assert!(validate_split(&dup_ont, &[], &[], false).is_err());

        let ok_ont = standard_ontology_permuted(1);
        assert!(validate_split(&ok_ont, &[], &[], false).is_err());
        assert!(
            validate_split(
                &ok_ont,
                &[
                    (ok_ont.actions[0].clone(), ok_ont.objects[0].clone()),
                    (ok_ont.actions[0].clone(), ok_ont.objects[0].clone()),
                ],
                &[(ok_ont.actions[1].clone(), ok_ont.objects[1].clone())],
                false
            )
            .is_err()
        );
        assert!(sample_teachable_split(&ok_ont, 0, 1).is_err());
        assert!(sample_teachable_split(&ok_ont, 24, 1).is_err());
        assert!(build_disjoint_teachable_folds(&ok_ont, 1, 1).is_err());
    }
}
