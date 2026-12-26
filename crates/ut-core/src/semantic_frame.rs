//! Typology-aware propositional semantic frame representation, directional
//! temporal-order timeline graphs, and deterministic under-specification alerts.
//!
//! Pure-Rust and zero external runtime dependencies beyond workspace crates.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation;

use crate::glossary::primary_lang;
use crate::qa::{ModalityBucket, clause_has_negation, detect_modality_bucket};
use crate::receipt::Severity;

/// Canonical thematic / semantic role of a frame participant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParticipantRole {
    Agent,
    Patient,
    Recipient,
    Location,
    Time,
}

/// Propositional polarity bucket.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Polarity {
    Positive,
    Negative,
    Restrictive,
}

/// Canonical deontic / epistemic modality bucket.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Modality {
    Declarative,
    Obligation,
    Prohibition,
    Permission,
    EpistemicPossibility,
}

impl From<ModalityBucket> for Modality {
    fn from(value: ModalityBucket) -> Self {
        match value {
            ModalityBucket::None => Self::Declarative,
            ModalityBucket::Obligation => Self::Obligation,
            ModalityBucket::Prohibition => Self::Prohibition,
            ModalityBucket::Permission => Self::Permission,
            ModalityBucket::EpistemicPossibility => Self::EpistemicPossibility,
        }
    }
}

/// Grammaticalized evidentiality status (Aikhenvald 2004).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Evidentiality {
    Unspecified,
    DirectWitnessed,
    IndirectReported,
    Inferential,
}

/// First-person plural clusivity status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Clusivity {
    NotApplicable,
    AmbiguousFirstPlural,
    Inclusive,
    Exclusive,
}

/// Second-person honorific / T-V register status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HonorificRegister {
    NotApplicable,
    UnspecifiedDefault,
    PlainInformal,
    PoliteNeutral,
    FormalHonorific,
}

/// A typed participant bound to a semantic frame.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Participant {
    pub role: ParticipantRole,
    pub canonical_id: String,
    pub surface: String,
    pub polarity: Polarity,
}

/// Journey / event boundary phase (kept separate from schedule revision order).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TemporalPhaseTag {
    Origin,
    Destination,
}

/// Schedule revision order (`original / previous` vs `new / updated`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RevisionOrder {
    Original,
    Updated,
}

/// Relative shift direction (`earlier / moved up` vs `later / delayed`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShiftDirection {
    Earlier,
    Later,
}

/// Directional bound orientation on a time anchor (`<= T` vs `>= T`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimeBoundKind {
    UpperBound,
    LowerBound,
}

/// A normalized node on the propositional temporal timeline.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "key", rename_all = "snake_case")]
pub enum TemporalAnchor {
    Clock(String),
    Weekday(String),
    MonthDay(String),
    Month(String),
    TimeOfDay(String),
    RelativeDay(String),
    Year(String),
    Duration(String),
    Event(String),
    Phase(TemporalPhaseTag),
    Revision(RevisionOrder),
    ClauseAction,
}

impl TemporalAnchor {
    pub fn is_time_value(&self) -> bool {
        matches!(
            self,
            Self::Clock(_)
                | Self::Weekday(_)
                | Self::MonthDay(_)
                | Self::Month(_)
                | Self::TimeOfDay(_)
                | Self::RelativeDay(_)
                | Self::Year(_)
                | Self::Duration(_)
        )
    }

    pub fn canonical_key(&self) -> String {
        match self {
            Self::Clock(k)
            | Self::Weekday(k)
            | Self::MonthDay(k)
            | Self::Month(k)
            | Self::TimeOfDay(k)
            | Self::RelativeDay(k)
            | Self::Year(k)
            | Self::Duration(k)
            | Self::Event(k) => k.clone(),
            Self::Phase(TemporalPhaseTag::Origin) => "phase:origin".into(),
            Self::Phase(TemporalPhaseTag::Destination) => "phase:destination".into(),
            Self::Revision(RevisionOrder::Original) => "rev:original".into(),
            Self::Revision(RevisionOrder::Updated) => "rev:updated".into(),
            Self::ClauseAction => "clause:action".into(),
        }
    }
}

/// Edge label in the directional timeline / anchor graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TemporalOrder {
    Before,
    StartsAt,
    EndsAt,
    ShiftedFromTo,
    ReplacedWith,
    Excluded,
    CoOccurs,
}

/// Directed temporal relation between two timeline anchors.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct TemporalRelation {
    pub earlier: TemporalAnchor,
    pub later: TemporalAnchor,
    pub relation: TemporalOrder,
}

/// A directional timeline / anchor graph extracted from a segment.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemporalGraph {
    pub edges: BTreeSet<TemporalRelation>,
    pub bounds: BTreeSet<(TemporalAnchor, TimeBoundKind, TemporalAnchor)>,
    pub shift_directions: BTreeSet<ShiftDirection>,
}

impl TemporalGraph {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_relation(
        &mut self,
        earlier: TemporalAnchor,
        later: TemporalAnchor,
        relation: TemporalOrder,
    ) {
        if earlier == later
            && relation != TemporalOrder::ReplacedWith
            && relation != TemporalOrder::Excluded
        {
            return;
        }
        self.edges.insert(TemporalRelation {
            earlier,
            later,
            relation,
        });
    }

    pub fn add_bound(&mut self, event: TemporalAnchor, kind: TimeBoundKind, time: TemporalAnchor) {
        self.bounds.insert((event, kind, time));
    }

    pub fn relations(&self) -> &BTreeSet<TemporalRelation> {
        &self.edges
    }

    fn strict_precedence_pairs(&self) -> BTreeSet<(TemporalAnchor, TemporalAnchor)> {
        let mut adj: BTreeMap<TemporalAnchor, BTreeSet<TemporalAnchor>> = BTreeMap::new();
        let mut nodes: BTreeSet<TemporalAnchor> = BTreeSet::new();
        for rel in &self.edges {
            if matches!(
                rel.relation,
                TemporalOrder::Before | TemporalOrder::ShiftedFromTo | TemporalOrder::StartsAt
            ) && rel.earlier != TemporalAnchor::ClauseAction
                && rel.later != TemporalAnchor::ClauseAction
            {
                nodes.insert(rel.earlier.clone());
                nodes.insert(rel.later.clone());
                adj.entry(rel.earlier.clone())
                    .or_default()
                    .insert(rel.later.clone());
            }
        }
        let mut reach = BTreeSet::new();
        for start in &nodes {
            let mut visited = BTreeSet::new();
            let mut stack: Vec<TemporalAnchor> = adj
                .get(start)
                .map(|s| s.iter().cloned().collect())
                .unwrap_or_default();
            while let Some(cur) = stack.pop() {
                if !visited.insert(cur.clone()) {
                    continue;
                }
                reach.insert((start.clone(), cur.clone()));
                if let Some(nexts) = adj.get(&cur) {
                    for n in nexts {
                        if !visited.contains(n) {
                            stack.push(n.clone());
                        }
                    }
                }
            }
        }
        reach
    }

    /// Return `true` when strict ordering edges contain a directed cycle.
    pub fn has_cycle(&self) -> bool {
        let reach = self.strict_precedence_pairs();
        reach.iter().any(|(a, b)| a == b)
    }

    /// Compare two temporal graphs for cross-lingual timeline swaps, event-time swaps,
    /// bound inversions, or shift-vs-exclusion contradictions.
    pub fn compare(&self, other: &TemporalGraph) -> TemporalComparison {
        let src_reach = self.strict_precedence_pairs();
        let tgt_reach = other.strict_precedence_pairs();
        let src_cycle = src_reach.iter().any(|(a, b)| a == b);
        let tgt_cycle = tgt_reach.iter().any(|(a, b)| a == b);

        if !src_cycle && !tgt_cycle {
            for (a, b) in &src_reach {
                if a != b && tgt_reach.contains(&(b.clone(), a.clone())) {
                    return TemporalComparison::OrderReversed {
                        earlier: a.canonical_key(),
                        later: b.canonical_key(),
                    };
                }
            }
            // Also detect single-anchor converse reversals against `ClauseAction`
            // (e.g. `"Pay before signing"` vs `"Sign before paying"` / `"After signing, pay"`).
            let unique_clause_action_rel =
                |graph: &TemporalGraph| -> BTreeMap<TemporalAnchor, bool> {
                    let mut by_anchor: BTreeMap<TemporalAnchor, BTreeSet<bool>> = BTreeMap::new();
                    for rel in &graph.edges {
                        if rel.relation == TemporalOrder::Before {
                            if rel.later == TemporalAnchor::ClauseAction
                                && rel.earlier != TemporalAnchor::ClauseAction
                            {
                                by_anchor
                                    .entry(rel.earlier.clone())
                                    .or_default()
                                    .insert(true);
                            } else if rel.earlier == TemporalAnchor::ClauseAction
                                && rel.later != TemporalAnchor::ClauseAction
                            {
                                by_anchor
                                    .entry(rel.later.clone())
                                    .or_default()
                                    .insert(false);
                            }
                        }
                    }
                    by_anchor
                        .into_iter()
                        .filter_map(|(a, dirs)| {
                            (dirs.len() == 1)
                                .then(|| dirs.into_iter().next().map(|d| (a, d)))
                                .flatten()
                        })
                        .collect()
                };
            let src_ca = unique_clause_action_rel(self);
            let tgt_ca = unique_clause_action_rel(other);
            for (anchor, s_dir) in &src_ca {
                if let Some(t_dir) = tgt_ca.get(anchor)
                    && s_dir != t_dir
                {
                    let key = anchor.canonical_key();
                    return TemporalComparison::OrderReversed {
                        earlier: if *s_dir {
                            key.clone()
                        } else {
                            "clause:action".into()
                        },
                        later: if *s_dir { "clause:action".into() } else { key },
                    };
                }
            }
        }

        // Check event-to-time, phase-to-time, revision-to-time, and calendar/part-of-day bindings.
        let pairs_swapped =
            |sp: &BTreeSet<(String, String)>, tp: &BTreeSet<(String, String)>| -> bool {
                if sp.len() < 2 || tp.len() != sp.len() || sp == tp {
                    return false;
                }
                let sa: BTreeSet<&str> = sp.iter().map(|p| p.0.as_str()).collect();
                let ta: BTreeSet<&str> = tp.iter().map(|p| p.0.as_str()).collect();
                let sv: BTreeSet<&str> = sp.iter().map(|p| p.1.as_str()).collect();
                let tv: BTreeSet<&str> = tp.iter().map(|p| p.1.as_str()).collect();
                sa == ta && sv == tv && sa.len() >= 2 && sv.len() >= 2
            };
        let unique_anchor_pairs = |graph: &TemporalGraph,
                                   pred: &dyn Fn(&TemporalAnchor, &TemporalAnchor) -> bool|
         -> BTreeSet<(String, String)> {
            let mut by_anchor: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
            for e in &graph.edges {
                if e.relation == TemporalOrder::CoOccurs && pred(&e.earlier, &e.later) {
                    by_anchor
                        .entry(e.earlier.canonical_key())
                        .or_default()
                        .insert(e.later.canonical_key());
                }
            }
            by_anchor
                .into_iter()
                .filter_map(|(a, vs)| {
                    (vs.len() == 1)
                        .then(|| vs.into_iter().next().map(|v| (a, v)))
                        .flatten()
                })
                .collect()
        };

        for kind in 0u8..8u8 {
            let mut core_modes_matched = false;
            for mode in 0u8..5u8 {
                if mode == 4 && core_modes_matched {
                    continue;
                }
                let pred = |a: &TemporalAnchor, t: &TemporalAnchor| -> bool {
                    if time_kind_tag(t) != Some(kind) {
                        return false;
                    }
                    match mode {
                        0 => matches!(a, TemporalAnchor::Phase(_)),
                        1 => matches!(a, TemporalAnchor::Revision(_)),
                        2 => matches!(a, TemporalAnchor::Event(k) if !is_venue_or_vehicle_event(k)),
                        3 => matches!(a, TemporalAnchor::Event(k) if is_venue_or_vehicle_event(k)),
                        _ => matches!(a, TemporalAnchor::Event(_)),
                    }
                };
                let sp = unique_anchor_pairs(self, &pred);
                let tp = unique_anchor_pairs(other, &pred);
                if pairs_swapped(&sp, &tp) {
                    return TemporalComparison::EventTimeSwapped;
                }
                // Detect swaps of 2-element interval/set bindings across two anchors
                // (e.g. `Morning shift 08:00-12:00 and evening shift 13:00-17:00` swapped).
                let anchor_sets = |graph: &TemporalGraph| -> BTreeMap<String, BTreeSet<String>> {
                    let mut map: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
                    for e in &graph.edges {
                        if e.relation == TemporalOrder::CoOccurs && pred(&e.earlier, &e.later) {
                            map.entry(e.earlier.canonical_key())
                                .or_default()
                                .insert(e.later.canonical_key());
                        }
                    }
                    map
                };
                let ss = anchor_sets(self);
                let ts = anchor_sets(other);
                if ss.len() >= 2 && ss == ts {
                    if matches!(mode, 0..=3) {
                        core_modes_matched = true;
                    }
                } else if ss.len() >= 2 && ss.len() == ts.len() {
                    let sa: BTreeSet<&str> = ss.keys().map(String::as_str).collect();
                    let ta: BTreeSet<&str> = ts.keys().map(String::as_str).collect();
                    let sv_sets: BTreeSet<&BTreeSet<String>> = ss.values().collect();
                    let tv_sets: BTreeSet<&BTreeSet<String>> = ts.values().collect();
                    if sa == ta
                        && sv_sets == tv_sets
                        && sv_sets.len() == sa.len()
                        && ss.values().any(|v| v.len() == 2)
                        && ss != ts
                    {
                        return TemporalComparison::EventTimeSwapped;
                    }
                }
            }
        }
        // Mixed-granularity Phase / Revision / Event fallback (e.g. Phase(Origin)->May 4 vs Phase(Destination)->Friday).
        let mut mixed_core_matched = false;
        for mode in 0u8..4u8 {
            if mode == 3 && mixed_core_matched {
                continue;
            }
            let pred = |a: &TemporalAnchor, t: &TemporalAnchor| -> bool {
                t.is_time_value()
                    && match mode {
                        0 => matches!(a, TemporalAnchor::Phase(_)),
                        1 => matches!(a, TemporalAnchor::Revision(_)),
                        2 => matches!(a, TemporalAnchor::Event(k) if !is_venue_or_vehicle_event(k)),
                        _ => matches!(a, TemporalAnchor::Event(_)),
                    }
            };
            let sp = unique_anchor_pairs(self, &pred);
            let tp = unique_anchor_pairs(other, &pred);
            if sp.len() >= 2 && sp == tp && matches!(mode, 0..=2) {
                mixed_core_matched = true;
            }
            if pairs_swapped(&sp, &tp) {
                return TemporalComparison::EventTimeSwapped;
            }
        }
        for category_filter in 3u8..12u8 {
            let collect_pairs = |graph: &TemporalGraph| -> BTreeSet<(String, String)> {
                graph
                    .edges
                    .iter()
                    .filter(|e| e.relation == TemporalOrder::CoOccurs)
                    .filter(|e| match category_filter {
                        3 => {
                            matches!(e.earlier, TemporalAnchor::Weekday(_))
                                && matches!(e.later, TemporalAnchor::Clock(_))
                        }
                        4 => {
                            matches!(e.earlier, TemporalAnchor::MonthDay(_))
                                && matches!(e.later, TemporalAnchor::Clock(_))
                        }
                        5 => {
                            matches!(e.earlier, TemporalAnchor::Month(_))
                                && matches!(e.later, TemporalAnchor::Clock(_))
                        }
                        6 => {
                            matches!(e.earlier, TemporalAnchor::RelativeDay(_))
                                && matches!(e.later, TemporalAnchor::Clock(_))
                        }
                        7 => {
                            matches!(e.earlier, TemporalAnchor::TimeOfDay(_))
                                && matches!(e.later, TemporalAnchor::Clock(_))
                        }
                        8 => {
                            matches!(e.earlier, TemporalAnchor::TimeOfDay(_))
                                && matches!(
                                    e.later,
                                    TemporalAnchor::Weekday(_)
                                        | TemporalAnchor::MonthDay(_)
                                        | TemporalAnchor::Month(_)
                                        | TemporalAnchor::RelativeDay(_)
                                )
                        }
                        9 => {
                            matches!(e.earlier, TemporalAnchor::Weekday(_))
                                && matches!(e.later, TemporalAnchor::MonthDay(_))
                        }
                        10 => {
                            matches!(e.earlier, TemporalAnchor::TimeOfDay(_))
                                && matches!(e.later, TemporalAnchor::Duration(_))
                        }
                        _ => {
                            matches!(
                                e.earlier,
                                TemporalAnchor::Weekday(_)
                                    | TemporalAnchor::MonthDay(_)
                                    | TemporalAnchor::Month(_)
                            ) && matches!(e.later, TemporalAnchor::Duration(_))
                        }
                    })
                    .map(|e| (e.earlier.canonical_key(), e.later.canonical_key()))
                    .collect()
            };
            let sp = collect_pairs(self);
            let tp = collect_pairs(other);
            if pairs_swapped(&sp, &tp) {
                return TemporalComparison::EventTimeSwapped;
            }
        }

        // Check disjoint range endpoint pairing swaps (e.g. `09:00-12:00 & 14:00-17:00` vs `09:00-17:00 & 12:00-14:00`).
        for kind in 0u8..9u8 {
            let collect_ranges = |graph: &TemporalGraph| -> BTreeSet<(String, String)> {
                graph
                    .edges
                    .iter()
                    .filter(|e| {
                        e.relation == TemporalOrder::ShiftedFromTo
                            && time_kind_tag(&e.earlier) == Some(kind)
                            && time_kind_tag(&e.later) == Some(kind)
                    })
                    .map(|e| (e.earlier.canonical_key(), e.later.canonical_key()))
                    .collect()
            };
            let sr = collect_ranges(self);
            let tr = collect_ranges(other);
            if sr.len() >= 2 && tr.len() == sr.len() && sr != tr {
                let s_nodes: BTreeSet<&str> = sr
                    .iter()
                    .flat_map(|(a, b)| [a.as_str(), b.as_str()])
                    .collect();
                let t_nodes: BTreeSet<&str> = tr
                    .iter()
                    .flat_map(|(a, b)| [a.as_str(), b.as_str()])
                    .collect();
                if s_nodes == t_nodes && s_nodes.len() >= 4 {
                    return TemporalComparison::EventTimeSwapped;
                }
            }
        }

        // Check directional time bounds (e.g. `before 09:30` vs `after 09:30`).
        let src_bound_map = self.unique_time_bounds();
        let tgt_bound_map = other.unique_time_bounds();
        for (time, s_bound) in &src_bound_map {
            if let Some(t_bound) = tgt_bound_map.get(time)
                && s_bound != t_bound
            {
                return TemporalComparison::BoundInverted {
                    anchor: time.canonical_key(),
                };
            }
        }
        let src_ev_bounds = self.unique_event_time_bounds();
        let tgt_ev_bounds = other.unique_event_time_bounds();
        for ((ev, time), s_bound) in &src_ev_bounds {
            if let Some(t_bound) = tgt_ev_bounds.get(&(ev.clone(), time.clone()))
                && s_bound != t_bound
            {
                return TemporalComparison::BoundInverted {
                    anchor: format!("{}@{}", ev.canonical_key(), time.canonical_key()),
                };
            }
        }
        if self.bounds.len() == 1
            && other.bounds.len() == 1
            && let (
                Some((TemporalAnchor::ClauseAction, sb, TemporalAnchor::Event(sk))),
                Some((TemporalAnchor::ClauseAction, tb, TemporalAnchor::Event(_))),
            ) = (self.bounds.iter().next(), other.bounds.iter().next())
            && sb != tb
        {
            return TemporalComparison::BoundInverted { anchor: sk.clone() };
        }

        // Check ShiftedFromTo vs ReplacedWith / Excluded consistency.
        let check_shift_vs_excl = |a: &TemporalGraph, b: &TemporalGraph| -> bool {
            for rel in &a.edges {
                if rel.relation == TemporalOrder::ShiftedFromTo {
                    let new_anchor = &rel.later;
                    let old_anchor = &rel.earlier;
                    let excludes_new = b.edges.iter().any(|e| {
                        matches!(
                            e.relation,
                            TemporalOrder::ReplacedWith | TemporalOrder::Excluded
                        ) && &e.earlier == new_anchor
                    });
                    let excludes_old = b.edges.iter().any(|e| {
                        matches!(
                            e.relation,
                            TemporalOrder::ReplacedWith | TemporalOrder::Excluded
                        ) && &e.earlier == old_anchor
                    });
                    if excludes_new && !excludes_old {
                        return true;
                    }
                }
            }
            false
        };
        if check_shift_vs_excl(self, other) || check_shift_vs_excl(other, self) {
            return TemporalComparison::ShiftExcludedConflict;
        }

        // Check ReplacedWith / Excluded anchor equivalence per time-kind (including cross-paraphrase Excluded <-> ReplacedWith).
        let unique_excluded_in_kind = |graph: &TemporalGraph, kind: u8| -> Option<TemporalAnchor> {
            let set: BTreeSet<&TemporalAnchor> = graph
                .edges
                .iter()
                .filter(|e| {
                    matches!(
                        e.relation,
                        TemporalOrder::ReplacedWith | TemporalOrder::Excluded
                    ) && time_kind_tag(&e.earlier) == Some(kind)
                })
                .map(|e| &e.earlier)
                .collect();
            (set.len() == 1)
                .then(|| set.into_iter().next().cloned())
                .flatten()
        };
        for kind in 0u8..8u8 {
            if let (Some(se), Some(te)) = (
                unique_excluded_in_kind(self, kind),
                unique_excluded_in_kind(other, kind),
            ) && se != te
            {
                return TemporalComparison::ShiftExcludedConflict;
            }
        }

        // Check relative temporal shift direction (`earlier` vs `later`).
        if self.shift_directions.len() == 1
            && other.shift_directions.len() == 1
            && self.shift_directions != other.shift_directions
        {
            return TemporalComparison::ShiftDirectionReversed;
        }

        TemporalComparison::Compatible
    }

    fn unique_time_bounds(&self) -> BTreeMap<TemporalAnchor, TimeBoundKind> {
        let mut by_time: BTreeMap<TemporalAnchor, BTreeSet<TimeBoundKind>> = BTreeMap::new();
        for (_, kind, time) in &self.bounds {
            by_time.entry(time.clone()).or_default().insert(*kind);
        }
        by_time
            .into_iter()
            .filter_map(|(time, kinds)| {
                (kinds.len() == 1)
                    .then(|| kinds.into_iter().next().map(|k| (time, k)))
                    .flatten()
            })
            .collect()
    }

    fn unique_event_time_bounds(
        &self,
    ) -> BTreeMap<(TemporalAnchor, TemporalAnchor), TimeBoundKind> {
        let mut by_pair: BTreeMap<(TemporalAnchor, TemporalAnchor), BTreeSet<TimeBoundKind>> =
            BTreeMap::new();
        for (ev, kind, time) in &self.bounds {
            if *ev != TemporalAnchor::ClauseAction {
                by_pair
                    .entry((ev.clone(), time.clone()))
                    .or_default()
                    .insert(*kind);
            }
        }
        by_pair
            .into_iter()
            .filter_map(|(k, kinds)| {
                (kinds.len() == 1)
                    .then(|| kinds.into_iter().next().map(|kind| (k, kind)))
                    .flatten()
            })
            .collect()
    }
}

/// Outcome of comparing source and target temporal graphs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum TemporalComparison {
    Compatible,
    OrderReversed { earlier: String, later: String },
    EventTimeSwapped,
    BoundInverted { anchor: String },
    ShiftExcludedConflict,
    ShiftDirectionReversed,
}

impl TemporalComparison {
    pub fn mismatch_message(&self) -> Option<String> {
        match self {
            Self::Compatible => None,
            Self::OrderReversed { earlier, later } => Some(format!(
                "Check temporal order: sequence `{earlier}` -> `{later}` reversed between source and translation."
            )),
            Self::EventTimeSwapped => Some(
                "Check time bindings: scheduled event or phase times swapped between source and translation."
                    .into(),
            ),
            Self::BoundInverted { anchor } => Some(format!(
                "Check temporal boundary on `{anchor}`: before/after or start/end orientation flipped between source and translation."
            )),
            Self::ShiftExcludedConflict => Some(
                "Check schedule update: original vs updated time contradicts excluded time."
                    .into(),
            ),
            Self::ShiftDirectionReversed => Some(
                "Check temporal shift direction: earlier vs later schedule offset flipped between source and translation."
                    .into(),
            ),
        }
    }
}

/// Typological under-specification alert code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UnderSpecCode {
    ClusivityAmbiguous,
    EvidentialUnspecified,
    HonorificUnspecified,
}

impl UnderSpecCode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ClusivityAmbiguous => "CLUSIVITY_AMBIGUOUS",
            Self::EvidentialUnspecified => "EVIDENTIAL_UNSPECIFIED",
            Self::HonorificUnspecified => "HONORIFIC_UNSPECIFIED",
        }
    }
}

/// Non-blocking typological under-specification alert emitted when a source
/// proposition leaves obligatory target grammatical distinctions unresolved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnderSpecAlert {
    pub code: UnderSpecCode,
    pub severity: Severity,
    pub detail: String,
    pub message: String,
}

/// Typed propositional semantic frame extracted from a segment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SemanticFrame {
    pub locale: String,
    pub predicate: Option<String>,
    pub participants: Vec<Participant>,
    pub temporal_graph: TemporalGraph,
    pub polarity: Polarity,
    pub modality: Modality,
    pub evidentiality: Evidentiality,
    pub clusivity: Clusivity,
    pub honorific_register: HonorificRegister,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TemporalToken {
    pub anchor: TemporalAnchor,
    pub key: String,
    pub start: usize,
    pub end: usize,
}

/// Compare two text segments via extracted `TemporalGraph` frames.
pub fn compare_temporal_frames(
    src_plain: &str,
    tgt_plain: &str,
    src_locale: &str,
    tgt_locale: &str,
) -> Option<String> {
    let src_graph = extract_temporal_graph(src_plain, src_locale);
    let tgt_graph = extract_temporal_graph(tgt_plain, tgt_locale);
    src_graph.compare(&tgt_graph).mismatch_message()
}

/// Extract a full typed `SemanticFrame` from prose and locale metadata.
pub fn extract_semantic_frame(text: &str, locale: &str, formality: Option<&str>) -> SemanticFrame {
    let lang = primary_lang(locale);
    let modality = Modality::from(detect_modality_bucket(text, locale));
    let polarity = if is_restrictive_construction(text, lang) {
        Polarity::Restrictive
    } else if clause_has_negation(text, locale) {
        Polarity::Negative
    } else {
        Polarity::Positive
    };
    let temporal_graph = extract_temporal_graph(text, locale);
    let evidentiality = detect_evidentiality(text, lang);
    let clusivity = detect_clusivity(text, lang);
    let honorific_register = detect_honorific_register(text, lang, formality);

    let mut participants = Vec::new();
    let mut seen_parts = BTreeSet::new();
    for tok in extract_all_time_tokens(text, lang) {
        if seen_parts.insert(("time", tok.key.clone())) {
            participants.push(Participant {
                role: ParticipantRole::Time,
                canonical_id: tok.key,
                surface: text[tok.start..tok.end].to_string(),
                polarity,
            });
        }
    }
    let events = extract_schedule_event_tokens(text, lang);
    let predicate = events.first().map(|e| e.key.clone());
    for ev in events {
        if seen_parts.insert(("event", ev.key.clone())) {
            participants.push(Participant {
                role: ParticipantRole::Patient,
                canonical_id: ev.key,
                surface: text[ev.start..ev.end].to_string(),
                polarity,
            });
        }
    }

    SemanticFrame {
        locale: locale.to_string(),
        predicate,
        participants,
        temporal_graph,
        polarity,
        modality,
        evidentiality,
        clusivity,
        honorific_register,
    }
}

/// Detect deterministic, non-blocking typological under-specification alerts when
/// translating `src_text` (`src_locale`) into `tgt_locale` under `formality`.
pub fn analyze_underspecification(
    src_text: &str,
    src_locale: &str,
    tgt_locale: &str,
    formality: Option<&str>,
    check_clusivity: bool,
    check_evidential: bool,
    check_honorific: bool,
) -> Vec<UnderSpecAlert> {
    let src_lang = primary_lang(src_locale);
    let tgt_lang = primary_lang(tgt_locale);
    let mut alerts = Vec::new();
    let frame = extract_semantic_frame(src_text, src_locale, formality);

    // 1. Clusivity under-specification (`we` into id/ms/tl/qu/haw).
    if check_clusivity
        && matches!(tgt_lang, "id" | "ms" | "tl" | "qu" | "haw")
        && !matches!(src_lang, "id" | "ms" | "tl" | "qu" | "haw")
        && frame.clusivity == Clusivity::AmbiguousFirstPlural
    {
        let pair_hint = match tgt_lang {
            "id" | "ms" => "kita (inclusive) vs kami (exclusive)",
            "tl" => "tayo (inclusive) vs kami (exclusive)",
            "qu" => "ñoqanchis (inclusive) vs ñoqayku (exclusive)",
            "haw" => "kākou (inclusive) vs mākou (exclusive)",
            _ => "inclusive vs exclusive first-person plural",
        };
        alerts.push(UnderSpecAlert {
            code: UnderSpecCode::ClusivityAmbiguous,
            severity: Severity::Info,
            detail: format!("src={src_lang} tgt={tgt_lang} options={pair_hint}"),
            message: format!(
                "Source first-person plural ('we/us/our') is clusivity-ambiguous for target '{tgt_lang}' ({pair_hint})."
            ),
        });
    }

    // 2. Evidentiality under-specification (past assertions into tr/qu without source evidential cue).
    if check_evidential
        && matches!(tgt_lang, "tr" | "qu")
        && is_european_non_evidential_lang(src_lang)
        && frame.evidentiality == Evidentiality::Unspecified
        && contains_past_assertion(src_text, src_lang)
    {
        let pair_hint = match tgt_lang {
            "tr" => "direct witnessed (-DI) vs indirect/reported (-mIş)",
            "qu" => "direct (-mi/-rqa) vs reportative (-si/-sqa)",
            _ => "witnessed vs reported evidential",
        };
        alerts.push(UnderSpecAlert {
            code: UnderSpecCode::EvidentialUnspecified,
            severity: Severity::Info,
            detail: format!("src={src_lang} tgt={tgt_lang} options={pair_hint}"),
            message: format!(
                "Source past assertion has no explicit evidential marker for target '{tgt_lang}' ({pair_hint})."
            ),
        });
    }

    // 3. Honorific / T-V register under-specification (2nd-person address with default formality into ja/ko/de/fr).
    if check_honorific
        && matches!(tgt_lang, "ja" | "ko" | "de" | "fr")
        && frame.honorific_register == HonorificRegister::UnspecifiedDefault
    {
        let pair_hint = match tgt_lang {
            "ja" => "plain (da/kimi) vs polite (-masu/-desu) vs honorific (keigo)",
            "ko" => "plain (banmal) vs polite (-yo) vs formal (-seumnida)",
            "de" => "informal (du/ihr) vs formal (Sie)",
            "fr" => "informal (tu) vs formal (vous)",
            _ => "informal vs formal address",
        };
        alerts.push(UnderSpecAlert {
            code: UnderSpecCode::HonorificUnspecified,
            severity: Severity::Info,
            detail: format!("src={src_lang} tgt={tgt_lang} formality=default options={pair_hint}"),
            message: format!(
                "Second-person address has default formality for '{tgt_lang}' ({pair_hint}); specify formality if a specific register is required."
            ),
        });
    }

    alerts
}

fn is_european_non_evidential_lang(lang: &str) -> bool {
    matches!(
        lang,
        "en" | "de"
            | "fr"
            | "es"
            | "it"
            | "pt"
            | "nl"
            | "sv"
            | "da"
            | "no"
            | "nb"
            | "pl"
            | "cs"
            | "sk"
            | "sl"
            | "hr"
            | "ro"
            | "hu"
            | "fi"
            | "el"
    )
}

fn is_restrictive_construction(text: &str, lang: &str) -> bool {
    let lower = text.to_lowercase();
    let words: Vec<&str> = lower.unicode_words().collect();
    match lang {
        "en" => words
            .iter()
            .any(|&w| matches!(w, "only" | "solely" | "merely")),
        "de" => words
            .iter()
            .any(|&w| matches!(w, "nur" | "lediglich" | "bloß")),
        "fr" => {
            words
                .iter()
                .any(|&w| matches!(w, "seulement" | "uniquement"))
                || (words.iter().any(|&w| matches!(w, "ne" | "n"))
                    && words.iter().any(|&w| matches!(w, "que" | "qu")))
        }
        "es" => {
            words
                .iter()
                .any(|&w| matches!(w, "solo" | "sólo" | "solamente"))
                || lower.contains("más que")
        }
        "it" => words
            .iter()
            .any(|&w| matches!(w, "solo" | "soltanto" | "solamente")),
        "pt" => words
            .iter()
            .any(|&w| matches!(w, "só" | "apenas" | "somente")),
        "nl" => words
            .iter()
            .any(|&w| matches!(w, "maar" | "slechts" | "alleen")),
        "ja" => text.contains("だけ") || text.contains("しか"),
        _ => false,
    }
}

fn detect_clusivity(text: &str, lang: &str) -> Clusivity {
    let lower = text.to_lowercase();
    let inclusive_cues = [
        "you and i",
        "you and me",
        "both of us",
        "all of us",
        "together with you",
        "including you",
        "du und ich",
        "wir beide",
        "toi et moi",
        "vous et moi",
        "tú y yo",
        "usted y yo",
        "tu ed io",
        "você e eu",
        "jij en ik",
        "u en ik",
    ];
    if inclusive_cues.iter().any(|c| lower.contains(c)) {
        return Clusivity::Inclusive;
    }

    let exclusive_cues = [
        "without you",
        "excluding you",
        "not you",
        "not including you",
        "just the two of us",
        "ohne dich",
        "ohne sie",
        "sans vous",
        "sans toi",
        "sin ti",
        "sin usted",
        "senza di te",
        "sem você",
        "zonder jou",
        "zonder u",
    ];
    if exclusive_cues.iter().any(|c| lower.contains(c)) {
        return Clusivity::Exclusive;
    }

    let words: Vec<&str> = lower.unicode_words().collect();
    let has_1pl = match lang {
        "en" => words.iter().any(|&w| {
            matches!(
                w,
                "we" | "we're"
                    | "we’re"
                    | "we've"
                    | "we’ve"
                    | "we'll"
                    | "we’ll"
                    | "we'd"
                    | "we’d"
                    | "us"
                    | "our"
                    | "ours"
                    | "ourselves"
            )
        }),
        "de" => words.iter().any(|&w| {
            matches!(
                w,
                "wir" | "uns" | "unser" | "unsere" | "unserem" | "unseren" | "unserer" | "unseres"
            )
        }),
        "fr" => words.iter().any(|&w| matches!(w, "nous" | "notre" | "nos")),
        "es" => words.iter().any(|&w| {
            matches!(
                w,
                "nosotros" | "nosotras" | "nos" | "nuestro" | "nuestra" | "nuestros" | "nuestras"
            )
        }),
        "it" => words
            .iter()
            .any(|&w| matches!(w, "noi" | "ci" | "nostro" | "nostra" | "nostri" | "nostre")),
        "pt" => words
            .iter()
            .any(|&w| matches!(w, "nós" | "nos" | "nosso" | "nossa" | "nossos" | "nossas")),
        "nl" => words
            .iter()
            .any(|&w| matches!(w, "wij" | "we" | "ons" | "onze")),
        _ => false,
    };

    if has_1pl {
        Clusivity::AmbiguousFirstPlural
    } else {
        Clusivity::NotApplicable
    }
}

fn detect_evidentiality(text: &str, lang: &str) -> Evidentiality {
    let lower = text.to_lowercase();
    let words: Vec<&str> = lower.unicode_words().collect();

    let indirect_phrases = [
        "reportedly",
        "allegedly",
        "supposedly",
        "according to",
        "they say",
        "it is said",
        "sources say",
        "rumor has it",
        "rumour has it",
        "i heard",
        "we heard",
        "heard that",
        "told me",
        "angeblich",
        "berichten zufolge",
        "paraît-il",
        "à ce qu'on dit",
        "al parecer",
        "presuntamente",
        "supuestamente",
        "a quanto pare",
        "si dice che",
        "segundo consta",
        "naar verluidt",
    ];
    let indirect_words = [
        "reportedly",
        "allegedly",
        "supposedly",
        "angeblich",
        "laut",
        "selon",
        "según",
        "secondo",
        "segundo",
        "volgens",
    ];
    if indirect_phrases.iter().any(|p| lower.contains(p))
        || words.iter().any(|w| indirect_words.contains(w))
    {
        return Evidentiality::IndirectReported;
    }

    let direct_phrases = [
        "i saw",
        "we saw",
        "i witnessed",
        "we witnessed",
        "personally saw",
        "firsthand",
        "first-hand",
        "with my own eyes",
        "saw it happen",
        "observed directly",
        "ich sah",
        "mit eigenen augen",
        "j'ai vu",
        "de mes propres yeux",
        "vi personalmente",
        "ho visto",
        "eu vi",
        "ik zag",
    ];
    if direct_phrases.iter().any(|p| lower.contains(p)) {
        return Evidentiality::DirectWitnessed;
    }

    let inferential_phrases = [
        "evidently",
        "presumably",
        "must have",
        "it seems",
        "seems to have",
        "looks like",
        "apparently",
        "offenbar",
        "offensichtlich",
        "muss wohl",
        "apparemment",
        "manifestement",
        "evidentemente",
        "aparentemente",
        "probabilmente",
        "blijkbaar",
    ];
    if inferential_phrases.iter().any(|p| lower.contains(p))
        || (lang == "de" && lower.contains("wohl"))
    {
        return Evidentiality::Inferential;
    }

    Evidentiality::Unspecified
}

fn contains_past_assertion(text: &str, lang: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.ends_with('?') || trimmed.ends_with('？') {
        return false;
    }
    let lower = trimmed.to_lowercase();
    let words: Vec<&str> = lower.unicode_words().collect();

    match lang {
        "en" => {
            const EN_PAST_AUX_OR_IRREG: &[&str] = &[
                "was",
                "were",
                "did",
                "didn't",
                "didn’t",
                "had",
                "hadn't",
                "hadn’t",
                "went",
                "came",
                "saw",
                "heard",
                "took",
                "gave",
                "made",
                "said",
                "told",
                "found",
                "left",
                "sent",
                "paid",
                "met",
                "wrote",
                "spoke",
                "broke",
                "brought",
                "bought",
                "caught",
                "chose",
                "drank",
                "drove",
                "ate",
                "fell",
                "felt",
                "flew",
                "forgot",
                "got",
                "grew",
                "held",
                "kept",
                "knew",
                "lost",
                "ran",
                "sat",
                "slept",
                "sold",
                "spent",
                "stood",
                "taught",
                "thought",
                "understood",
                "woke",
                "won",
                "wore",
                "began",
                "led",
                "fed",
                "fled",
                "bred",
                "spent",
                "built",
            ];
            if words.iter().any(|w| EN_PAST_AUX_OR_IRREG.contains(w)) {
                return true;
            }
            const EN_NON_PAST_ED: &[&str] = &[
                "hundred", "red", "bed", "shed", "sled", "wed", "need", "seed", "feed", "speed",
                "bleed", "breed", "deed", "reed", "weed", "steed", "greed", "creed", "indeed",
                "proceed", "succeed", "exceed", "wicked", "naked", "sacred", "beloved", "aged",
                "ragged", "rugged", "crooked", "blessed", "alleged", "supposed", "united", "fixed",
                "closed",
            ];
            let has_regular_ed = words.iter().any(|&w| {
                w.len() >= 4
                    && w.ends_with("ed")
                    && !EN_NON_PAST_ED.contains(&w)
                    && w.chars().all(|c| c.is_ascii_alphabetic())
            });
            let has_past_adverb = words
                .iter()
                .any(|&w| matches!(w, "yesterday" | "ago" | "previously" | "formerly"))
                || lower.contains("last night")
                || lower.contains("last week")
                || lower.contains("last month")
                || lower.contains("last year");
            has_regular_ed || has_past_adverb
        }
        "de" => {
            words.iter().any(|&w| {
                matches!(
                    w,
                    "war"
                        | "waren"
                        | "wurde"
                        | "wurden"
                        | "hatte"
                        | "hatten"
                        | "ging"
                        | "kam"
                        | "sah"
                        | "sagte"
                        | "gab"
                        | "nahm"
                        | "fuhr"
                        | "blieb"
                        | "gestern"
                ) || (w.len() >= 6
                    && w.starts_with("ge")
                    && (w.ends_with('t') || w.ends_with("en")))
            }) && !words.iter().any(|&w| matches!(w, "wird" | "werden"))
        }
        "fr" => {
            words.iter().any(|&w| {
                matches!(
                    w,
                    "était" | "étaient" | "fut" | "furent" | "avait" | "avaient" | "hier"
                )
            }) || lower.contains("a été")
                || lower.contains("ont été")
        }
        "es" => {
            words.iter().any(|&w| {
                matches!(
                    w,
                    "fue"
                        | "fueron"
                        | "era"
                        | "eran"
                        | "estuvo"
                        | "estuvieron"
                        | "tuvo"
                        | "tuvieron"
                        | "hizo"
                        | "dijo"
                        | "vio"
                        | "llegó"
                        | "salió"
                        | "firmó"
                        | "pagó"
                        | "ayer"
                )
            }) || words.windows(2).any(|win| {
                matches!(win[0], "ha" | "han")
                    && (win[1].ends_with("ado") || win[1].ends_with("ido"))
            })
        }
        "it" => {
            words.iter().any(|&w| {
                matches!(
                    w,
                    "era"
                        | "erano"
                        | "fu"
                        | "furono"
                        | "aveva"
                        | "avevano"
                        | "disse"
                        | "fece"
                        | "vide"
                        | "ieri"
                )
            }) || words.windows(2).any(|win| {
                matches!(win[0], "è" | "ha" | "hanno" | "sono")
                    && (win[1].ends_with("ato")
                        || win[1].ends_with("ito")
                        || win[1].ends_with("uto"))
            })
        }
        "pt" => words.iter().any(|&w| {
            matches!(
                w,
                "foi"
                    | "foram"
                    | "era"
                    | "eram"
                    | "esteve"
                    | "estiveram"
                    | "teve"
                    | "fez"
                    | "disse"
                    | "viu"
                    | "ontem"
                    | "chegou"
                    | "saiu"
                    | "pagou"
                    | "assinou"
            )
        }),
        "nl" => {
            words.iter().any(|&w| {
                matches!(
                    w,
                    "was" | "waren" | "werd" | "werden" | "had" | "hadden" | "gisteren"
                )
            }) || words.windows(2).any(|win| {
                matches!(win[0], "heeft" | "hebben" | "is" | "zijn") && win[1].starts_with("ge")
            })
        }
        _ => false,
    }
}

fn detect_honorific_register(text: &str, lang: &str, formality: Option<&str>) -> HonorificRegister {
    let norm_formality = formality.unwrap_or("default").trim().to_ascii_lowercase();
    match norm_formality.as_str() {
        "formal" => return HonorificRegister::FormalHonorific,
        "polite" => return HonorificRegister::PoliteNeutral,
        "informal" => return HonorificRegister::PlainInformal,
        _ => {}
    }
    if has_second_person_address(text, lang) {
        HonorificRegister::UnspecifiedDefault
    } else {
        HonorificRegister::NotApplicable
    }
}

fn has_second_person_address(text: &str, lang: &str) -> bool {
    let lower = text.to_lowercase();
    let words: Vec<&str> = lower.unicode_words().collect();
    match lang {
        "en" => {
            let has_pronoun = words.iter().any(|&w| {
                matches!(
                    w,
                    "you"
                        | "your"
                        | "yours"
                        | "yourself"
                        | "yourselves"
                        | "you're"
                        | "you’re"
                        | "you've"
                        | "you’ve"
                        | "you'll"
                        | "you’ll"
                        | "you'd"
                        | "you’d"
                )
            });
            let starts_please = words.first().copied() == Some("please");
            has_pronoun || starts_please
        }
        "de" => {
            words.iter().any(|&w| {
                matches!(
                    w,
                    "du" | "dich"
                        | "dir"
                        | "dein"
                        | "deine"
                        | "deinen"
                        | "deinem"
                        | "deiner"
                        | "ihr"
                        | "euch"
                        | "euer"
                        | "ihnen"
                )
            }) || text
                .unicode_words()
                .any(|w| matches!(w, "Sie" | "Ihr" | "Ihre" | "Ihren" | "Ihrem" | "Ihrer"))
        }
        "fr" => words.iter().any(|&w| {
            matches!(
                w,
                "tu" | "te" | "toi" | "ton" | "ta" | "tes" | "vous" | "votre" | "vos"
            )
        }),
        "es" => words.iter().any(|&w| {
            matches!(
                w,
                "tú" | "tu" | "te" | "ti" | "vos" | "usted" | "ustedes" | "vosotros" | "vosotras"
            )
        }),
        "it" => words.iter().any(|&w| {
            matches!(
                w,
                "tu" | "te" | "ti" | "tuo" | "tua" | "voi" | "vostro" | "vostra"
            )
        }),
        "pt" => words
            .iter()
            .any(|&w| matches!(w, "tu" | "te" | "ti" | "você" | "vocês" | "vosso" | "vossa")),
        "nl" => words
            .iter()
            .any(|&w| matches!(w, "jij" | "je" | "jou" | "jouw" | "jullie" | "u" | "uw")),
        _ => false,
    }
}

/// Extract a directional `TemporalGraph` from a segment in `locale`.
pub fn extract_temporal_graph(text: &str, locale: &str) -> TemporalGraph {
    let lang = primary_lang(locale);
    let mut graph = TemporalGraph::new();
    let sents = split_sentences_with_offsets(text);
    let cross_sentence = sents.len() <= 3;

    for (sent_start, sent) in sents {
        let _ = sent_start;
        extract_sentence_temporal_graph(sent, lang, locale, &mut graph, !cross_sentence);
    }
    if cross_sentence {
        extract_clause_and_local_attachments(text, lang, &mut graph);
    }

    // Extract replacement & negation exclusions across clocks, weekdays, month-days, months, and relative/duration anchors.
    let clocks = extract_clock_tokens_in_lang(text, Some(lang));
    let days = extract_weekday_tokens(text);
    let dates = extract_month_day_tokens(text, lang);
    let months: Vec<TemporalToken> = extract_month_tokens(text)
        .into_iter()
        .filter(|m| !dates.iter().any(|d| m.start < d.end && m.end > d.start))
        .collect();
    let tods = extract_time_of_day_tokens(text, lang);
    let rels = extract_relative_day_tokens(text, lang);
    let years = extract_year_tokens(text, lang);
    let durs = extract_duration_tokens(text, lang);
    for toks in [&clocks, &days, &dates, &months, &tods, &rels, &years, &durs] {
        if let Some(tok) = find_replaced_temporal_token(text, toks, lang) {
            graph.add_relation(tok.clone(), tok, TemporalOrder::ReplacedWith);
        }
        if let Some(tok) = find_negated_temporal_token(text, toks, lang) {
            graph.add_relation(tok.clone(), tok, TemporalOrder::Excluded);
        } else if let Some(tok) = find_contrastive_clause_negated_token(text, toks, lang, locale) {
            graph.add_relation(tok.clone(), tok, TemporalOrder::Excluded);
        }
    }

    graph
}

fn time_kind_tag(anchor: &TemporalAnchor) -> Option<u8> {
    match anchor {
        TemporalAnchor::Clock(_) => Some(0),
        TemporalAnchor::Weekday(_) => Some(1),
        TemporalAnchor::MonthDay(_) => Some(2),
        TemporalAnchor::Month(_) => Some(3),
        TemporalAnchor::RelativeDay(_) => Some(4),
        TemporalAnchor::TimeOfDay(_) => Some(5),
        TemporalAnchor::Year(_) => Some(6),
        TemporalAnchor::Duration(_) => Some(7),
        TemporalAnchor::Event(_)
        | TemporalAnchor::Phase(_)
        | TemporalAnchor::Revision(_)
        | TemporalAnchor::ClauseAction => None,
    }
}

fn is_venue_or_vehicle_event(key: &str) -> bool {
    matches!(
        key,
        "ev:train"
            | "ev:flight"
            | "ev:bus"
            | "ev:ferry"
            | "ev:tram"
            | "ev:clinic"
            | "ev:office"
            | "ev:library"
            | "ev:museum"
            | "ev:pharmacy"
            | "ev:gate"
            | "ev:counter"
            | "ev:shop"
            | "ev:bank"
            | "ev:hotel"
            | "ev:restaurant"
            | "ev:hospital"
            | "ev:school"
            | "ev:station"
            | "ev:airport"
            | "ev:harbor"
            | "ev:market"
            | "ev:gym"
            | "ev:pool"
            | "ev:hall"
            | "ev:room"
            | "ev:lobby"
            | "ev:cafe"
            | "ev:bakery"
            | "ev:gallery"
            | "ev:theater"
            | "ev:warehouse"
            | "ev:report"
            | "ev:invoice"
            | "ev:contract"
            | "ev:form"
            | "ev:order"
            | "ev:ticket"
            | "ev:summary"
            | "ev:deposit"
            | "ev:email"
            | "ev:shipment"
    )
}

fn is_sentence_period(text: &str, byte_pos: usize, prev: Option<char>, next: Option<char>) -> bool {
    if next.is_some_and(|n| n.is_ascii_digit()) {
        return false;
    }
    let before = &text[..byte_pos];
    let after = &text[byte_pos..];
    let before_low = before.to_ascii_lowercase();
    if before_low.ends_with("kl")
        || before_low.ends_with("a.m")
        || before_low.ends_with("p.m")
        || after.to_ascii_lowercase().starts_with(".m.")
    {
        return false;
    }
    if prev.is_some_and(|p| p.is_ascii_digit()) {
        let prev_tok = before
            .rsplit(char::is_whitespace)
            .next()
            .unwrap_or_default();
        if !prev_tok.contains(':') && prev_tok.len() <= 2 {
            let next_word = text[byte_pos + 1..]
                .split_whitespace()
                .next()
                .unwrap_or_default()
                .trim_end_matches(|c: char| !c.is_alphabetic());
            if next_word.is_empty() {
                return true;
            }
            if month_canonical(next_word).is_some()
                || next_word.chars().next().is_some_and(char::is_lowercase)
            {
                return false;
            }
            let prev_ctx = before[..before.len().saturating_sub(prev_tok.len())]
                .trim_end()
                .rsplit(char::is_whitespace)
                .next()
                .unwrap_or_default()
                .to_lowercase();
            if matches!(
                prev_ctx.as_str(),
                "der" | "die" | "das" | "dem" | "den" | "des" | "am" | "im" | "vom" | "zum" | "ab"
            ) {
                return false;
            }
        }
    }
    true
}

fn split_sentences_with_offsets(text: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut start = 0usize;
    for idx in 0..chars.len() {
        let (byte_pos, ch) = chars[idx];
        let prev = idx.checked_sub(1).map(|p| chars[p].1);
        let next = chars.get(idx + 1).map(|n| n.1);
        let is_sentence_break = matches!(ch, ';' | '；' | '!' | '！' | '?' | '？' | '\n' | '。')
            || (ch == '.' && is_sentence_period(text, byte_pos, prev, next));
        if is_sentence_break {
            let slice = text[start..byte_pos].trim();
            if !slice.is_empty() {
                out.push((start, slice));
            }
            start = byte_pos + ch.len_utf8();
        }
    }
    let tail = text[start..].trim();
    if !tail.is_empty() {
        out.push((start, tail));
    }
    out
}

fn extract_sentence_temporal_graph(
    sent: &str,
    lang: &str,
    locale: &str,
    graph: &mut TemporalGraph,
    attach_local_clauses: bool,
) {
    let clocks = extract_clock_tokens_in_lang(sent, Some(lang));
    let days = extract_weekday_tokens(sent);
    let dates = extract_month_day_tokens(sent, lang);
    let months = extract_month_tokens(sent);
    let tods = extract_time_of_day_tokens(sent, lang);
    let rels = extract_relative_day_tokens(sent, lang);
    let years = extract_year_tokens(sent, lang);
    let durs = extract_duration_tokens(sent, lang);

    // 1. Directional ranges & shifts within homogeneous token sequences.
    for toks in [&clocks, &days, &dates, &months, &tods, &rels, &years, &durs] {
        extract_directional_ranges_and_shifts(sent, lang, toks, graph);
    }

    // 2. Relative shift direction (`earlier` vs `later`).
    extract_shift_directions(sent, lang, locale, graph);

    // 3. Explicit subordination / prepositional ordering (`before` / `after` / `until` / `since`).
    extract_order_subordination_and_bounds(sent, lang, locale, graph);

    // 4. Revision order across clauses (`original` vs `updated`) and phase/event-to-time bindings.
    if attach_local_clauses {
        extract_clause_and_local_attachments(sent, lang, graph);
    }
}

fn is_shift_predicate(text: &str, lang: &str) -> bool {
    if lang == "ja" {
        return [
            "変更",
            "延期",
            "延長",
            "短縮",
            "移動",
            "前倒し",
            "繰り上げ",
            "繰り下げ",
            "繰上",
            "繰下",
            "後ろ倒し",
            "後ろに",
            "ずらし",
            "ずれ",
            "改定",
            "見直",
            "更新",
            "早まり",
            "早め",
            "遅れ",
            "移り",
            "移し",
            "変わり",
            "変え",
            "差し替え",
            "振替",
            "振り替",
        ]
        .iter()
        .any(|p| text.contains(p));
    }
    let lower = text.to_lowercase();
    let words: Vec<&str> = lower.unicode_words().collect();
    let preds: &[&str] = match lang {
        "en" => &[
            "move",
            "moves",
            "moved",
            "moving",
            "shift",
            "shifts",
            "shifted",
            "shifting",
            "reschedule",
            "reschedules",
            "rescheduled",
            "rescheduling",
            "postpone",
            "postpones",
            "postponed",
            "postponing",
            "delay",
            "delays",
            "delayed",
            "push",
            "pushes",
            "pushed",
            "pushing",
            "advance",
            "advances",
            "advanced",
            "change",
            "changes",
            "changed",
            "changing",
            "update",
            "updates",
            "updated",
            "updating",
            "extend",
            "extends",
            "extended",
            "shorten",
            "shortened",
            "defer",
            "defers",
            "deferred",
            "bring",
            "brought",
            "switched",
            "switch",
            "rebooked",
            "reset",
        ],
        "de" => &[
            "verschoben",
            "verschieben",
            "verschiebt",
            "verschob",
            "verlegt",
            "verlegen",
            "verlegte",
            "vorverlegt",
            "vorverlegen",
            "zurückverlegt",
            "aufgeschoben",
            "vertagt",
            "verspätet",
            "verzögert",
            "geändert",
            "ändern",
            "ändert",
            "änderte",
            "vorgezogen",
            "vorziehen",
            "verlängert",
            "verlängern",
            "verkürzt",
            "umgebucht",
            "umbuchen",
            "umgelegt",
            "umlegen",
            "angepasst",
            "anpassen",
            "aktualisiert",
        ],
        "fr" => &[
            "reporté",
            "reportée",
            "reporter",
            "reporte",
            "décalé",
            "décalée",
            "décaler",
            "décale",
            "avancé",
            "avancée",
            "avancer",
            "avance",
            "repoussé",
            "repoussée",
            "repousse",
            "retardé",
            "retardée",
            "retarde",
            "modifié",
            "modifiée",
            "modifie",
            "prolongé",
            "prolongée",
            "prolonge",
            "déplacé",
            "déplacée",
            "déplace",
            "passé",
            "passée",
            "passe",
            "changé",
            "changée",
            "change",
            "remis",
            "remise",
            "ajourné",
            "ajournée",
            "reprogrammé",
            "reprogrammée",
        ],
        "es" => &[
            "trasladado",
            "trasladada",
            "trasladó",
            "traslada",
            "pospuesto",
            "pospuesta",
            "pospuso",
            "pospone",
            "adelantado",
            "adelantada",
            "adelantó",
            "adelanta",
            "retrasado",
            "retrasada",
            "retrasó",
            "retrasa",
            "cambiado",
            "cambiada",
            "cambió",
            "cambia",
            "aplazado",
            "aplazada",
            "aplazó",
            "aplaza",
            "reprogramado",
            "reprogramada",
            "reprogramó",
            "reprograma",
            "pasado",
            "pasada",
            "pasó",
            "movido",
            "movida",
            "movió",
            "mueve",
            "mudado",
            "muda",
            "extendido",
            "extendió",
            "prorrogó",
            "actualizado",
            "actualizada",
            "modificado",
            "modificada",
        ],
        "it" => &[
            "spostato",
            "spostata",
            "spostare",
            "spostò",
            "sposta",
            "rimandato",
            "rimandata",
            "rimandò",
            "rimanda",
            "posticipato",
            "posticipata",
            "posticipò",
            "posticipa",
            "anticipato",
            "anticipata",
            "anticipò",
            "anticipa",
            "cambiato",
            "cambiata",
            "cambiò",
            "cambia",
            "rinviato",
            "rinviata",
            "rinviò",
            "rinvia",
            "prorogato",
            "prorogata",
            "proroga",
            "passato",
            "passata",
            "passò",
            "esteso",
            "estesa",
            "riprogrammato",
            "riprogrammata",
            "aggiornato",
            "aggiornata",
            "modificato",
            "modificata",
        ],
        "pt" => &[
            "adiado",
            "adiada",
            "adiar",
            "adiou",
            "adia",
            "transferido",
            "transferida",
            "transferiu",
            "transfere",
            "antecipado",
            "antecipada",
            "antecipou",
            "antecipa",
            "alterado",
            "alterada",
            "alterou",
            "altera",
            "remarcado",
            "remarcada",
            "remarcou",
            "remarca",
            "reagendado",
            "reagendada",
            "reagenda",
            "mudado",
            "mudada",
            "mudou",
            "muda",
            "atrasado",
            "atrasada",
            "atrasou",
            "atrasa",
            "passou",
            "estendido",
            "estendida",
            "prorrogado",
            "prorrogou",
            "atualizado",
            "atualizada",
            "modificado",
            "modificada",
        ],
        "nl" => &[
            "verplaatst",
            "verplaatsen",
            "verplaatste",
            "verplaatsten",
            "verzet",
            "verzetten",
            "verzette",
            "uitgesteld",
            "uitstellen",
            "uitstelt",
            "vervroegd",
            "vervroegen",
            "vervroegt",
            "gewijzigd",
            "wijzigen",
            "wijzigt",
            "verlengd",
            "verschoven",
            "verschoof",
            "verschuift",
            "aangepast",
            "herpland",
            "omgezet",
        ],
        _ => &[],
    };
    words.iter().any(|w| preds.contains(w))
}

fn is_origin_prep(w: &str, lang: &str) -> bool {
    match lang {
        "en" => matches!(w, "from" | "since"),
        "de" => matches!(w, "von" | "vom" | "ab"),
        "fr" => matches!(w, "de" | "du" | "des" | "dès" | "depuis"),
        "es" => matches!(w, "de" | "desde" | "del"),
        "it" => matches!(
            w,
            "da" | "dal" | "dalla" | "dalle" | "dallo" | "dall" | "dai" | "dagli"
        ),
        "pt" => matches!(w, "de" | "das" | "do" | "da" | "dos" | "desde"),
        "nl" => matches!(w, "van" | "vanaf" | "vanuit"),
        _ => false,
    }
}

fn is_goal_prep(w: &str, lang: &str) -> bool {
    match lang {
        "en" => matches!(w, "to" | "until" | "till" | "through" | "thru" | "into"),
        "de" => matches!(w, "bis" | "auf" | "zu" | "zum" | "zur"),
        "fr" => matches!(
            w,
            "à" | "a"
                | "au"
                | "aux"
                | "jusqu'à"
                | "jusqu’à"
                | "jusqu'au"
                | "jusqu’au"
                | "jusqu'en"
                | "jusqu’en"
                | "pour"
        ),
        "es" => matches!(w, "a" | "al" | "hasta" | "para"),
        "it" => matches!(
            w,
            "a" | "ad" | "al" | "alle" | "all" | "alla" | "allo" | "ai" | "agli" | "fino" | "per"
        ),
        "pt" => matches!(w, "a" | "ao" | "à" | "aos" | "às" | "as" | "até" | "para"),
        "nl" => matches!(w, "tot" | "naar" | "op"),
        _ => false,
    }
}

fn preceding_word_across_weekday(text: &str, byte_offset: usize) -> Option<String> {
    let direct = preceding_word_skippable(text, byte_offset)?;
    if weekday_canonical(&direct).is_some() {
        let prefix = &text[..byte_offset];
        if let Some(pos) = prefix.to_lowercase().rfind(&direct) {
            return preceding_word_skippable(text, pos);
        }
    }
    Some(direct)
}

fn extract_directional_ranges_and_shifts(
    sent: &str,
    lang: &str,
    tokens: &[TemporalToken],
    graph: &mut TemporalGraph,
) {
    if tokens.len() < 2 {
        return;
    }
    let has_shift = is_shift_predicate(sent, lang);
    for pair in tokens.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        if a.key == b.key {
            continue;
        }
        let between_raw = &sent[a.end..b.start];
        if between_raw.contains(['.', '!', '?', ';', '\n']) {
            continue;
        }
        let between_trim = between_raw.trim().to_lowercase();
        let after_b = sent[b.end..].trim_start();

        let is_bare_dash = matches!(
            between_trim.as_str(),
            "-" | "–"
                | "—"
                | "->"
                | "〜"
                | "～"
                | "to"
                | "bis"
                | "until"
                | "till"
                | "through"
                | "thru"
                | "au"
                | "al"
                | "ao"
                | "até"
                | "hasta"
                | "tot"
                | "tot en met"
        );
        if is_bare_dash {
            graph.add_relation(
                a.anchor.clone(),
                b.anchor.clone(),
                TemporalOrder::ShiftedFromTo,
            );
            continue;
        }

        if lang == "ja" {
            let after_trim = after_b.trim_start_matches('頃').trim_start_matches('に');
            if !has_choice_verb(between_raw, "ja")
                && !has_choice_verb(after_b, "ja")
                && (between_raw.trim() == "と" || between_raw.contains("から"))
                && after_b.starts_with("の間")
            {
                graph.add_relation(
                    a.anchor.clone(),
                    b.anchor.clone(),
                    TemporalOrder::ShiftedFromTo,
                );
                continue;
            }
            // Fronted goal in Japanese (`11:00に09:00から変更されました`).
            if has_shift
                && (between_raw.contains('に') || between_raw.contains('へ'))
                && !between_raw.contains("から")
                && after_b.starts_with("から")
            {
                graph.add_relation(
                    b.anchor.clone(),
                    a.anchor.clone(),
                    TemporalOrder::ShiftedFromTo,
                );
                continue;
            }
            let ja_range = between_raw.contains("から")
                && (after_trim.starts_with("まで")
                    || after_b.starts_with("へ")
                    || after_b.starts_with("に")
                    || between_raw.contains("〜")
                    || has_shift);
            let ja_shift = has_shift
                && (between_raw.contains("の")
                    || between_raw.contains("から")
                    || between_raw.contains("が"))
                && (after_b.starts_with("に")
                    || after_b.starts_with("へ")
                    || after_b.starts_with("まで"));
            if ja_range || ja_shift {
                graph.add_relation(
                    a.anchor.clone(),
                    b.anchor.clone(),
                    TemporalOrder::ShiftedFromTo,
                );
            }
            continue;
        }

        let prev_a = preceding_word_across_weekday(sent, a.start).unwrap_or_default();
        let prev_b = preceding_word_across_weekday(sent, b.start).unwrap_or_default();
        let between_spans_clause = between_raw.contains(',')
            || (between_trim != "tot en met"
                && between_trim.unicode_words().any(|w| {
                    matches!(
                        w,
                        "and"
                            | "or"
                            | "but"
                            | "while"
                            | "whereas"
                            | "und"
                            | "oder"
                            | "aber"
                            | "sondern"
                            | "et"
                            | "ou"
                            | "mais"
                            | "y"
                            | "o"
                            | "pero"
                            | "e"
                            | "ma"
                            | "mas"
                            | "en"
                            | "of"
                            | "maar"
                    )
                }));

        // Check fronted goal before origin: "moved to 11:00 from 09:00".
        if !between_spans_clause && is_goal_prep(&prev_a, lang) && is_origin_prep(&prev_b, lang) {
            graph.add_relation(
                b.anchor.clone(),
                a.anchor.clone(),
                TemporalOrder::ShiftedFromTo,
            );
            continue;
        }

        let between_has_goal = !between_spans_clause
            && between_trim
                .unicode_words()
                .any(|w| is_goal_prep(&w.to_lowercase(), lang));
        if is_origin_prep(&prev_a, lang) && between_has_goal {
            graph.add_relation(
                a.anchor.clone(),
                b.anchor.clone(),
                TemporalOrder::ShiftedFromTo,
            );
            continue;
        }

        // Handle shifted meetings/deadlines where the old time lacks `from`:
        // e.g. "The 09:30 meeting was moved to 11:00", "La réunion prévue pour 09:30 a été déplacée à 11:00".
        let prev_scheduled = is_scheduled_marker_before(sent, a.start, lang);
        if has_shift
            && !between_spans_clause
            && is_goal_prep(&prev_b, lang)
            && (!is_goal_prep(&prev_a, lang) || prev_scheduled)
        {
            graph.add_relation(
                a.anchor.clone(),
                b.anchor.clone(),
                TemporalOrder::ShiftedFromTo,
            );
            continue;
        }

        // Handle temporal interval `between T1 and T2` (excluding disjunctive choice verbs).
        let local_start = sent[..a.start]
            .rfind(['.', ';', '!', '?'])
            .map_or(0, |p| p + 1);
        let local_end = sent[b.end..]
            .find(['.', ';', '!', '?'])
            .map_or(sent.len(), |p| b.end + p);
        let local_slice = &sent[local_start..local_end];
        if !has_choice_verb(local_slice, lang) {
            let is_between_pair = match lang {
                "en" => prev_a == "between" && between_trim.unicode_words().any(|w| w == "and"),
                "de" => prev_a == "zwischen" && between_trim.unicode_words().any(|w| w == "und"),
                "fr" => prev_a == "entre" && between_trim.unicode_words().any(|w| w == "et"),
                "es" => prev_a == "entre" && between_trim.unicode_words().any(|w| w == "y"),
                "it" => {
                    matches!(prev_a.as_str(), "tra" | "fra")
                        && between_trim.unicode_words().any(|w| w == "e")
                }
                "pt" => prev_a == "entre" && between_trim.unicode_words().any(|w| w == "e"),
                "nl" => prev_a == "tussen" && between_trim.unicode_words().any(|w| w == "en"),
                _ => false,
            };
            if is_between_pair {
                graph.add_relation(
                    a.anchor.clone(),
                    b.anchor.clone(),
                    TemporalOrder::ShiftedFromTo,
                );
            }
        }
    }
}

fn has_choice_verb(text: &str, lang: &str) -> bool {
    if lang == "ja" {
        return text.contains("選") || text.contains("どちら");
    }
    let lower = text.to_lowercase();
    let words: Vec<&str> = lower.unicode_words().collect();
    let choice_words: &[&str] = match lang {
        "en" => &["choose", "pick", "select", "either", "or", "prefer"],
        "de" => &["wählen", "auswählen", "entscheiden", "entweder", "oder"],
        "fr" => &["choisir", "sélectionner", "soit", "ou"],
        "es" => &["elegir", "escoger", "seleccionar", "o"],
        "it" => &["scegliere", "selezionare", "o"],
        "pt" => &["escolher", "selecionar", "ou"],
        "nl" => &["kiezen", "selecteren", "of"],
        _ => &[],
    };
    words.iter().any(|w| choice_words.contains(w))
}

fn extract_shift_directions(sent: &str, lang: &str, locale: &str, graph: &mut TemporalGraph) {
    if clause_has_negation(sent, locale) {
        return;
    }
    if lang == "ja" {
        let earlier = ["前倒し", "繰り上げ", "より早く", "早く"];
        let later = ["後ろ倒し", "繰り下げ", "遅延", "延期", "より遅く", "遅く"];
        let has_e = earlier.iter().any(|p| sent.contains(p));
        let has_l = later.iter().any(|p| sent.contains(p));
        match (has_e, has_l) {
            (true, false) => {
                graph.shift_directions.insert(ShiftDirection::Earlier);
            }
            (false, true) => {
                graph.shift_directions.insert(ShiftDirection::Later);
            }
            _ => {}
        }
        return;
    }

    let lower = sent.to_lowercase();
    let words: Vec<&str> = lower.unicode_words().collect();
    let has_any = |list: &[&str]| words.iter().any(|w| list.contains(w));
    let has_phrase = |list: &[&str]| list.iter().any(|p| lower.contains(p));

    let earlier = has_any(&[
        "earlier",
        "sooner",
        "advanced",
        "früher",
        "eher",
        "vorgezogen",
        "vorverlegt",
        "avancé",
        "avancée",
        "adelantado",
        "anticipato",
        "antecipado",
        "eerder",
        "vervroegd",
    ]) || has_phrase(&[
        "brought forward",
        "moved forward",
        "moved up",
        "plus tôt",
        "mais cedo",
        "más temprano",
    ]);
    let later = has_any(&[
        "later",
        "delayed",
        "postponed",
        "deferred",
        "später",
        "verzögert",
        "verspätet",
        "retardé",
        "reporté",
        "reportée",
        "repoussé",
        "repoussée",
        "retrasado",
        "pospuesto",
        "aplazado",
        "ritardato",
        "posticipato",
        "atrasado",
        "adiado",
        "vertraagd",
        "uitgesteld",
    ]) || has_phrase(&[
        "pushed back",
        "moved back",
        "shifted back",
        "nach hinten",
        "hinausgeschoben",
        "plus tard",
        "mais tarde",
        "más tarde",
    ]);

    match (earlier, later) {
        (true, false) => {
            graph.shift_directions.insert(ShiftDirection::Earlier);
        }
        (false, true) => {
            graph.shift_directions.insert(ShiftDirection::Later);
        }
        _ => {}
    }
}

fn is_wait_verb(text: &str, lang: &str) -> bool {
    if lang == "ja" {
        return text.contains("待っ") || text.contains("待ち") || text.contains("待つ");
    }
    let lower = text.to_lowercase();
    let words: Vec<&str> = lower.unicode_words().collect();
    words.iter().any(|&w| {
        matches!(
            w,
            "wait"
                | "waits"
                | "waited"
                | "waiting"
                | "warten"
                | "wartet"
                | "warte"
                | "attendre"
                | "attendez"
                | "attends"
                | "attend"
                | "patientez"
                | "esperar"
                | "espere"
                | "espera"
                | "aguardar"
                | "aguarde"
                | "aspettare"
                | "aspetti"
                | "aspetta"
                | "wachten"
                | "wacht"
                | "vent"
        )
    })
}

fn is_scheduled_marker_before(sent: &str, offset: usize, lang: &str) -> bool {
    let prefix = &sent[..offset];
    let lower = prefix.to_lowercase();
    let tail_words: Vec<&str> = lower.unicode_words().rev().take(5).collect();
    let cues: &[&str] = match lang {
        "en" => &[
            "scheduled",
            "planned",
            "set",
            "slated",
            "originally",
            "initially",
        ],
        "de" => &[
            "geplant",
            "vorgesehen",
            "angesetzt",
            "festgelegt",
            "ursprünglich",
            "zunächst",
        ],
        "fr" => &[
            "prévu",
            "prévue",
            "planifié",
            "planifiée",
            "programmé",
            "programmée",
            "fixé",
            "fixée",
            "initialement",
        ],
        "es" => &[
            "previsto",
            "prevista",
            "programado",
            "programada",
            "fijado",
            "fijada",
            "inicialmente",
            "originalmente",
        ],
        "it" => &[
            "previsto",
            "prevista",
            "pianificato",
            "pianificata",
            "fissato",
            "fissata",
            "inizialmente",
            "originariamente",
        ],
        "pt" => &[
            "previsto",
            "prevista",
            "agendado",
            "agendada",
            "marcado",
            "marcada",
            "inicialmente",
            "originalmente",
        ],
        "nl" => &[
            "gepland",
            "geplande",
            "voorzien",
            "vastgesteld",
            "oorspronkelijk",
            "aanvankelijk",
        ],
        _ => &[],
    };
    tail_words.iter().any(|w| cues.contains(w))
}

fn flip_bound(b: TimeBoundKind) -> TimeBoundKind {
    match b {
        TimeBoundKind::UpperBound => TimeBoundKind::LowerBound,
        TimeBoundKind::LowerBound => TimeBoundKind::UpperBound,
    }
}

fn extract_order_subordination_and_bounds(
    sent: &str,
    lang: &str,
    locale: &str,
    graph: &mut TemporalGraph,
) {
    if lang == "ja" {
        extract_ja_order_and_bounds(sent, locale, graph);
        return;
    }

    // Check sequential markers (`first X, then Y` / `X and then Y`).
    if !has_conditional_marker(sent, lang) {
        for seq_sep in sequential_separators(lang) {
            if let Some((left, right)) = split_on_phrase_boundary(sent, seq_sep) {
                let left_anchors = extract_primary_clause_anchors(left, lang);
                let right_anchors = extract_primary_clause_anchors(right, lang);
                if left_anchors.len() == 1
                    && right_anchors.len() == 1
                    && left_anchors[0] != right_anchors[0]
                {
                    graph.add_relation(
                        left_anchors[0].clone(),
                        right_anchors[0].clone(),
                        TemporalOrder::Before,
                    );
                }
            }
        }
    }

    // Check explicit before / after / until / since subordination and per-time bounds.
    let markers: &[(&str, bool, bool)] = match lang {
        // (phrase, is_upper_or_before, can_span_two_clauses)
        "en" => &[
            ("prior to", true, true),
            ("ahead of", true, true),
            ("earlier than", true, true),
            ("no later than", true, false),
            ("precedes", true, true),
            ("starts before", true, true),
            ("begins before", true, true),
            ("opens before", true, true),
            ("ends before", true, true),
            ("closes before", true, true),
            ("before", true, true),
            ("until", true, true),
            ("till", true, true),
            ("by", true, false),
            ("later than", false, true),
            ("following", false, true),
            ("follows", false, true),
            ("starts after", false, true),
            ("begins after", false, true),
            ("opens after", false, true),
            ("ends after", false, true),
            ("closes after", false, true),
            ("subsequent to", false, true),
            ("no earlier than", false, false),
            ("after", false, true),
            ("starting at", false, false),
            ("starting from", false, false),
            ("since", false, true),
        ],
        "de" => &[
            ("früher als", true, true),
            ("spätestens", true, false),
            ("beginnt vor", true, true),
            ("endet vor", true, true),
            ("öffnet vor", true, true),
            ("schließt vor", true, true),
            ("bevor", true, true),
            ("ehe", true, true),
            ("vor", true, true),
            ("bis", true, true),
            ("später als", false, true),
            ("im anschluss an", false, true),
            ("beginnt nach", false, true),
            ("endet nach", false, true),
            ("öffnet nach", false, true),
            ("schließt nach", false, true),
            ("folgt auf", false, true),
            ("frühestens", false, false),
            ("nachdem", false, true),
            ("nach", false, true),
            ("ab", false, false),
            ("seit", false, false),
        ],
        "fr" => &[
            ("avant de", true, true),
            ("avant d'", true, true),
            ("avant d’", true, true),
            ("avant que", true, true),
            ("avant qu'", true, true),
            ("avant qu’", true, true),
            ("au plus tard", true, false),
            ("précède", true, true),
            ("jusqu'à ce que", true, true),
            ("jusqu’à ce que", true, true),
            ("jusqu'à", true, true),
            ("jusqu’à", true, true),
            ("jusqu'au", true, false),
            ("jusqu’au", true, false),
            ("avant", true, true),
            ("après avoir", false, true),
            ("après être", false, true),
            ("après que", false, true),
            ("après qu'", false, true),
            ("après qu’", false, true),
            ("suite à", false, true),
            ("suit", false, true),
            ("à partir de", false, false),
            ("à partir du", false, false),
            ("après", false, true),
            ("dès", false, false),
            ("depuis", false, false),
        ],
        "es" => &[
            ("antes del", true, true),
            ("antes de", true, true),
            ("antes que", true, true),
            ("previo a", true, true),
            ("precede a", true, true),
            ("a más tardar", true, false),
            ("antes", true, true),
            ("hasta que", true, true),
            ("hasta", true, true),
            ("después del", false, true),
            ("después de", false, true),
            ("después que", false, true),
            ("luego de", false, true),
            ("sigue a", false, true),
            ("a partir de", false, false),
            ("después", false, true),
            ("tras", false, true),
            ("desde", false, false),
        ],
        "it" => &[
            ("prima del", true, true),
            ("prima dello", true, true),
            ("prima della", true, true),
            ("prima dei", true, true),
            ("prima degli", true, true),
            ("prima delle", true, true),
            ("prima dell'", true, true),
            ("prima dell’", true, true),
            ("prima di", true, true),
            ("prima che", true, true),
            ("precede", true, true),
            ("fino a che", true, true),
            ("fino a", true, true),
            ("fino al", true, false),
            ("fino alle", true, false),
            ("entro", true, false),
            ("prima", true, true),
            ("dopo aver", false, true),
            ("dopo essere", false, true),
            ("dopo che", false, true),
            ("in seguito a", false, true),
            ("segue", false, true),
            ("a partire da", false, false),
            ("dopo", false, true),
        ],
        "pt" => &[
            ("antes de", true, true),
            ("antes do", true, true),
            ("antes da", true, true),
            ("antes dos", true, true),
            ("antes das", true, true),
            ("antes que", true, true),
            ("precede", true, true),
            ("antes", true, true),
            ("até que", true, true),
            ("até", true, true),
            ("depois de", false, true),
            ("depois do", false, true),
            ("depois da", false, true),
            ("depois dos", false, true),
            ("depois das", false, true),
            ("depois que", false, true),
            ("segue", false, true),
            ("a partir de", false, false),
            ("a partir das", false, false),
            ("depois", false, true),
            ("após", false, true),
            ("desde", false, false),
        ],
        "nl" => &[
            ("voorafgaand aan", true, true),
            ("eerder dan", true, true),
            ("voordat", true, true),
            ("uiterlijk", true, false),
            ("vóór", true, true),
            ("voor", true, true),
            ("totdat", true, true),
            ("tot", true, true),
            ("later dan", false, true),
            ("volgt op", false, true),
            ("nadat", false, true),
            ("na", false, true),
            ("vanaf", false, false),
            ("sinds", false, false),
        ],
        _ => &[],
    };

    // 3a. Clause-level subordination (`Before X, Y` or `X before Y`) across sub-clauses, keeping `, <subordinator>` intact.
    for sub in split_for_subordination(sent, lang) {
        let mut matched_subord = false;
        for &(marker, is_before, can_span) in markers {
            if !can_span {
                continue;
            }
            let Some((raw_left, raw_right)) = split_on_phrase_boundary(&sub, marker) else {
                continue;
            };
            let clean_left = raw_left.trim_end_matches([',', '—', '–']).trim();
            let is_initial = is_adverbial_or_offset_prefix(clean_left, lang);
            if is_initial {
                // `Before <sub_clause>, <main_clause>`
                let Some((sub_clause, main_clause)) = split_initial_subordinate_clause(raw_right)
                else {
                    continue;
                };
                let sub_anchors = extract_primary_clause_anchors(sub_clause, lang);
                let main_anchors = extract_primary_clause_anchors(main_clause, lang);
                if sub_anchors.len() == 1 && main_anchors.len() == 1 {
                    let sub_a = &sub_anchors[0];
                    let main_a = &main_anchors[0];
                    let neg = clause_has_negation(main_clause, locale)
                        && !is_wait_verb(main_clause, lang);
                    let eff_before = if neg { !is_before } else { is_before };
                    if sub_a != main_a {
                        let (e, l) = if eff_before {
                            (main_a, sub_a)
                        } else {
                            (sub_a, main_a)
                        };
                        graph.add_relation(e.clone(), l.clone(), TemporalOrder::Before);
                    }
                    if sub_a.is_time_value() {
                        let raw_bound = if is_before {
                            TimeBoundKind::UpperBound
                        } else {
                            TimeBoundKind::LowerBound
                        };
                        let eff_bound = if neg {
                            flip_bound(raw_bound)
                        } else {
                            raw_bound
                        };
                        graph.add_bound(main_a.clone(), eff_bound, sub_a.clone());
                    }
                    matched_subord = true;
                    break;
                } else if sub_anchors.len() == 1 && main_anchors.is_empty() {
                    let sub_a = &sub_anchors[0];
                    let neg = clause_has_negation(main_clause, locale)
                        && !is_wait_verb(main_clause, lang);
                    let eff_before = if neg { !is_before } else { is_before };
                    if sub_a.is_time_value() || !is_proper_clause_gap(main_clause, false) {
                        if !neg {
                            let (e, l) = if eff_before {
                                (TemporalAnchor::ClauseAction, sub_a.clone())
                            } else {
                                (sub_a.clone(), TemporalAnchor::ClauseAction)
                            };
                            graph.add_relation(e, l, TemporalOrder::Before);
                        }
                        let raw_bound = if is_before {
                            TimeBoundKind::UpperBound
                        } else {
                            TimeBoundKind::LowerBound
                        };
                        let eff_bound = if neg {
                            flip_bound(raw_bound)
                        } else {
                            raw_bound
                        };
                        graph.add_bound(TemporalAnchor::ClauseAction, eff_bound, sub_a.clone());
                    }
                    matched_subord = true;
                    break;
                }
            } else {
                // `<left_clause> before/after <right_clause>`
                let left_anchors = {
                    let direct = extract_primary_clause_anchors(clean_left, lang);
                    if (direct.is_empty()
                        || direct.iter().all(|a| {
                            matches!(a, TemporalAnchor::Event(k) if is_venue_or_vehicle_event(k))
                        }))
                        && matches!(lang, "de" | "nl")
                    {
                        let split_at = sub.len().saturating_sub(raw_right.len() + marker.len());
                        let sub_evs: Vec<TemporalToken> = extract_schedule_event_tokens(&sub, lang)
                            .into_iter()
                            .filter(|e| e.end <= split_at)
                            .collect();
                        let primary_uniq: BTreeSet<TemporalAnchor> = sub_evs
                            .iter()
                            .filter(|e| !is_venue_or_vehicle_event(&e.key))
                            .map(|e| e.anchor.clone())
                            .collect();
                        let uniq: BTreeSet<TemporalAnchor> = if primary_uniq.len() == 1 {
                            primary_uniq
                        } else {
                            sub_evs.into_iter().map(|e| e.anchor).collect()
                        };
                        if uniq.len() == 1 {
                            uniq.into_iter().collect()
                        } else {
                            direct
                        }
                    } else {
                        direct
                    }
                };
                let right_anchors = extract_primary_clause_anchors(raw_right, lang);
                let is_venue_anchor = |a: &TemporalAnchor| matches!(a, TemporalAnchor::Event(k) if is_venue_or_vehicle_event(k));
                let (left_anchors, right_anchors) =
                    if right_anchors.len() == 1 && is_venue_anchor(&right_anchors[0]) {
                        let left_venues: BTreeSet<TemporalAnchor> =
                            extract_schedule_event_tokens(clean_left, lang)
                                .into_iter()
                                .filter(|e| is_venue_or_vehicle_event(&e.key))
                                .map(|e| e.anchor)
                                .collect();
                        if left_venues.len() == 1 {
                            (left_venues.into_iter().collect(), right_anchors)
                        } else {
                            (left_anchors, right_anchors)
                        }
                    } else if left_anchors.len() == 1 && is_venue_anchor(&left_anchors[0]) {
                        let right_venues: BTreeSet<TemporalAnchor> =
                            extract_schedule_event_tokens(raw_right, lang)
                                .into_iter()
                                .filter(|e| is_venue_or_vehicle_event(&e.key))
                                .map(|e| e.anchor)
                                .collect();
                        if right_venues.len() == 1 {
                            (left_anchors, right_venues.into_iter().collect())
                        } else {
                            (left_anchors, right_anchors)
                        }
                    } else {
                        (left_anchors, right_anchors)
                    };
                let is_until_m = matches!(
                    marker,
                    "until"
                        | "till"
                        | "bis"
                        | "jusqu'à"
                        | "jusqu’à"
                        | "jusqu'à ce que"
                        | "jusqu’à ce que"
                        | "hasta"
                        | "hasta que"
                        | "fino a"
                        | "fino a che"
                        | "até"
                        | "até que"
                        | "tot"
                        | "totdat"
                );
                if right_anchors.len() == 1 && left_anchors.len() == 1 {
                    let left_a = &left_anchors[0];
                    let right_a = &right_anchors[0];
                    let wait_until = is_until_m && is_wait_verb(clean_left, lang);
                    let neg = clause_has_negation(clean_left, locale) && !wait_until;
                    let eff_before = if neg ^ wait_until {
                        !is_before
                    } else {
                        is_before
                    };
                    if left_a != right_a {
                        let (e, l) = if eff_before {
                            (left_a, right_a)
                        } else {
                            (right_a, left_a)
                        };
                        graph.add_relation(e.clone(), l.clone(), TemporalOrder::Before);
                    }
                    if right_a.is_time_value() {
                        let raw_bound = if is_before && !wait_until {
                            TimeBoundKind::UpperBound
                        } else {
                            TimeBoundKind::LowerBound
                        };
                        let eff_bound = if neg {
                            flip_bound(raw_bound)
                        } else {
                            raw_bound
                        };
                        graph.add_bound(left_a.clone(), eff_bound, right_a.clone());
                    }
                    matched_subord = true;
                    break;
                } else if right_anchors.len() == 1 && left_anchors.is_empty() {
                    let right_a = &right_anchors[0];
                    let neg =
                        clause_has_negation(clean_left, locale) && !is_wait_verb(clean_left, lang);
                    if right_a.is_time_value() || !is_proper_clause_gap(clean_left, true) {
                        if !neg && !(is_until_m && is_wait_verb(clean_left, lang)) {
                            let (e, l) = if is_before {
                                (TemporalAnchor::ClauseAction, right_a.clone())
                            } else {
                                (right_a.clone(), TemporalAnchor::ClauseAction)
                            };
                            graph.add_relation(e, l, TemporalOrder::Before);
                        }
                        let raw_bound =
                            if is_before && !(is_until_m && is_wait_verb(clean_left, lang)) {
                                TimeBoundKind::UpperBound
                            } else {
                                TimeBoundKind::LowerBound
                            };
                        let eff_bound = if neg {
                            flip_bound(raw_bound)
                        } else {
                            raw_bound
                        };
                        graph.add_bound(TemporalAnchor::ClauseAction, eff_bound, right_a.clone());
                    }
                    matched_subord = true;
                    break;
                } else if left_anchors.len() == 1 && right_anchors.is_empty() {
                    let left_a = &left_anchors[0];
                    let neg =
                        clause_has_negation(clean_left, locale) && !is_wait_verb(clean_left, lang);
                    if left_a.is_time_value() || !is_proper_clause_gap(raw_right, false) {
                        if !neg && !(is_until_m && is_wait_verb(clean_left, lang)) {
                            let (e, l) = if is_before {
                                (left_a.clone(), TemporalAnchor::ClauseAction)
                            } else {
                                (TemporalAnchor::ClauseAction, left_a.clone())
                            };
                            graph.add_relation(e, l, TemporalOrder::Before);
                        }
                        let raw_bound =
                            if is_before && !(is_until_m && is_wait_verb(clean_left, lang)) {
                                TimeBoundKind::UpperBound
                            } else {
                                TimeBoundKind::LowerBound
                            };
                        let eff_bound = if neg {
                            flip_bound(raw_bound)
                        } else {
                            raw_bound
                        };
                        graph.add_bound(left_a.clone(), eff_bound, TemporalAnchor::ClauseAction);
                    }
                    matched_subord = true;
                    break;
                }
            }
        }
        if !matched_subord {
            // 3b. Single-time directional bound fallback (`Arrive before 09:30` when action is outside event table).
            extract_time_token_bounds(&sub, lang, locale, markers, graph);
        }
    }
}

fn extract_time_token_bounds(
    clause: &str,
    lang: &str,
    locale: &str,
    markers: &[(&str, bool, bool)],
    graph: &mut TemporalGraph,
) {
    let time_tokens = extract_all_time_tokens(clause, lang);
    if time_tokens.is_empty() {
        return;
    }

    let neg = clause_has_negation(clause, locale) && !is_wait_verb(clause, lang);
    let wait_until = is_wait_verb(clause, lang);

    for tok in &time_tokens {
        let prefix = clause[..tok.start].trim_end();
        let prefix_lower = prefix.to_lowercase();
        let mut trimmed = prefix_lower.as_str();
        for _ in 0..2 {
            let stripped = strip_trailing_article_prep(trimmed);
            if stripped == trimmed {
                break;
            }
            trimmed = stripped;
        }

        for &(marker, is_upper, _) in markers {
            let matched = trimmed.strip_suffix(marker).is_some_and(|before| {
                before.is_empty() || before.ends_with(|c: char| !c.is_alphanumeric())
            });
            if matched {
                let raw_bound = if is_upper {
                    if wait_until
                        && matches!(
                            marker,
                            "until"
                                | "till"
                                | "bis"
                                | "jusqu'à"
                                | "jusqu’à"
                                | "hasta"
                                | "fino a"
                                | "fino alle"
                                | "até"
                                | "tot"
                        )
                    {
                        TimeBoundKind::LowerBound
                    } else {
                        TimeBoundKind::UpperBound
                    }
                } else {
                    TimeBoundKind::LowerBound
                };
                let eff_bound = if neg {
                    flip_bound(raw_bound)
                } else {
                    raw_bound
                };
                let ev_anchors = extract_schedule_event_tokens(clause, lang);
                let ev_anchor = if ev_anchors.len() == 1 {
                    ev_anchors[0].anchor.clone()
                } else {
                    TemporalAnchor::ClauseAction
                };
                graph.add_bound(ev_anchor, eff_bound, tok.anchor.clone());
                break;
            }
        }
    }
}

fn is_proper_clause_gap(clause: &str, is_sentence_initial_side: bool) -> bool {
    let words: Vec<&str> = clause.unicode_words().collect();
    if words.is_empty() || words.len() > 2 {
        return false;
    }
    let starts_upper = |w: &str| w.chars().next().is_some_and(char::is_uppercase);
    if is_sentence_initial_side {
        words.len() == 1 || words.iter().skip(1).any(|w| starts_upper(w))
    } else {
        words.first().is_some_and(|w| starts_upper(w))
    }
}

fn strip_trailing_article_prep(s: &str) -> &str {
    const ARTICLES: &[&str] = &[
        "the", "a", "an", "dem", "der", "den", "des", "die", "das", "la", "le", "les", "l'", "l’",
        "las", "los", "el", "il", "lo", "gli", "i", "as", "os", "o", "het", "de",
    ];
    let s = s.trim_end();
    for art in ARTICLES {
        if let Some(rest) = s.strip_suffix(art)
            && (rest.is_empty() || rest.ends_with(|c: char| !c.is_alphanumeric()))
        {
            return rest.trim_end();
        }
    }
    s
}

fn extract_ja_order_and_bounds(sent: &str, locale: &str, graph: &mut TemporalGraph) {
    let ja_markers: &[(&str, bool)] = &[
        ("より前に", true),
        ("より前", true),
        ("の前に", true),
        ("の前で", true),
        ("前に", true),
        ("までに", true),
        ("まで", true),
        ("以前", true),
        ("より後に", false),
        ("より後", false),
        ("の後に", false),
        ("の後で", false),
        ("の後", false),
        ("後に", false),
        ("後で", false),
        ("てから", false),
        ("た後で", false),
        ("た後に", false),
        ("たあとで", false),
        ("たあとに", false),
        ("以降", false),
    ];

    // Split on Japanese comma unless the left part ends right after a temporal subordinator (`会議の前に、...`).
    let mut sub_clauses = Vec::new();
    let mut start = 0usize;
    for (pos, ch) in sent.char_indices() {
        if matches!(ch, '、' | '，') {
            let left = sent[start..pos].trim();
            let ends_with_subord = ja_markers.iter().any(|(m, _)| left.ends_with(m));
            if !left.is_empty() && !ends_with_subord {
                sub_clauses.push(left);
                start = pos + ch.len_utf8();
            }
        }
    }
    let tail = sent[start..].trim();
    if !tail.is_empty() {
        sub_clauses.push(tail);
    }

    for sub in sub_clauses {
        let neg = clause_has_negation(sub, locale) && !is_wait_verb(sub, "ja");
        let wait_until = is_wait_verb(sub, "ja");
        for &(marker, is_before) in ja_markers {
            if let Some(pos) = sub.find(marker) {
                let left = &sub[..pos];
                let right = &sub[pos + marker.len()..];

                // Handle topic-marked `Tは/が Lの前に/後に`.
                let (topic_part, landmark_part) = if let Some(tp) = left.rfind(['は', 'が']) {
                    (Some(left[..tp].trim()), left[tp + 'は'.len_utf8()..].trim())
                } else {
                    (None, left.trim())
                };
                let landmark_anchors = extract_primary_clause_anchors(landmark_part, "ja");
                let other_part = topic_part.unwrap_or(right);
                let other_anchors = extract_primary_clause_anchors(other_part, "ja");
                if landmark_anchors.is_empty() {
                    if other_anchors.len() == 1
                        && !neg
                        && !(wait_until && matches!(marker, "までに" | "まで"))
                    {
                        let (e, l) = if is_before {
                            (other_anchors[0].clone(), TemporalAnchor::ClauseAction)
                        } else {
                            (TemporalAnchor::ClauseAction, other_anchors[0].clone())
                        };
                        graph.add_relation(e, l, TemporalOrder::Before);
                    }
                    continue;
                }
                if landmark_anchors.len() != 1 {
                    continue;
                }
                let landmark_a = &landmark_anchors[0];

                if landmark_a.is_time_value() {
                    let raw_bound = if is_before {
                        if wait_until && matches!(marker, "までに" | "まで") {
                            TimeBoundKind::LowerBound
                        } else {
                            TimeBoundKind::UpperBound
                        }
                    } else {
                        TimeBoundKind::LowerBound
                    };
                    let eff_bound = if neg {
                        flip_bound(raw_bound)
                    } else {
                        raw_bound
                    };
                    let ev_a = if other_anchors.len() == 1 && !other_anchors[0].is_time_value() {
                        other_anchors[0].clone()
                    } else {
                        TemporalAnchor::ClauseAction
                    };
                    graph.add_bound(ev_a, eff_bound, landmark_a.clone());
                }

                if other_anchors.len() == 1 {
                    let other_a = &other_anchors[0];
                    let eff_before = if neg { !is_before } else { is_before };
                    if other_a != landmark_a {
                        let (e, l) = if eff_before {
                            (other_a, landmark_a)
                        } else {
                            (landmark_a, other_a)
                        };
                        graph.add_relation(e.clone(), l.clone(), TemporalOrder::Before);
                    }
                } else if other_anchors.is_empty()
                    && !neg
                    && !(wait_until && matches!(marker, "までに" | "まで"))
                {
                    let (e, l) = if is_before {
                        (TemporalAnchor::ClauseAction, landmark_a.clone())
                    } else {
                        (landmark_a.clone(), TemporalAnchor::ClauseAction)
                    };
                    graph.add_relation(e, l, TemporalOrder::Before);
                }
                break;
            }
        }
    }
}

pub(crate) fn compare_entity_temporal_order(
    src: (&str, &str, &[(usize, usize, usize)]),
    tgt: (&str, &str, &[(usize, usize, usize)]),
) -> Option<String> {
    let extract_pair =
        |(text, lang, spans): (&str, &str, &[(usize, usize, usize)])| -> Option<(usize, usize)> {
            let mut uniq: Vec<(usize, usize, usize)> = Vec::new();
            for &(id, s, e) in spans {
                if !uniq.iter().any(|u| u.0 == id) {
                    uniq.push((id, s, e));
                }
            }
            if uniq.len() != 2 {
                return None;
            }
            uniq.sort_by_key(|x| x.1);
            let (e0, s0, end0) = uniq[0];
            let (e1, s1, end1) = uniq[1];
            if end0 > s1
                || s1 > text.len()
                || end1 > text.len()
                || !text.is_char_boundary(s0)
                || !text.is_char_boundary(end0)
                || !text.is_char_boundary(s1)
                || !text.is_char_boundary(end1)
            {
                return None;
            }
            let between = &text[end0..s1];
            let before = &text[..s0];
            if lang == "ja" {
                let neg = clause_has_negation(text, "ja");
                let bet_before = between.contains("の前に")
                    || between.contains("より前に")
                    || between.contains("の前で");
                let bet_after = between.contains("の後に")
                    || between.contains("より後に")
                    || between.contains("の後で");
                let tail_before = text[end1..].contains("の前に")
                    || text[end1..].contains("より前に")
                    || text[end1..].contains("の前で");
                let tail_after = text[end1..].contains("の後に")
                    || text[end1..].contains("より後に")
                    || text[end1..].contains("の後で");
                let has_bet = bet_before != bet_after;
                let has_tail = tail_before != tail_after;
                return match (has_bet, has_tail) {
                    (true, false) => {
                        let eff = if neg { !bet_before } else { bet_before };
                        Some(if eff { (e1, e0) } else { (e0, e1) })
                    }
                    (false, true) => {
                        let eff = if neg { !tail_before } else { tail_before };
                        Some(if eff { (e0, e1) } else { (e1, e0) })
                    }
                    _ => None,
                };
            }
            let before_markers: &[&str] = match lang {
                "en" => &["before", "prior to", "earlier than", "precedes"],
                "de" => &["bevor", "vor", "früher als"],
                "fr" => &["avant de", "avant", "précède"],
                "es" => &["antes del", "antes de", "antes", "precede a"],
                "it" => &["prima di", "prima del", "prima della", "prima", "precede"],
                "pt" => &["antes de", "antes do", "antes da", "antes", "precede"],
                "nl" => &["voordat", "vóór", "voor", "eerder dan"],
                _ => &[],
            };
            let after_markers: &[&str] = match lang {
                "en" => &["after", "later than", "following", "follows"],
                "de" => &["nachdem", "nach", "später als", "folgt auf"],
                "fr" => &["après", "suite à", "suit"],
                "es" => &["después del", "después de", "después", "tras", "sigue a"],
                "it" => &["dopo", "segue"],
                "pt" => &[
                    "depois de",
                    "depois do",
                    "depois da",
                    "depois",
                    "após",
                    "segue",
                ],
                "nl" => &["nadat", "na", "later dan", "volgt op"],
                _ => &[],
            };
            let neg = clause_has_negation(text, lang);
            let initial_b = before_markers.iter().any(|m| {
                before.to_lowercase().ends_with(m)
                    || find_phrase_boundary_from(before, m, 0).is_some()
            });
            let initial_a = after_markers.iter().any(|m| {
                before.to_lowercase().ends_with(m)
                    || find_phrase_boundary_from(before, m, 0).is_some()
            });
            if initial_b != initial_a {
                let eff = if neg { !initial_b } else { initial_b };
                // `Before E0, E1 ...` means E1 happened before E0.
                return Some(if eff { (e1, e0) } else { (e0, e1) });
            }
            let bet_b = before_markers
                .iter()
                .any(|m| find_phrase_boundary_from(between, m, 0).is_some());
            let bet_a = after_markers
                .iter()
                .any(|m| find_phrase_boundary_from(between, m, 0).is_some());
            if bet_b != bet_a {
                let eff = if neg { !bet_b } else { bet_b };
                return Some(if eff { (e0, e1) } else { (e1, e0) });
            }
            None
        };

    let (sa, sb) = extract_pair(src)?;
    let (ta, tb) = extract_pair(tgt)?;
    (sa == tb && sb == ta && sa != sb).then(|| {
        "Check temporal order: sequence between named items reversed between source and translation."
            .into()
    })
}

fn has_conditional_marker(sent: &str, lang: &str) -> bool {
    if lang == "ja" {
        return sent.contains("もし") || sent.contains("たら") || sent.contains("れば");
    }
    let lower = sent.to_lowercase();
    let conds: &[&str] = match lang {
        "en" => &["if", "unless", "when"],
        "de" => &["wenn", "falls", "sofern"],
        "fr" => &["si", "à moins que"],
        "es" => &["si", "a menos que"],
        "it" => &["se", "a meno che"],
        "pt" => &["se", "a menos que"],
        "nl" => &["als", "indien", "tenzij"],
        _ => &[],
    };
    lower.unicode_words().any(|w| conds.contains(&w))
}

fn sequential_separators(lang: &str) -> &'static [&'static str] {
    match lang {
        "en" => &[
            "and then",
            "afterward",
            "afterwards",
            "subsequently",
            "then",
        ],
        "de" => &["und dann", "anschließend", "danach", "dann"],
        "fr" => &["et puis", "ensuite", "puis"],
        "es" => &["y luego", "y después", "luego"],
        "it" => &["e poi", "in seguito", "poi"],
        "pt" => &["e depois", "em seguida", "depois"],
        "nl" => &["en daarna", "vervolgens", "daarna"],
        _ => &[],
    }
}

fn is_adverbial_or_offset_prefix(left: &str, lang: &str) -> bool {
    let trimmed = left.trim();
    if trimmed.is_empty() {
        return true;
    }
    let lower = trimmed.to_lowercase();
    let words: Vec<&str> = lower.unicode_words().collect();
    let ok: &[&str] = match lang {
        "en" => &["and", "but", "please", "usually", "normally", "always"],
        "de" => &["und", "aber", "bitte", "normalerweise", "meistens"],
        "fr" => &["et", "mais", "veuillez", "généralement"],
        "es" => &["y", "pero", "por", "favor", "normalmente"],
        "it" => &["e", "ma", "si", "prega", "di", "solito"],
        "pt" => &["e", "mas", "por", "favor", "normalmente"],
        "nl" => &["en", "maar", "alstublieft", "normaal"],
        _ => &[],
    };
    if words.len() <= 2 && words.iter().all(|w| ok.contains(w)) {
        return true;
    }
    // Allow pure duration offsets like `30 minutes before X, Y`.
    let durs = extract_duration_tokens(trimmed, lang);
    !durs.is_empty()
        && words.iter().all(|w| {
            w.chars().all(|c| c.is_ascii_digit())
                || is_duration_unit_word(w, lang)
                || ok.contains(w)
                || matches!(
                    *w,
                    "about"
                        | "roughly"
                        | "etwa"
                        | "ungefähr"
                        | "environ"
                        | "cerca"
                        | "circa"
                        | "ongeveer"
                )
        })
}

fn split_initial_subordinate_clause(after_marker: &str) -> Option<(&str, &str)> {
    // Prefer comma separator when separating subordinate clause from main clause.
    for (idx, ch) in after_marker.char_indices() {
        if matches!(ch, ',' | ';' | '—' | '–') {
            let left = after_marker[..idx].trim();
            let right = after_marker[idx + ch.len_utf8()..].trim();
            if !left.is_empty() && !right.is_empty() {
                return Some((left, right));
            }
        }
    }
    None
}

fn find_phrase_boundary_from(
    text: &str,
    phrase: &str,
    start_offset: usize,
) -> Option<(usize, usize)> {
    let p_lower: Vec<char> = phrase.chars().flat_map(char::to_lowercase).collect();
    if p_lower.is_empty() || start_offset > text.len() || !text.is_char_boundary(start_offset) {
        return None;
    }
    for (rel_abs, _) in text[start_offset..].char_indices() {
        let abs = start_offset + rel_abs;
        let left_ok = abs == 0
            || text[..abs]
                .chars()
                .next_back()
                .is_some_and(|c| !c.is_alphanumeric());
        if !left_ok {
            continue;
        }
        let mut rest_chars = text[abs..].char_indices();
        let mut p_idx = 0usize;
        let mut matched_end: Option<usize> = None;
        while p_idx < p_lower.len() {
            let Some((rel_pos, ch)) = rest_chars.next() else {
                break;
            };
            let mut sub_match = true;
            for lc in ch.to_lowercase() {
                if p_lower.get(p_idx) != Some(&lc) {
                    sub_match = false;
                    break;
                }
                p_idx += 1;
            }
            if !sub_match {
                break;
            }
            if p_idx == p_lower.len() {
                matched_end = Some(abs + rel_pos + ch.len_utf8());
                break;
            }
        }
        if let Some(end) = matched_end {
            let right_ok = end == text.len()
                || text[end..]
                    .chars()
                    .next()
                    .is_some_and(|c| !c.is_alphanumeric())
                || phrase.ends_with('\'')
                || phrase.ends_with('’');
            if right_ok {
                return Some((abs, end));
            }
        }
    }
    None
}

fn split_on_phrase_boundary<'a>(text: &'a str, phrase: &str) -> Option<(&'a str, &'a str)> {
    let (abs, end) = find_phrase_boundary_from(text, phrase, 0)?;
    Some((text[..abs].trim(), text[end..].trim()))
}

fn starts_with_temporal_subordinator(rest: &str, lang: &str) -> bool {
    let first_word = rest
        .trim_start()
        .unicode_words()
        .next()
        .map(str::to_lowercase)
        .unwrap_or_default();
    match lang {
        "en" => matches!(
            first_word.as_str(),
            "before" | "after" | "until" | "till" | "prior"
        ),
        "de" => matches!(first_word.as_str(), "bevor" | "nachdem" | "ehe" | "bis"),
        "fr" => matches!(first_word.as_str(), "avant" | "après" | "jusqu"),
        "es" => matches!(first_word.as_str(), "antes" | "después" | "tras" | "hasta"),
        "it" => matches!(first_word.as_str(), "prima" | "dopo" | "fino"),
        "pt" => matches!(first_word.as_str(), "antes" | "depois" | "após" | "até"),
        "nl" => matches!(
            first_word.as_str(),
            "voordat" | "nadat" | "vóór" | "voor" | "na" | "tot"
        ),
        _ => false,
    }
}

fn split_for_subordination(sent: &str, lang: &str) -> Vec<String> {
    let mut comma_clauses = Vec::new();
    let mut cur = String::new();
    let chars: Vec<(usize, char)> = sent.char_indices().collect();
    for idx in 0..chars.len() {
        let (byte_pos, ch) = chars[idx];
        let prev = idx.checked_sub(1).map(|p| chars[p].1);
        let next = chars.get(idx + 1).map(|n| n.1);
        let comma_split = if ch == ','
            && !(prev.is_some_and(|p| p.is_ascii_digit())
                && next.is_some_and(|n| n.is_ascii_digit()))
        {
            let tail_after = &sent[byte_pos + ch.len_utf8()..];
            let tail_first = tail_after
                .trim_start()
                .unicode_words()
                .next()
                .map(str::to_lowercase)
                .unwrap_or_default();
            let tail_starts_coord = matches!(
                tail_first.as_str(),
                "and"
                    | "but"
                    | "while"
                    | "whereas"
                    | "und"
                    | "aber"
                    | "während"
                    | "sondern"
                    | "et"
                    | "mais"
                    | "y"
                    | "pero"
                    | "mientras"
                    | "e"
                    | "ma"
                    | "mentre"
                    | "mas"
                    | "porém"
                    | "enquanto"
                    | "en"
                    | "maar"
                    | "terwijl"
            );
            let keeps_fronted_subord = !cur.contains(',')
                && !tail_starts_coord
                && starts_with_temporal_subordinator(cur.trim_start(), lang);
            !starts_with_temporal_subordinator(tail_after, lang) && !keeps_fronted_subord
        } else {
            matches!(ch, '、' | '，')
        };
        if comma_split {
            if !cur.trim().is_empty() {
                comma_clauses.push(cur.trim().to_string());
            }
            cur.clear();
        } else {
            cur.push(ch);
        }
    }
    if !cur.trim().is_empty() {
        comma_clauses.push(cur.trim().to_string());
    }

    let coords: &[&str] = match lang {
        "en" => &["and", "but", "while", "whereas"],
        "de" => &["und", "aber", "während", "sondern"],
        "fr" => &["et", "mais"],
        "es" => &["y", "pero", "mientras"],
        "it" => &["e", "ma", "mentre"],
        "pt" => &["e", "mas", "porém", "enquanto"],
        "nl" => &["en", "maar", "terwijl"],
        _ => return comma_clauses,
    };
    let mut out = Vec::new();
    for clause in comma_clauses {
        let mut split_done = false;
        for c in coords {
            if let Some((l, r)) = split_on_phrase_boundary(&clause, c)
                && !extract_all_time_tokens(l, lang).is_empty()
                && !extract_all_time_tokens(r, lang).is_empty()
            {
                out.push(l.to_string());
                out.push(r.to_string());
                split_done = true;
                break;
            }
        }
        if !split_done {
            out.push(clause);
        }
    }
    out
}

fn extract_primary_clause_anchors(clause: &str, lang: &str) -> Vec<TemporalAnchor> {
    let times = extract_all_time_tokens(clause, lang);
    let non_dur_times: Vec<&TemporalToken> = times
        .iter()
        .filter(|t| !matches!(t.anchor, TemporalAnchor::Duration(_)))
        .collect();
    if !non_dur_times.is_empty() {
        let uniq: BTreeSet<TemporalAnchor> =
            non_dur_times.iter().map(|t| t.anchor.clone()).collect();
        if uniq.len() == 1 {
            return uniq.into_iter().collect();
        }
        let clocks: Vec<TemporalAnchor> = non_dur_times
            .iter()
            .filter(|t| matches!(t.anchor, TemporalAnchor::Clock(_)))
            .map(|t| t.anchor.clone())
            .collect();
        if clocks.len() == 1 {
            return clocks;
        }
        let dates: Vec<TemporalAnchor> = non_dur_times
            .iter()
            .filter(|t| matches!(t.anchor, TemporalAnchor::MonthDay(_)))
            .map(|t| t.anchor.clone())
            .collect();
        if dates.len() == 1 {
            return dates;
        }
    }
    let events = extract_schedule_event_tokens(clause, lang);
    let primary_events: Vec<TemporalAnchor> = events
        .iter()
        .filter(|e| !is_venue_or_vehicle_event(&e.key))
        .map(|e| e.anchor.clone())
        .collect();
    let uniq_primary: BTreeSet<TemporalAnchor> = primary_events.into_iter().collect();
    if uniq_primary.len() == 1 {
        return uniq_primary.into_iter().collect();
    }
    let uniq_events: BTreeSet<TemporalAnchor> = events.into_iter().map(|e| e.anchor).collect();
    if uniq_events.len() == 1 {
        return uniq_events.into_iter().collect();
    }
    if let Some(phase) = classify_activity_phase(clause, lang) {
        return vec![TemporalAnchor::Phase(phase)];
    }
    if times.len() == 1 {
        return vec![times[0].anchor.clone()];
    }
    Vec::new()
}

fn extract_clause_and_local_attachments(sent: &str, lang: &str, graph: &mut TemporalGraph) {
    let clauses = split_temporal_clauses(sent, lang);
    let mut rev_orig_by_kind: BTreeMap<u8, Vec<TemporalAnchor>> = BTreeMap::new();
    let mut rev_upd_by_kind: BTreeMap<u8, Vec<TemporalAnchor>> = BTreeMap::new();
    let mut phase_orig_by_kind: BTreeMap<u8, Vec<TemporalAnchor>> = BTreeMap::new();
    let mut phase_dest_by_kind: BTreeMap<u8, Vec<TemporalAnchor>> = BTreeMap::new();
    let mut past_copula_by_kind: BTreeMap<u8, Vec<TemporalAnchor>> = BTreeMap::new();

    for clause in &clauses {
        let times = extract_all_time_tokens(clause, lang);
        let events = extract_schedule_event_tokens(clause, lang);
        let action_events: Vec<&TemporalToken> = events
            .iter()
            .filter(|e| !is_venue_or_vehicle_event(&e.key))
            .collect();
        let venue_events: Vec<&TemporalToken> = events
            .iter()
            .filter(|e| is_venue_or_vehicle_event(&e.key))
            .collect();
        let phase = classify_activity_phase(clause, lang);
        let rev = classify_revision_order(clause, lang);

        let mut by_kind: BTreeMap<u8, Vec<&TemporalToken>> = BTreeMap::new();
        for t in &times {
            if let Some(k) = time_kind_tag(&t.anchor) {
                by_kind.entry(k).or_default().push(t);
            }
        }
        let has_multi_same_kind = by_kind.values().any(|v| v.len() >= 2);
        let single_kind_tokens: Vec<(u8, &TemporalToken)> = by_kind
            .iter()
            .filter(|&(&_, v)| v.len() == 1)
            .map(|(&k, v)| (k, v[0]))
            .collect();

        let bind_event_targets = |g: &mut TemporalGraph, t_anchor: &TemporalAnchor| {
            for ev in &action_events {
                g.add_relation(ev.anchor.clone(), t_anchor.clone(), TemporalOrder::CoOccurs);
            }
            if venue_events.len() == 1 {
                g.add_relation(
                    venue_events[0].anchor.clone(),
                    t_anchor.clone(),
                    TemporalOrder::CoOccurs,
                );
            }
        };

        if !has_multi_same_kind && !single_kind_tokens.is_empty() {
            let single_clock = single_kind_tokens
                .iter()
                .find(|(k, _)| *k == 0)
                .map(|(_, t)| t);
            if let Some(clock_tok) = single_clock {
                for &(k, q) in &single_kind_tokens {
                    if k != 0 {
                        graph.add_relation(
                            q.anchor.clone(),
                            clock_tok.anchor.clone(),
                            TemporalOrder::CoOccurs,
                        );
                    }
                }
            } else {
                let single_tod = single_kind_tokens
                    .iter()
                    .find(|(k, _)| *k == 5)
                    .map(|(_, t)| t);
                let single_dur = single_kind_tokens
                    .iter()
                    .find(|(k, _)| *k == 7)
                    .map(|(_, t)| t);
                let single_day = single_kind_tokens
                    .iter()
                    .find(|(k, _)| *k == 1)
                    .map(|(_, t)| t);
                let single_date = single_kind_tokens
                    .iter()
                    .find(|(k, _)| *k == 2)
                    .map(|(_, t)| t);
                if let Some(tod_tok) = single_tod {
                    for &(k, q) in &single_kind_tokens {
                        if matches!(k, 1..=4) {
                            graph.add_relation(
                                tod_tok.anchor.clone(),
                                q.anchor.clone(),
                                TemporalOrder::CoOccurs,
                            );
                        }
                    }
                    if let Some(dur_tok) = single_dur {
                        graph.add_relation(
                            tod_tok.anchor.clone(),
                            dur_tok.anchor.clone(),
                            TemporalOrder::CoOccurs,
                        );
                    }
                }
                if let (Some(day_tok), Some(date_tok)) = (single_day, single_date) {
                    graph.add_relation(
                        day_tok.anchor.clone(),
                        date_tok.anchor.clone(),
                        TemporalOrder::CoOccurs,
                    );
                }
                if let Some(dur_tok) = single_dur {
                    for &(k, q) in &single_kind_tokens {
                        if matches!(k, 1..=3) {
                            graph.add_relation(
                                q.anchor.clone(),
                                dur_tok.anchor.clone(),
                                TemporalOrder::CoOccurs,
                            );
                        }
                    }
                }
            }
            for &(k, tok) in &single_kind_tokens {
                let t_anchor = &tok.anchor;
                if let Some(p) = phase {
                    graph.add_relation(
                        TemporalAnchor::Phase(p),
                        t_anchor.clone(),
                        TemporalOrder::CoOccurs,
                    );
                    match p {
                        TemporalPhaseTag::Origin => {
                            phase_orig_by_kind
                                .entry(k)
                                .or_default()
                                .push(t_anchor.clone());
                        }
                        TemporalPhaseTag::Destination => {
                            phase_dest_by_kind
                                .entry(k)
                                .or_default()
                                .push(t_anchor.clone());
                        }
                    }
                }
                if let Some(r) = rev {
                    graph.add_relation(
                        TemporalAnchor::Revision(r),
                        t_anchor.clone(),
                        TemporalOrder::CoOccurs,
                    );
                    match r {
                        RevisionOrder::Original => {
                            rev_orig_by_kind
                                .entry(k)
                                .or_default()
                                .push(t_anchor.clone());
                        }
                        RevisionOrder::Updated => {
                            rev_upd_by_kind.entry(k).or_default().push(t_anchor.clone());
                        }
                    }
                } else if phase.is_none() && clause_has_past_copula(clause, lang) {
                    past_copula_by_kind
                        .entry(k)
                        .or_default()
                        .push(t_anchor.clone());
                }
                bind_event_targets(graph, t_anchor);
            }
        } else if times.len() >= 2 {
            let clocks: Vec<&TemporalToken> = by_kind.get(&0).cloned().unwrap_or_default();
            // Intra-clause local event/phase-to-time attachment!
            extract_intra_clause_bindings(clause, lang, &times, &events, graph);
            // Also bind a single clause-level qualifier/event/revision across a two-clock interval (`Morning session: 09:00-12:00`).
            if clocks.len() == 2 {
                for c in &clocks {
                    for &(k, q) in &single_kind_tokens {
                        if k != 0 {
                            graph.add_relation(
                                q.anchor.clone(),
                                c.anchor.clone(),
                                TemporalOrder::CoOccurs,
                            );
                        }
                    }
                    bind_event_targets(graph, &c.anchor);
                    if let Some(r) = rev {
                        graph.add_relation(
                            TemporalAnchor::Revision(r),
                            c.anchor.clone(),
                            TemporalOrder::CoOccurs,
                        );
                    }
                }
            }
        }
    }

    for kind in 0u8..8u8 {
        let mut rev_orig = rev_orig_by_kind.remove(&kind).unwrap_or_default();
        let rev_upd = rev_upd_by_kind.remove(&kind).unwrap_or_default();
        let past_cop = past_copula_by_kind.remove(&kind).unwrap_or_default();
        if rev_orig.is_empty() && past_cop.len() == 1 && rev_upd.len() == 1 {
            rev_orig.push(past_cop[0].clone());
        }
        if rev_orig.len() == 1 && rev_upd.len() == 1 && rev_orig[0] != rev_upd[0] {
            graph.add_relation(
                rev_orig[0].clone(),
                rev_upd[0].clone(),
                TemporalOrder::ShiftedFromTo,
            );
        }
        let phase_orig = phase_orig_by_kind.remove(&kind).unwrap_or_default();
        let phase_dest = phase_dest_by_kind.remove(&kind).unwrap_or_default();
        let eff_orig = if phase_orig.is_empty() {
            &rev_orig
        } else {
            &phase_orig
        };
        let eff_dest = if phase_dest.is_empty() {
            &rev_upd
        } else {
            &phase_dest
        };
        if eff_orig.len() == 1 && eff_dest.len() == 1 && eff_orig[0] != eff_dest[0] {
            graph.add_relation(
                eff_orig[0].clone(),
                eff_dest[0].clone(),
                TemporalOrder::Before,
            );
        }
    }
}

fn clause_has_past_copula(clause: &str, lang: &str) -> bool {
    if lang == "ja" {
        return clause.contains("だった") || clause.contains("でした");
    }
    let lower = clause.to_lowercase();
    lower.unicode_words().any(|w| {
        matches!(
            w,
            "was"
                | "were"
                | "war"
                | "waren"
                | "était"
                | "étaient"
                | "era"
                | "eran"
                | "estaba"
                | "estuvieron"
                | "fue"
                | "foi"
                | "estava"
        )
    })
}

fn extract_intra_clause_bindings(
    clause: &str,
    lang: &str,
    times: &[TemporalToken],
    events: &[TemporalToken],
    graph: &mut TemporalGraph,
) {
    // Only bind homogeneous time types when multiple times exist inside one clause.
    let mut target_times: Vec<&TemporalToken> = Vec::new();
    for kind in 0u8..8u8 {
        let same_kind: Vec<&TemporalToken> = times
            .iter()
            .filter(|t| time_kind_tag(&t.anchor) == Some(kind))
            .collect();
        if same_kind.len() >= 2 {
            target_times = same_kind;
            break;
        }
    }
    if target_times.is_empty() {
        target_times = times.iter().collect();
    }

    let action_events: Vec<TemporalToken> = events
        .iter()
        .filter(|e| !is_venue_or_vehicle_event(&e.key))
        .cloned()
        .collect();
    let active_events: &[TemporalToken] = if !action_events.is_empty() {
        &action_events
    } else {
        events
    };

    if lang == "ja" {
        for (i, t) in target_times.iter().enumerate() {
            let prev_t_end = i.checked_sub(1).map_or(0, |p| target_times[p].end);
            let next_t_start = target_times.get(i + 1).map_or(clause.len(), |n| n.start);
            let head = &clause[prev_t_end..t.start];
            let tail = &clause[t.end..next_t_start];

            // Topic-preceded `[Event]は/が [Time]`
            let topic_evs: Vec<&TemporalToken> = active_events
                .iter()
                .filter(|e| {
                    e.start >= prev_t_end
                        && e.end <= t.start
                        && clause[e.end..t.start]
                            .trim_start()
                            .starts_with(['は', 'が'])
                })
                .collect();
            if topic_evs.len() == 1 {
                graph.add_relation(
                    topic_evs[0].anchor.clone(),
                    t.anchor.clone(),
                    TemporalOrder::CoOccurs,
                );
                if let Some(p) = classify_activity_phase(head, "ja") {
                    graph.add_relation(
                        TemporalAnchor::Phase(p),
                        t.anchor.clone(),
                        TemporalOrder::CoOccurs,
                    );
                }
                continue;
            }

            // Shorthand `09:30発`, `14:05着`
            if tail.trim_start().starts_with('発') && !tail.trim_start().starts_with("発表") {
                graph.add_relation(
                    TemporalAnchor::Phase(TemporalPhaseTag::Origin),
                    t.anchor.clone(),
                    TemporalOrder::CoOccurs,
                );
                graph.add_relation(
                    TemporalAnchor::Event("ev:departure".into()),
                    t.anchor.clone(),
                    TemporalOrder::CoOccurs,
                );
                continue;
            }
            if tail.trim_start().starts_with('着') {
                graph.add_relation(
                    TemporalAnchor::Phase(TemporalPhaseTag::Destination),
                    t.anchor.clone(),
                    TemporalOrder::CoOccurs,
                );
                graph.add_relation(
                    TemporalAnchor::Event("ev:arrival".into()),
                    t.anchor.clone(),
                    TemporalOrder::CoOccurs,
                );
                continue;
            }
            let local_evs: Vec<&TemporalToken> = active_events
                .iter()
                .filter(|e| {
                    e.start >= t.end
                        && e.end <= next_t_start
                        && !clause[e.end..next_t_start]
                            .trim_start()
                            .starts_with(['は', 'が'])
                })
                .collect();
            if local_evs.len() == 1 {
                graph.add_relation(
                    local_evs[0].anchor.clone(),
                    t.anchor.clone(),
                    TemporalOrder::CoOccurs,
                );
            }
            let tail_before_next_topic = tail.split(['は', 'が']).next().unwrap_or(tail);
            if let Some(p) = classify_activity_phase(tail_before_next_topic, "ja") {
                graph.add_relation(
                    TemporalAnchor::Phase(p),
                    t.anchor.clone(),
                    TemporalOrder::CoOccurs,
                );
            }
        }
        return;
    }

    // Head-initial languages: pair local event/phase anchors to nearest adjacent time within window.
    if active_events.len() >= 2 && active_events.len() == target_times.len() {
        for t in &target_times {
            let mut best_ev: Option<(&TemporalToken, usize)> = None;
            let mut second_dist = usize::MAX;
            for ev in active_events {
                let dist = if ev.end <= t.start {
                    let gap = &clause[ev.end..t.start];
                    if gap.contains([',', ';']) {
                        continue;
                    }
                    let raw_dist = t.start - ev.end;
                    if gap.unicode_words().count() <= 1 {
                        raw_dist.min(1)
                    } else {
                        raw_dist
                    }
                } else if t.end <= ev.start {
                    let gap = &clause[t.end..ev.start];
                    if gap.contains([',', ';']) {
                        continue;
                    }
                    // Post-time events only attach tightly (`[Time] [Event]` modifier) and yield to prepositional `[Event] [prep] [Time]`.
                    if gap.unicode_words().count() <= 1 {
                        (ev.start - t.end) + 2
                    } else {
                        continue;
                    }
                } else {
                    0
                };
                match best_ev {
                    None => best_ev = Some((ev, dist)),
                    Some((_, bd)) if dist < bd => {
                        second_dist = bd;
                        best_ev = Some((ev, dist));
                    }
                    Some((_, _)) => {
                        second_dist = second_dist.min(dist);
                    }
                }
            }
            if let Some((ev, bd)) = best_ev
                && bd < second_dist
            {
                graph.add_relation(ev.anchor.clone(), t.anchor.clone(), TemporalOrder::CoOccurs);
            }
        }
    }

    // Also detect single-clause dual-phase or asymmetric anchored phrases like
    // "The train leaving at 09:30 arrives at 14:05." or "The 09:30 train arrives at 14:05."
    if target_times.len() == 2 {
        let mid_start = target_times[0].end;
        let mid_end = target_times[1].start;
        let left_seg = &clause[..target_times[0].start];
        let mid_seg = &clause[mid_start..mid_end];
        let right_seg = &clause[target_times[1].end..];

        let p0 = classify_activity_phase(left_seg, lang);
        let p1 = classify_activity_phase(mid_seg, lang)
            .or_else(|| classify_activity_phase(right_seg, lang));
        match (p0, p1) {
            (Some(a), Some(b)) if a != b => {
                graph.add_relation(
                    TemporalAnchor::Phase(a),
                    target_times[0].anchor.clone(),
                    TemporalOrder::CoOccurs,
                );
                graph.add_relation(
                    TemporalAnchor::Phase(b),
                    target_times[1].anchor.clone(),
                    TemporalOrder::CoOccurs,
                );
            }
            (None, Some(TemporalPhaseTag::Destination)) => {
                let has_prenominal_vehicle = events.iter().any(|ev| {
                    matches!(
                        ev.key.as_str(),
                        "ev:train" | "ev:flight" | "ev:bus" | "ev:ferry" | "ev:tram"
                    ) && ev.start >= target_times[0].end
                        && ev.end <= target_times[1].start
                        && clause[target_times[0].end..ev.start]
                            .unicode_words()
                            .count()
                            <= 2
                });
                if has_prenominal_vehicle {
                    graph.add_relation(
                        TemporalAnchor::Phase(TemporalPhaseTag::Origin),
                        target_times[0].anchor.clone(),
                        TemporalOrder::CoOccurs,
                    );
                    graph.add_relation(
                        TemporalAnchor::Phase(TemporalPhaseTag::Destination),
                        target_times[1].anchor.clone(),
                        TemporalOrder::CoOccurs,
                    );
                }
            }
            _ => {}
        }
    }
}

pub(crate) fn split_temporal_clauses(text: &str, lang: &str) -> Vec<String> {
    let base = split_clauses_with_coordinators(text, lang);
    let splits: &[&str] = match lang {
        "en" => &[
            " before ",
            " after ",
            " followed by ",
            " prior to ",
            " whereas ",
            " while ",
            " when ",
            " once ",
        ],
        "de" => &[
            " bevor ",
            " vor ",
            " nachdem ",
            " danach ",
            " anschließend ",
            " während ",
            " wenn ",
            " sobald ",
        ],
        "fr" => &[
            " tandis que ",
            " alors que ",
            " pendant que ",
            " avant de ",
            " avant ",
            " après ",
            " ensuite ",
            " quand ",
            " lorsque ",
        ],
        "es" => &[
            " mientras que ",
            " antes de ",
            " antes ",
            " después de ",
            " después ",
            " cuando ",
        ],
        "it" => &[
            " prima di ",
            " prima ",
            " dopo ",
            " in seguito ",
            " mentre ",
            " quando ",
        ],
        "pt" => &[
            " antes de ",
            " antes ",
            " depois de ",
            " depois ",
            " em seguida ",
            " enquanto ",
            " quando ",
        ],
        "nl" => &[
            " voordat ",
            " vóór ",
            " voor ",
            " nadat ",
            " daarna ",
            " vervolgens ",
            " terwijl ",
            " wanneer ",
        ],
        _ => &[],
    };
    let mut out = Vec::new();
    for clause in base {
        let clocks = extract_clock_tokens_in_lang(&clause, Some(lang));
        let days = extract_weekday_tokens(&clause);
        let dates = extract_month_day_tokens(&clause, lang);
        let months = extract_month_tokens(&clause);

        let split_kind: Option<u8> = if clocks.len() == 2 {
            Some(0)
        } else if days.len() == 2 {
            Some(1)
        } else if dates.len() == 2 {
            Some(2)
        } else if months.len() == 2 {
            Some(3)
        } else {
            None
        };
        let count_of_kind = |sub: &str, kind: u8| -> usize {
            match kind {
                0 => extract_clock_tokens_in_lang(sub, Some(lang)).len(),
                1 => extract_weekday_tokens(sub).len(),
                2 => extract_month_day_tokens(sub, lang).len(),
                _ => extract_month_tokens(sub).len(),
            }
        };

        let mut split_done = false;
        if let Some(kind) = split_kind {
            if lang == "ja" {
                let toks = match kind {
                    0 => &clocks,
                    1 => &days,
                    2 => &dates,
                    _ => &months,
                };
                let (t0, t1) = (&toks[0], &toks[1]);
                let between = &clause[t0.end..t1.start];
                // Split `[Ev1は][T1]で[Ev2は][T2]`
                if between.starts_with('で') && between['で'.len_utf8()..].contains(['は', 'が'])
                {
                    let cut = t0.end + 'で'.len_utf8();
                    let left = clause[..cut].trim();
                    let right = clause[cut..].trim();
                    if !left.is_empty() && !right.is_empty() {
                        out.push(left.to_string());
                        out.push(right.to_string());
                        split_done = true;
                    }
                }
                if !split_done {
                    for marker in [
                        "して",
                        "されて",
                        "され",
                        "出し",
                        "発し",
                        "着し",
                        "まり",
                        "開き",
                        "始し",
                        "了し",
                        "閉館し",
                        "終了し",
                        "到着し",
                        "出発し",
                        "発車し",
                        "離陸し",
                        "着陸し",
                        "終わり",
                    ] {
                        if let Some(rel) = between.find(marker) {
                            let cut = t0.end + rel + marker.len();
                            let left = clause[..cut].trim();
                            let right = clause[cut..].trim();
                            if !left.is_empty() && !right.is_empty() {
                                out.push(left.to_string());
                                out.push(right.to_string());
                                split_done = true;
                                break;
                            }
                        }
                    }
                }
                if !split_done {
                    // Any Kanji/Katakana stem + `し` inside `between` (e.g. `搭乗し`, `発行し`, `チェックインし`)
                    let bchars: Vec<(usize, char)> = between.char_indices().collect();
                    for idx in 1..bchars.len() {
                        let (pos, ch) = bchars[idx];
                        let prev_ch = bchars[idx - 1].1;
                        let next_ch = bchars.get(idx + 1).map(|x| x.1);
                        let is_stem = ('\u{4E00}'..='\u{9FFF}').contains(&prev_ch)
                            || ('\u{30A1}'..='\u{30FA}').contains(&prev_ch)
                            || prev_ch == 'ン';
                        if ch == 'し'
                            && is_stem
                            && !matches!(next_ch, Some('か' | 'な' | 'ま' | 'た' | 'ば'))
                        {
                            let cut = t0.end + pos + ch.len_utf8();
                            let left = clause[..cut].trim();
                            let right = clause[cut..].trim();
                            if !left.is_empty() && !right.is_empty() {
                                out.push(left.to_string());
                                out.push(right.to_string());
                                split_done = true;
                                break;
                            }
                        }
                    }
                }
            } else {
                let lower = clause.to_lowercase();
                for sep in splits {
                    if let Some(pos) = lower.find(sep)
                        && clause.is_char_boundary(pos)
                        && clause.is_char_boundary(pos + 1)
                    {
                        let left = clause[..pos].trim();
                        let right = clause[pos + 1..].trim();
                        if count_of_kind(left, kind) == 1 && count_of_kind(right, kind) == 1 {
                            out.push(left.to_string());
                            out.push(right.to_string());
                            split_done = true;
                            break;
                        }
                    }
                }
            }
        }
        if split_done {
            continue;
        }
        out.push(clause);
    }
    out
}

fn should_split_at_comma(left: &str, right_tail: &str, lang: &str) -> bool {
    let left_t = left.trim();
    if left_t.is_empty() {
        return false;
    }
    let right_preview = right_tail
        .split([';', '；', '!', '！', '?', '？', '\n', '。', ',', '、', '，'])
        .next()
        .unwrap_or_default()
        .trim();
    if right_preview.is_empty() {
        return true;
    }
    let right_first_word = right_preview.unicode_words().next().unwrap_or_default();
    if right_first_word.len() == 4
        && right_first_word.bytes().all(|b| b.is_ascii_digit())
        && let Ok(yr) = right_first_word.parse::<u32>()
        && (1900..=2100).contains(&yr)
        && !extract_month_day_tokens(left_t, lang).is_empty()
    {
        return false;
    }
    let left_times = extract_all_time_tokens(left_t, lang);
    if !left_times.is_empty()
        && extract_schedule_event_tokens(left_t, lang).is_empty()
        && classify_activity_phase(left_t, lang).is_none()
    {
        let covered_bytes: usize = left_times
            .iter()
            .map(|t| t.end.saturating_sub(t.start))
            .sum();
        let non_time_words = left_t
            .unicode_word_indices()
            .filter(|(off, _)| !left_times.iter().any(|t| *off >= t.start && *off < t.end))
            .count();
        let right_times = extract_all_time_tokens(right_preview, lang);
        if (non_time_words <= 2 || (right_times.is_empty() && non_time_words <= 4))
            && covered_bytes > 0
        {
            let same_kind = |pred: fn(&TemporalAnchor) -> bool| {
                left_times.iter().any(|t| pred(&t.anchor))
                    && right_times.iter().any(|t| pred(&t.anchor))
            };
            let shares_category = same_kind(|a| matches!(a, TemporalAnchor::Clock(_)))
                || same_kind(|a| matches!(a, TemporalAnchor::Weekday(_)))
                || same_kind(|a| matches!(a, TemporalAnchor::MonthDay(_)))
                || same_kind(|a| matches!(a, TemporalAnchor::Month(_)))
                || same_kind(|a| matches!(a, TemporalAnchor::Year(_)))
                || same_kind(|a| matches!(a, TemporalAnchor::RelativeDay(_)))
                || same_kind(|a| matches!(a, TemporalAnchor::TimeOfDay(_)))
                || same_kind(|a| matches!(a, TemporalAnchor::Duration(_)));
            if !shares_category {
                return false;
            }
        }
    }
    true
}

pub(crate) fn split_clauses_with_coordinators(text: &str, lang: &str) -> Vec<String> {
    let mut hard_clauses = Vec::new();
    let mut current = String::new();
    let chars: Vec<(usize, char)> = text.char_indices().collect();

    for idx in 0..chars.len() {
        let (byte_pos, ch) = chars[idx];
        let prev = idx.checked_sub(1).map(|p| chars[p].1);
        let next = chars.get(idx + 1).map(|n| n.1);

        let hard_punct = matches!(ch, ';' | '；' | '!' | '！' | '?' | '？' | '\n' | '。');
        let sentence_period = ch == '.' && is_sentence_period(text, byte_pos, prev, next);

        if hard_punct || sentence_period {
            if !current.trim().is_empty() {
                hard_clauses.push(current.trim().to_string());
            }
            current.clear();
            continue;
        }
        current.push(ch);
    }
    if !current.trim().is_empty() {
        hard_clauses.push(current.trim().to_string());
    }

    let coordinators: &[&str] = match lang {
        "en" => &["and", "but", "while", "whereas", "then"],
        "de" => &["und", "aber", "während", "sondern", "dann"],
        "fr" => &["et", "mais", "alors", "puis"],
        "es" => &["y", "pero", "mientras", "luego"],
        "it" => &["e", "ma", "mentre", "poi"],
        "pt" => &["e", "mas", "porém", "enquanto", "depois"],
        "nl" => &["en", "maar", "terwijl", "daarna"],
        _ => &[],
    };

    let coord_clauses: Vec<String> = if coordinators.is_empty() {
        hard_clauses
    } else {
        let mut mid = Vec::new();
        for clause in hard_clauses {
            let mut buf = String::new();
            for tok in clause.split_whitespace() {
                let clean = tok.to_lowercase();
                if coordinators.contains(&clean.as_str()) {
                    if !buf.trim().is_empty() {
                        mid.push(buf.trim().to_string());
                        buf.clear();
                    }
                } else {
                    if !buf.is_empty() {
                        buf.push(' ');
                    }
                    buf.push_str(tok);
                }
            }
            if !buf.trim().is_empty() {
                mid.push(buf.trim().to_string());
            }
        }
        mid
    };

    let mut out = Vec::new();
    for clause in coord_clauses {
        let cchars: Vec<(usize, char)> = clause.char_indices().collect();
        let mut cur = String::new();
        for idx in 0..cchars.len() {
            let (bp, ch) = cchars[idx];
            let prev = idx.checked_sub(1).map(|p| cchars[p].1);
            let next = cchars.get(idx + 1).map(|n| n.1);
            let is_comma = matches!(ch, ',' | '、' | '，')
                && !(ch == ','
                    && prev.is_some_and(|p| p.is_ascii_digit())
                    && next.is_some_and(|n| n.is_ascii_digit()));
            if is_comma && should_split_at_comma(&cur, &clause[bp + ch.len_utf8()..], lang) {
                if !cur.trim().is_empty() {
                    out.push(cur.trim().to_string());
                }
                cur.clear();
            } else {
                cur.push(ch);
            }
        }
        if !cur.trim().is_empty() {
            out.push(cur.trim().to_string());
        }
    }
    out
}

fn strip_latin_elision(word: &str) -> &str {
    for prefix in [
        "dall'", "dall’", "dell'", "dell’", "nell'", "nell’", "sull'", "sull’", "coll'", "coll’",
        "all'", "all’", "qu'", "qu’", "un'", "un’", "l'", "l’", "d'", "d’", "s'", "s’", "n'", "n’",
        "c'", "c’", "j'", "j’", "m'", "m’", "t'", "t’",
    ] {
        if let Some(rest) = word
            .get(..prefix.len())
            .filter(|p| p.eq_ignore_ascii_case(prefix))
            .map(|_| &word[prefix.len()..])
            && !rest.is_empty()
        {
            return rest;
        }
    }
    word
}

pub(crate) fn classify_activity_phase(clause: &str, lang: &str) -> Option<TemporalPhaseTag> {
    if lang == "ja" {
        let origin_early = ["夜明け", "早朝", "朝", "朝食"]
            .iter()
            .any(|p| clause.contains(p));
        let origin = origin_early
            || [
                "出発",
                "発車",
                "開館",
                "開店",
                "開場",
                "開演",
                "開始",
                "開く",
                "開き",
                "開通",
                "公開",
                "始発",
                "離陸",
                "出航",
                "往路",
                "搭乗",
                "乗車",
                "乗船",
                "入場",
                "受付開始",
                "販売開始",
                "チェックイン",
                "発行",
                "交付",
                "発券",
                "有効開始",
                "適用開始",
                "発効",
                "集荷",
                "受取",
                "受け取り",
                "午前",
            ]
            .iter()
            .any(|p| clause.contains(p));
        let dest = [
            "到着",
            "終着",
            "閉館",
            "閉店",
            "閉場",
            "閉演",
            "閉鎖",
            "閉まる",
            "閉まり",
            "終了",
            "終電",
            "着陸",
            "入港",
            "復路",
            "帰着",
            "降車",
            "下船",
            "退室",
            "退館",
            "退去",
            "チェックアウト",
            "失効",
            "満了",
            "有効期限",
            "期限",
            "締切",
            "締め切り",
            "配達",
            "配送",
            "納品",
            "お届け",
            "夕方",
            "午後",
            "夕食",
            "深夜",
            "夜間",
        ]
        .iter()
        .any(|p| clause.contains(p))
            || (!origin_early && (clause.contains('夜') || clause.contains('晩')));
        return match (origin, dest) {
            (true, false) => Some(TemporalPhaseTag::Origin),
            (false, true) => Some(TemporalPhaseTag::Destination),
            _ => None,
        };
    }

    let lower = clause.to_lowercase();
    let raw_words: Vec<&str> = lower.unicode_words().collect();
    let words: Vec<&str> = raw_words.iter().map(|w| strip_latin_elision(w)).collect();
    let has_any = |list: &[&str]| words.iter().any(|w| list.contains(w));
    let has_phrase = |list: &[&str]| {
        list.iter()
            .any(|p| find_phrase_boundary_from(&lower, p, 0).is_some())
    };

    let valid_from_phrase = has_phrase(&[
        "valid from",
        "valid starting",
        "valid as of",
        "effective from",
        "effective as of",
        "effective on",
        "takes effect",
        "comes into force",
        "gültig ab",
        "wirksam ab",
        "in kraft",
        "valable à partir",
        "valable dès",
        "valide à partir",
        "valide dès",
        "entre en vigueur",
        "válido desde",
        "válida desde",
        "válido a partir",
        "válida a partir",
        "entra en vigor",
        "valido dal",
        "valido da",
        "valida dal",
        "valido a partire",
        "entra in vigore",
        "válido desde",
        "válido a partir",
        "entra em vigor",
        "geldig vanaf",
        "geldig per",
        "treedt in werking",
    ]);
    let valid_until_phrase = has_phrase(&[
        "valid until",
        "valid through",
        "valid thru",
        "valid till",
        "valid to",
        "effective until",
        "effective through",
        "gültig bis",
        "valable jusqu",
        "valide jusqu",
        "válido hasta",
        "válida hasta",
        "valido fino",
        "valida fino",
        "válido até",
        "válida até",
        "geldig tot",
    ]);

    let origin_core = valid_from_phrase
        || has_any(&[
            "leave",
            "leaves",
            "left",
            "leaving",
            "depart",
            "departs",
            "departed",
            "departing",
            "departure",
            "abfahrend",
            "partant",
            "saliendo",
            "partendo",
            "partindo",
            "vertrekkend",
            "starting",
            "commençant",
            "takeoff",
            "pickup",
            "checkin",
            "outbound",
            "dawn",
            "sunrise",
            "breakfast",
            "abfährt",
            "abfahrt",
            "abfahren",
            "abflug",
            "abgeflogen",
            "abgereist",
            "abreise",
            "frühstück",
            "hinfahrt",
            "hinflug",
            "hinreise",
            "einstieg",
            "start",
            "starts",
            "started",
            "startet",
            "gestartet",
            "begin",
            "begins",
            "began",
            "begun",
            "beginnt",
            "beginn",
            "begonnen",
            "anfang",
            "angefangen",
            "partir",
            "départ",
            "parti",
            "partie",
            "décollage",
            "ouverture",
            "ouvert",
            "ouverte",
            "salir",
            "salida",
            "salido",
            "apertura",
            "abierto",
            "abierta",
            "madrugada",
            "desayuno",
            "parte",
            "partenza",
            "partito",
            "partita",
            "andata",
            "colazione",
            "apertura",
            "aperto",
            "aperta",
            "partida",
            "saída",
            "sair",
            "saiu",
            "abertura",
            "aberto",
            "aberta",
            "início",
            "vertrekt",
            "vertrek",
            "vertrokken",
            "vertrok",
            "opening",
            "geopend",
            "instappen",
            "heenreis",
            "ontbijt",
            "commence",
            "commencé",
            "empieza",
            "empezó",
            "empezado",
            "comienza",
            "comenzó",
            "comenzado",
            "inizia",
            "iniziato",
            "comincia",
            "cominciato",
            "começa",
            "começou",
            "começado",
            "begint",
            "begon",
            "open",
            "opens",
            "opened",
            "öffnet",
            "geöffnet",
            "eröffnung",
            "eröffnet",
            "ouvre",
            "abre",
            "apre",
            "opent",
            "board",
            "boarding",
            "boards",
            "boarded",
            "einsteigen",
            "embarque",
            "embarquement",
            "embarqué",
            "embarquée",
            "embarcado",
            "imbarco",
            "imbarcato",
            "embark",
            "embarks",
            "embarked",
            "sail",
            "sails",
            "sailed",
            "zarpa",
            "salpa",
            "décolle",
            "décollé",
            "despega",
            "despegó",
            "decolla",
            "decollato",
            "decola",
            "decolou",
            "opstijgen",
            "allume",
            "enciende",
            "accende",
            "déverrouille",
            "desbloquea",
            "sblocca",
            "desbloqueia",
            "ontgrendelt",
            "unlock",
            "unlocks",
            "unlocked",
            "entriegelt",
            "aufsperrt",
            "enable",
            "enables",
            "enabled",
            "aktiviert",
            "active",
            "activa",
            "attiva",
            "ativa",
            "activeert",
            "activate",
            "activates",
            "activated",
            "resumes",
            "resumed",
            "reprend",
            "reanuda",
            "riprende",
            "retoma",
            "hervat",
            "unterschreiben",
            "issued",
            "issuance",
            "ausgestellt",
            "ausstellung",
            "ausgabe",
            "ausgegeben",
            "erstellt",
            "émis",
            "émise",
            "émission",
            "délivré",
            "délivrée",
            "délivrance",
            "emitido",
            "emitida",
            "emisión",
            "emesso",
            "emessa",
            "emissione",
            "rilasciato",
            "rilasciata",
            "rilascio",
            "emissão",
            "uitgegeven",
            "uitgifte",
            "afgegeven",
            "afgifte",
            "abholung",
            "abgeholt",
            "abholen",
            "retrait",
            "retiré",
            "retirée",
            "recogida",
            "recogido",
            "ritiro",
            "ritirato",
            "recolha",
            "retirada",
            "retirado",
            "ophalen",
            "opgehaald",
            "afhalen",
            "afgehaald",
            "enregistrement",
            "enregistré",
            "facturación",
            "einchecken",
            "eingecheckt",
            "inchecken",
            "ingecheckt",
            "launch",
            "launched",
        ])
        || (lang == "fr" && has_any(&["part", "aller"]))
        || (lang == "es" && has_any(&["sale", "ida"]))
        || (lang == "pt" && has_any(&["ida"]))
        || (lang == "en" && has_any(&["earliest", "resume"]))
        || has_phrase(&[
            "check-in",
            "check in",
            "checks in",
            "checked in",
            "pick-up",
            "pick up",
            "picks up",
            "picked up",
            "take-off",
            "take off",
            "takes off",
            "took off",
            "sets sail",
            "set sail",
            "logs in",
            "log in",
            "logged in",
            "signs in",
            "sign in",
            "signed in",
            "turns on",
            "turn on",
            "turned on",
            "switches on",
            "switch on",
            "switched on",
            "powers on",
            "power on",
            "powered on",
        ])
        || (lang == "de"
            && ((has_any(&[
                "fährt", "fuhr", "hebt", "hob", "legt", "holt", "flogen", "reist",
            ]) && has_any(&["ab"]))
                || (has_any(&["fängt", "fing"]) && has_any(&["an"]))
                || (has_any(&["checkt", "checkte", "schaltet", "steigt"]) && has_any(&["ein"]))
                || (has_any(&["meldet", "meldete"]) && has_any(&["an"]))
                || (has_any(&["schließt", "schloss"]) && has_any(&["auf"]))))
        || (lang == "nl"
            && ((has_any(&["stijgt", "steeg", "haalt"]) && has_any(&["op"]))
                || (has_any(&["haalt"]) && has_any(&["af"]))
                || (has_any(&["checkt", "stapt"]) && has_any(&["in"]))
                || (has_any(&["vaart"]) && has_any(&["uit"]))
                || (has_any(&["zet", "schakelt", "meldt"]) && has_any(&["aan"]))));

    let dest_core = valid_until_phrase
        || has_any(&[
            "arrive",
            "arrives",
            "arrived",
            "arriving",
            "arrival",
            "ankommend",
            "arrivant",
            "llegando",
            "arrivando",
            "chegando",
            "aankomend",
            "ending",
            "finissant",
            "checkout",
            "dropoff",
            "touchdown",
            "inbound",
            "dusk",
            "sunset",
            "midnight",
            "dinner",
            "supper",
            "ankommt",
            "ankunft",
            "angekommen",
            "angereist",
            "anreise",
            "rückfahrt",
            "rückflug",
            "rückkehr",
            "zurückgekehrt",
            "ausstieg",
            "mitternacht",
            "abendessen",
            "reach",
            "reaches",
            "reached",
            "arriver",
            "arrivée",
            "arrivé",
            "fermeture",
            "fermé",
            "fermée",
            "clôture",
            "clôturé",
            "retour",
            "dîner",
            "minuit",
            "llega",
            "llegada",
            "llegado",
            "cierre",
            "cerrado",
            "cerrada",
            "finaliza",
            "finalizado",
            "regreso",
            "vuelta",
            "cena",
            "medianoche",
            "arriva",
            "arrivo",
            "arrivato",
            "arrivata",
            "chiusura",
            "chiuso",
            "chiusa",
            "ritorno",
            "mezzanotte",
            "chega",
            "chegada",
            "chegado",
            "fechamento",
            "fechado",
            "fechada",
            "encerramento",
            "encerrado",
            "retorno",
            "volta",
            "jantar",
            "desembarque",
            "aankomst",
            "aangekomen",
            "sluiting",
            "gesloten",
            "terugkeer",
            "terugkomst",
            "terugreis",
            "teruggekeerd",
            "diner",
            "middernacht",
            "end",
            "ends",
            "ended",
            "endet",
            "beendet",
            "eindigt",
            "geëindigd",
            "beëindigd",
            "finish",
            "finishes",
            "finished",
            "fini",
            "termine",
            "terminé",
            "terminée",
            "termina",
            "terminado",
            "terminato",
            "finisce",
            "finito",
            "finita",
            "close",
            "closes",
            "closed",
            "schließt",
            "geschlossen",
            "schließung",
            "ferme",
            "cierra",
            "chiude",
            "fecha",
            "sluit",
            "land",
            "lands",
            "landed",
            "landet",
            "landete",
            "gelandet",
            "landung",
            "atterrissage",
            "atterrit",
            "atterri",
            "aterrizaje",
            "aterriza",
            "aterrizado",
            "atterraggio",
            "atterra",
            "atterrato",
            "aterrissagem",
            "aterra",
            "aterrissou",
            "landt",
            "landde",
            "geland",
            "stop",
            "stops",
            "stopped",
            "hält",
            "stoppt",
            "arrête",
            "ferma",
            "stopt",
            "dock",
            "docks",
            "docked",
            "accoste",
            "atraca",
            "attracca",
            "expire",
            "expires",
            "expired",
            "expiry",
            "expiration",
            "verfällt",
            "verfall",
            "verfallsdatum",
            "ablauf",
            "ablaufdatum",
            "abgelaufen",
            "expiré",
            "expirée",
            "caduca",
            "caducado",
            "caducidad",
            "vence",
            "vencido",
            "vencimiento",
            "scade",
            "scaduto",
            "scaduta",
            "scadenza",
            "expira",
            "expirado",
            "expiração",
            "validade",
            "verloopt",
            "verlopen",
            "vervaldatum",
            "verstreken",
            "deadline",
            "deadlines",
            "frist",
            "abgabefrist",
            "échéance",
            "plazo",
            "prazo",
            "uiterste",
            "delivery",
            "deliver",
            "delivered",
            "lieferung",
            "geliefert",
            "zustellung",
            "zugestellt",
            "livraison",
            "livré",
            "livrée",
            "entrega",
            "entregado",
            "entregue",
            "consegna",
            "consegnato",
            "levering",
            "afgeleverd",
            "bezorging",
            "bezorgd",
            "auschecken",
            "ausgecheckt",
            "uitchecken",
            "uitgecheckt",
            "éteint",
            "spegne",
            "lock",
            "locks",
            "locked",
            "verriegelt",
            "verschließt",
            "vergrendelt",
            "verrouille",
            "bloquea",
            "blocca",
            "tranca",
            "disable",
            "disables",
            "disabled",
            "deactivates",
            "deactivated",
            "deactivate",
            "deaktiviert",
            "désactive",
            "desactiva",
            "disattiva",
            "desativa",
            "deactiveert",
            "pause",
            "pauses",
            "paused",
            "pausiert",
            "suspend",
            "suspends",
            "suspended",
            "suspendiert",
            "suspendu",
            "suspende",
            "sospende",
        ])
        || (lang == "en" && has_any(&["due", "latest"]))
        || has_phrase(&[
            "check-out",
            "check out",
            "checks out",
            "checked out",
            "drop-off",
            "drop off",
            "drops off",
            "dropped off",
            "date limite",
            "fecha límite",
            "due date",
            "logs out",
            "log out",
            "logged out",
            "signs out",
            "sign out",
            "signed out",
            "turns off",
            "turn off",
            "turned off",
            "switches off",
            "switch off",
            "switched off",
            "powers off",
            "power off",
            "powered off",
            "shuts down",
            "shut down",
            "schließt ab",
            "sperrt ab",
        ])
        || (lang == "de"
            && ((has_any(&["komm", "kommt", "kam", "legt", "reist"]) && has_any(&["an"]))
                || (has_any(&["checkt", "checkte", "schaltet", "steigt"]) && has_any(&["aus"]))
                || (has_any(&["meldet", "läuft", "schließt", "gibt"]) && has_any(&["ab"]))
                || (has_any(&["hört"]) && has_any(&["auf"]))
                || (has_any(&["stellt", "liefert"]) && has_any(&["zu", "aus"]))
                || (has_any(&["kehrt", "kommt"]) && has_any(&["zurück"]))
                || (has_any(&["fährt"]) && has_any(&["herunter"]))))
        || (lang == "nl"
            && ((has_any(&["kom", "komt", "kwam", "meert"]) && has_any(&["aan"]))
                || (has_any(&["checkt", "stapt", "zet", "schakelt"]) && has_any(&["uit"]))
                || (has_any(&["zet", "meldt", "sluit", "geeft", "levert"]) && has_any(&["af"]))
                || (has_any(&["keer", "keert", "keerde", "komt"]) && has_any(&["terug"]))));

    let (origin, dest) = if origin_core || dest_core {
        (origin_core, dest_core)
    } else {
        let origin_tod = has_any(&[
            "morning",
            "morgens",
            "vormittags",
            "vormittag",
            "matin",
            "matinée",
            "mattina",
            "mattino",
            "manhã",
            "ochtend",
            "ochtends",
            "voormiddag",
        ]);
        let dest_tod = has_any(&[
            "afternoon",
            "tonight",
            "night",
            "nacht",
            "nuit",
            "tarde",
            "noche",
            "notte",
            "noite",
            "middag",
            "namiddag",
            "evening",
            "abends",
            "abend",
            "nachmittags",
            "nachmittag",
            "soir",
            "soirée",
            "sera",
            "serata",
            "avond",
            "avonds",
        ]);
        (origin_tod, dest_tod)
    };

    match (origin, dest) {
        (true, false) => Some(TemporalPhaseTag::Origin),
        (false, true) => Some(TemporalPhaseTag::Destination),
        _ => None,
    }
}

pub(crate) fn classify_revision_order(clause: &str, lang: &str) -> Option<RevisionOrder> {
    if lang == "ja" {
        let orig = [
            "最初",
            "当初",
            "以前",
            "もともと",
            "元々",
            "元は",
            "従来",
            "これまで",
            "かつて",
            "変更前",
            "旧",
        ]
        .iter()
        .any(|p| clause.contains(p));
        let upd = [
            "最後",
            "最終",
            "現在",
            "今は",
            "今回",
            "改め",
            "変更後",
            "新しい",
            "新たな",
        ]
        .iter()
        .any(|p| clause.contains(p))
            || (is_shift_predicate(clause, "ja")
                && (clause.contains('に') || clause.contains('へ'))
                && !clause.contains("から"));
        return match (orig, upd) {
            (true, false) => Some(RevisionOrder::Original),
            (false, true) => Some(RevisionOrder::Updated),
            _ => None,
        };
    }

    let lower = clause.to_lowercase();
    let words: Vec<&str> = lower.unicode_words().map(strip_latin_elision).collect();
    let has_any = |list: &[&str]| words.iter().any(|w| list.contains(w));

    let orig = has_any(&[
        "earliest",
        "initial",
        "initially",
        "original",
        "originally",
        "previously",
        "formerly",
        "first",
        "earlier",
        "old",
        "previous",
        "prior",
        "former",
        "erste",
        "ersten",
        "zunächst",
        "ursprünglich",
        "zuvor",
        "früher",
        "frühestens",
        "alt",
        "alte",
        "alten",
        "bisherige",
        "vorherige",
        "frühere",
        "premier",
        "première",
        "initialement",
        "auparavant",
        "précédemment",
        "ancien",
        "ancienne",
        "précédent",
        "primero",
        "primera",
        "inicialmente",
        "originalmente",
        "anteriormente",
        "antiguo",
        "antigua",
        "anterior",
        "previo",
        "primo",
        "prima",
        "inizialmente",
        "originariamente",
        "vecchio",
        "vecchia",
        "precedente",
        "primeiro",
        "primeira",
        "antigo",
        "antiga",
        "eerste",
        "aanvankelijk",
        "oorspronkelijk",
        "voorheen",
        "oud",
        "oude",
        "vorig",
        "vorige",
        "eerdere",
    ]);
    let upd = has_any(&[
        "latest",
        "last",
        "second",
        "final",
        "finally",
        "now",
        "currently",
        "presently",
        "later",
        "subsequently",
        "afterwards",
        "updated",
        "revised",
        "rescheduled",
        "new",
        "später",
        "spätestens",
        "zweite",
        "zweiten",
        "letzte",
        "letzten",
        "schließlich",
        "jetzt",
        "nun",
        "aktuell",
        "neu",
        "neue",
        "neuen",
        "deuxième",
        "seconde",
        "enfin",
        "dernier",
        "dernière",
        "maintenant",
        "désormais",
        "actuellement",
        "nouveau",
        "nouvelle",
        "actuel",
        "segundo",
        "segunda",
        "finalmente",
        "último",
        "última",
        "ahora",
        "actualmente",
        "nuevo",
        "nueva",
        "actual",
        "infine",
        "ultimo",
        "ultima",
        "ora",
        "adesso",
        "nuovo",
        "nuova",
        "attuale",
        "agora",
        "atualmente",
        "novo",
        "nova",
        "atual",
        "tweede",
        "laatste",
        "nu",
        "later",
        "inmiddels",
        "momenteel",
        "nieuw",
        "nieuwe",
        "huidig",
        "huidige",
    ]) || (is_shift_predicate(clause, lang)
        && words.iter().any(|&w| is_goal_prep(w, lang))
        && !words.iter().any(|&w| is_origin_prep(w, lang)));

    match (orig, upd) {
        (true, false) => Some(RevisionOrder::Original),
        (false, true) => Some(RevisionOrder::Updated),
        _ => None,
    }
}

pub(crate) fn fold_ascii_latin(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        for lc in ch.to_lowercase() {
            match lc {
                'ä' | 'á' | 'à' | 'â' | 'ã' | 'å' | 'ā' | 'ă' | 'ą' => out.push('a'),
                'é' | 'è' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' => out.push('e'),
                'í' | 'ì' | 'î' | 'ï' | 'ī' | 'į' | 'ı' => out.push('i'),
                'ó' | 'ò' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' => out.push('o'),
                'ú' | 'ù' | 'û' | 'ü' | 'ū' | 'ű' | 'ų' | 'ů' => out.push('u'),
                'ñ' | 'ń' | 'ň' => out.push('n'),
                'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => out.push('c'),
                'ß' => out.push_str("ss"),
                'æ' => out.push_str("ae"),
                'œ' => out.push_str("oe"),
                'þ' => out.push_str("th"),
                'ý' | 'ÿ' => out.push('y'),
                'ž' | 'ź' | 'ż' => out.push('z'),
                'š' | 'ś' | 'ş' | 'ș' => out.push('s'),
                'ł' => out.push('l'),
                'ğ' => out.push('g'),
                'ř' => out.push('r'),
                'ď' | 'ð' | 'đ' => out.push('d'),
                'ť' | 'ţ' | 'ț' => out.push('t'),
                other => out.push(other),
            }
        }
    }
    out
}

pub(crate) fn preceding_word_lower(text: &str, byte_offset: usize) -> Option<String> {
    let prefix = text[..byte_offset].trim_end();
    prefix
        .unicode_words()
        .next_back()
        .filter(|w| prefix.ends_with(w))
        .map(str::to_lowercase)
}

pub(crate) fn preceding_word_skippable(text: &str, byte_offset: usize) -> Option<String> {
    let unconditional = [
        "the", "las", "los", "le", "les", "el", "as", "os", "o", "il", "lo", "het", "ore", "uur",
        "kl",
    ];
    let after_prep = ["a", "la", "der", "die", "das", "dem", "den", "des"];
    let mut cur = text[..byte_offset].trim_end();
    for _ in 0..2 {
        cur = cur.trim_end_matches([',', '.']);
        let word = cur
            .unicode_words()
            .next_back()
            .filter(|w| cur.ends_with(w))?;
        let lower = word.to_lowercase();
        let cut = cur.rfind(word)?;
        let before = cur[..cut].trim_end();
        if unconditional.contains(&lower.as_str()) {
            cur = before;
            continue;
        }
        if after_prep.contains(&lower.as_str()) && !before.is_empty() {
            let prev_ok = before.unicode_words().next_back().is_some_and(|pw| {
                matches!(
                    pw.to_lowercase().as_str(),
                    "from"
                        | "to"
                        | "until"
                        | "till"
                        | "at"
                        | "by"
                        | "before"
                        | "after"
                        | "between"
                        | "in"
                        | "on"
                        | "during"
                        | "von"
                        | "vom"
                        | "ab"
                        | "nach"
                        | "zu"
                        | "bis"
                        | "auf"
                        | "vor"
                        | "zwischen"
                        | "während"
                        | "de"
                        | "du"
                        | "des"
                        | "depuis"
                        | "dès"
                        | "entre"
                        | "avant"
                        | "après"
                        | "pendant"
                        | "para"
                        | "até"
                        | "desde"
                        | "hasta"
                        | "antes"
                        | "después"
                        | "depois"
                        | "após"
                        | "durante"
                        | "da"
                        | "fino"
                        | "tra"
                        | "fra"
                        | "prima"
                        | "dopo"
                        | "van"
                        | "vanaf"
                        | "tot"
                        | "naar"
                        | "tussen"
                        | "voor"
                        | "vóór"
                        | "na"
                )
            });
            if prev_ok {
                cur = before;
                continue;
            }
        }
        return Some(lower);
    }
    None
}

fn count_inline_spaces(s: &str) -> usize {
    let mut bytes = 0usize;
    for ch in s.chars() {
        if matches!(ch, ' ' | '\u{00a0}' | '\u{202f}') {
            bytes += ch.len_utf8();
        } else {
            break;
        }
    }
    bytes
}

fn parse_am_pm_suffix(after: &str) -> Option<(bool, usize)> {
    let ws = count_inline_spaces(after);
    let rest = &after[ws..];
    for (pat, is_pm) in [("a.m.", false), ("p.m.", true), ("am", false), ("pm", true)] {
        if rest
            .get(..pat.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(pat))
            && !rest
                .as_bytes()
                .get(pat.len())
                .is_some_and(u8::is_ascii_alphanumeric)
        {
            return Some((is_pm, ws + pat.len()));
        }
    }
    None
}

fn adjust_12h(hh: u32, is_pm: bool) -> u32 {
    if is_pm {
        if hh < 12 { hh + 12 } else { hh }
    } else if hh == 12 {
        0
    } else {
        hh
    }
}

fn ja_meridiem_prefix(text: &str, start: usize) -> Option<bool> {
    let prefix = text[..start].trim_end();
    if prefix.ends_with("午後") {
        Some(true)
    } else if prefix.ends_with("午前") {
        Some(false)
    } else {
        None
    }
}

fn digit_value(ch: char) -> Option<u32> {
    match ch {
        '0'..='9' => Some(ch as u32 - '0' as u32),
        '０'..='９' => Some(ch as u32 - '０' as u32),
        _ => None,
    }
}

fn read_two_digits(s: &str) -> Option<(u32, usize, usize)> {
    let mut chars = s.char_indices();
    let (_, c0) = chars.next()?;
    let d0 = digit_value(c0)?;
    if let Some((i1, c1)) = chars.next()
        && let Some(d1) = digit_value(c1)
    {
        let end = i1 + c1.len_utf8();
        let next_is_digit = s[end..]
            .chars()
            .next()
            .is_some_and(|c| digit_value(c).is_some());
        if next_is_digit {
            return None;
        }
        return Some((d0 * 10 + d1, 2, end));
    }
    Some((d0, 1, c0.len_utf8()))
}

#[cfg(test)]
pub(crate) fn extract_clock_tokens(text: &str) -> Vec<TemporalToken> {
    extract_clock_tokens_in_lang(text, None)
}

pub(crate) fn extract_clock_tokens_in_lang(text: &str, lang: Option<&str>) -> Vec<TemporalToken> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < text.len() {
        let Some(ch) = text[i..].chars().next() else {
            break;
        };
        if digit_value(ch).is_none() {
            i += ch.len_utf8();
            continue;
        }
        let start = i;
        let bound_left = start == 0
            || text[..start]
                .chars()
                .next_back()
                .is_some_and(|c| !c.is_ascii_alphanumeric() && digit_value(c).is_none());
        let Some((mut hh, num_digits, num_bytes)) = read_two_digits(&text[start..]) else {
            // Skip whole multi-digit number run so `123:45` doesn't match `23:45`.
            while i < text.len()
                && text[i..]
                    .chars()
                    .next()
                    .is_some_and(|c| digit_value(c).is_some())
            {
                let c_len = text[i..].chars().next().map_or(1, char::len_utf8);
                i += c_len;
            }
            continue;
        };
        let num_end = start + num_bytes;
        if !bound_left || num_digits > 2 {
            i = num_end;
            continue;
        }

        let after_num = &text[num_end..];

        // 1. `HH:MM` or `HH：MM` (with optional AM/PM or 午前/午後).
        if let Some(sep) = after_num.chars().next().filter(|&c| c == ':' || c == '：') {
            let min_start = num_end + sep.len_utf8();
            if let Some((mm, min_digits, min_bytes)) = read_two_digits(&text[min_start..])
                && min_digits == 2
                && hh <= 24
                && mm <= 59
            {
                let mut end = min_start + min_bytes;
                if let Some((is_pm, extra)) = parse_am_pm_suffix(&text[end..])
                    && hh <= 12
                {
                    hh = adjust_12h(hh, is_pm);
                    end += extra;
                } else if let Some(is_pm) = ja_meridiem_prefix(text, start)
                    && hh <= 12
                {
                    hh = adjust_12h(hh, is_pm);
                } else if hh <= 12 {
                    let rl = text[end..].trim_start().to_lowercase();
                    if rl.starts_with("de la tarde")
                        || rl.starts_with("de la noche")
                        || rl.starts_with("da tarde")
                        || rl.starts_with("da noite")
                        || rl.starts_with("de l'après-midi")
                        || rl.starts_with("de l’après-midi")
                        || rl.starts_with("du soir")
                        || rl.starts_with("del pomeriggio")
                        || rl.starts_with("di sera")
                        || rl.starts_with("nachmittags")
                        || rl.starts_with("abends")
                        || rl.starts_with("in the afternoon")
                        || rl.starts_with("in the evening")
                        || rl.starts_with("'s middags")
                        || rl.starts_with("’s middags")
                        || rl.starts_with("'s avonds")
                        || rl.starts_with("’s avonds")
                    {
                        hh = adjust_12h(hh, true);
                    }
                }
                out.push(TemporalToken {
                    anchor: TemporalAnchor::Clock(format!("{hh:02}:{mm:02}")),
                    key: format!("{hh:02}:{mm:02}"),
                    start,
                    end,
                });
                i = end;
                continue;
            }
        }

        // 2. Dotted clock `08.30 Uhr` / `um 08.30` / `08.30 a.m.`.
        if after_num.starts_with('.') {
            let min_start = num_end + 1;
            if let Some((mm, min_digits, min_bytes)) = read_two_digits(&text[min_start..])
                && min_digits == 2
                && hh <= 24
                && mm <= 59
            {
                let mut end = min_start + min_bytes;
                let after_raw = &text[end..];
                let after_is_date = after_raw.starts_with('.')
                    && after_raw[1..]
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_digit());
                let after = after_raw.trim_start().to_lowercase();
                let before_word = preceding_word_lower(text, start).unwrap_or_default();
                let ampm = parse_am_pm_suffix(&text[end..]);
                let clock_cue = !after_is_date
                    && (after.starts_with("uhr")
                        || after.starts_with("uur")
                        || after.starts_with('u') && !after[1..].starts_with(char::is_alphabetic)
                        || ampm.is_some()
                        || matches!(
                            before_word.as_str(),
                            "um" | "vom"
                                | "von"
                                | "ab"
                                | "bis"
                                | "vor"
                                | "nach"
                                | "seit"
                                | "gegen"
                                | "om"
                                | "van"
                                | "vanaf"
                                | "tot"
                                | "voor"
                                | "na"
                                | "kl"
                                | "alle"
                                | "dalle"
                                | "fino"
                                | "às"
                                | "das"
                        ));
                if clock_cue {
                    if let Some((is_pm, extra)) = ampm
                        && hh <= 12
                    {
                        hh = adjust_12h(hh, is_pm);
                        end += extra;
                    }
                    out.push(TemporalToken {
                        anchor: TemporalAnchor::Clock(format!("{hh:02}:{mm:02}")),
                        key: format!("{hh:02}:{mm:02}"),
                        start,
                        end,
                    });
                    i = end;
                    continue;
                }
            }
        }

        // 3. French / Portuguese / Dutch `08h30`, `8 h 30`, `14u30`, or whole hour `à 9h`.
        let ws_after = count_inline_spaces(after_num);
        if let Some(unit_ch) = after_num[ws_after..]
            .chars()
            .next()
            .filter(|&c| c == 'h' || c == 'u')
        {
            let unit_pos = num_end + ws_after;
            let after_unit = &text[unit_pos + 1..];
            let ws_min = count_inline_spaces(after_unit);
            let min_start = unit_pos + 1 + ws_min;
            if let Some((mm, min_digits, min_bytes)) = read_two_digits(&text[min_start..])
                && min_digits == 2
                && hh <= 24
                && mm <= 59
                && !text[min_start + min_bytes..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphanumeric())
            {
                let end = min_start + min_bytes;
                out.push(TemporalToken {
                    anchor: TemporalAnchor::Clock(format!("{hh:02}:{mm:02}")),
                    key: format!("{hh:02}:{mm:02}"),
                    start,
                    end,
                });
                i = end;
                continue;
            } else if (ws_after == 0 || (unit_ch == 'h' && ws_after <= 1 && lang == Some("fr")))
                && !after_unit
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphanumeric())
                && hh <= 24
            {
                let prev_w = preceding_word_lower(text, start).unwrap_or_default();
                let prev_dash = text[..start].trim_end().ends_with(['-', '–', '—']);
                let is_dur_prefix = matches!(
                    prev_w.as_str(),
                    "pendant" | "durant" | "dans" | "en" | "durante" | "por" | "em" | "binnen"
                );
                let valid_prefix = prev_dash
                    || matches!(
                        prev_w.as_str(),
                        "à" | "a"
                            | "de"
                            | "dès"
                            | "depuis"
                            | "vers"
                            | "avant"
                            | "après"
                            | "jusqu"
                            | "entre"
                            | "et"
                            | "às"
                            | "das"
                            | "para"
                            | "até"
                            | "antes"
                            | "depois"
                            | "om"
                            | "van"
                            | "vanaf"
                            | "tot"
                            | "voor"
                            | "na"
                    )
                    || (unit_ch == 'h' && matches!(lang, Some("fr" | "pt")) && !is_dur_prefix);
                if valid_prefix {
                    let end = unit_pos + 1;
                    out.push(TemporalToken {
                        anchor: TemporalAnchor::Clock(format!("{hh:02}:00")),
                        key: format!("{hh:02}:00"),
                        start,
                        end,
                    });
                    i = end;
                    continue;
                }
            }
        }

        // 4. Japanese `9時30分`, `9時半`, `9時` (with optional `午前`/`午後`, skipping durations like `9時間`).
        if after_num.starts_with('時') {
            let after_ji_start = num_end + '時'.len_utf8();
            let after_ji = &text[after_ji_start..];
            if !after_ji.starts_with('間') {
                if let Some((mm, _, min_bytes)) = read_two_digits(after_ji)
                    && after_ji[min_bytes..].starts_with('分')
                    && hh <= 24
                    && mm <= 59
                {
                    if let Some(is_pm) = ja_meridiem_prefix(text, start)
                        && hh <= 12
                    {
                        hh = adjust_12h(hh, is_pm);
                    }
                    let end = after_ji_start + min_bytes + '分'.len_utf8();
                    out.push(TemporalToken {
                        anchor: TemporalAnchor::Clock(format!("{hh:02}:{mm:02}")),
                        key: format!("{hh:02}:{mm:02}"),
                        start,
                        end,
                    });
                    i = end;
                    continue;
                } else if after_ji.starts_with('半') && hh <= 24 {
                    if let Some(is_pm) = ja_meridiem_prefix(text, start)
                        && hh <= 12
                    {
                        hh = adjust_12h(hh, is_pm);
                    }
                    let end = after_ji_start + '半'.len_utf8();
                    out.push(TemporalToken {
                        anchor: TemporalAnchor::Clock(format!("{hh:02}:30")),
                        key: format!("{hh:02}:30"),
                        start,
                        end,
                    });
                    i = end;
                    continue;
                } else if after_ji
                    .chars()
                    .next()
                    .is_none_or(|c| !c.is_ascii_digit() && digit_value(c).is_none())
                    && hh <= 24
                {
                    if let Some(is_pm) = ja_meridiem_prefix(text, start)
                        && hh <= 12
                    {
                        hh = adjust_12h(hh, is_pm);
                    }
                    let end = after_ji_start;
                    out.push(TemporalToken {
                        anchor: TemporalAnchor::Clock(format!("{hh:02}:00")),
                        key: format!("{hh:02}:00"),
                        start,
                        end,
                    });
                    i = end;
                    continue;
                }
            }
        }

        // 5. German `9 Uhr` / `9 Uhr 30` and Dutch `9 uur` / `9 uur 30`.
        if ws_after >= 1
            && after_num[ws_after..]
                .get(..3)
                .is_some_and(|u| u.eq_ignore_ascii_case("uhr") || u.eq_ignore_ascii_case("uur"))
            && !after_num[ws_after + 3..]
                .chars()
                .next()
                .is_some_and(char::is_alphabetic)
            && hh <= 24
        {
            let mut end = num_end + ws_after + 3;
            let mut mm = 0u32;
            let after_uhr = &text[end..];
            let ws2 = count_inline_spaces(after_uhr);
            if let Some((parsed_m, min_digits, min_bytes)) = read_two_digits(&after_uhr[ws2..])
                && min_digits == 2
                && parsed_m <= 59
            {
                let after_min_w = after_uhr[ws2 + min_bytes..]
                    .trim_start()
                    .unicode_words()
                    .next()
                    .map(str::to_lowercase)
                    .unwrap_or_default();
                if !matches!(
                    after_min_w.as_str(),
                    "minuten" | "min" | "personen" | "euro" | "tage" | "stunden" | "uren"
                ) {
                    mm = parsed_m;
                    end += ws2 + min_bytes;
                }
            }
            let rest_lower = text[end..].trim_start().to_lowercase();
            if hh <= 12
                && (rest_lower.starts_with("nachmittags")
                    || rest_lower.starts_with("abends")
                    || rest_lower.starts_with("'s middags")
                    || rest_lower.starts_with("’s middags")
                    || rest_lower.starts_with("'s avonds")
                    || rest_lower.starts_with("’s avonds"))
            {
                hh = adjust_12h(hh, true);
            }
            out.push(TemporalToken {
                anchor: TemporalAnchor::Clock(format!("{hh:02}:{mm:02}")),
                key: format!("{hh:02}:{mm:02}"),
                start,
                end,
            });
            i = end;
            continue;
        }

        // 6. English `9 AM` / `2 PM` / `9 a.m.` / `2 p.m.`.
        if let Some((is_pm, extra)) = parse_am_pm_suffix(after_num)
            && (1..=12).contains(&hh)
        {
            let h24 = adjust_12h(hh, is_pm);
            let end = num_end + extra;
            out.push(TemporalToken {
                anchor: TemporalAnchor::Clock(format!("{h24:02}:00")),
                key: format!("{h24:02}:00"),
                start,
                end,
            });
            i = end;
            continue;
        }

        // 7. Explicit whole-hour phrases (`9 o'clock`, `à 9 heures [30]`, `a las 9`, `alle 9 [e 30|e mezza]`, `às 9`).
        let after_trim = after_num.trim_start();
        let after_ws = after_num.len() - after_trim.len();
        let after_lower = after_trim.to_lowercase();
        let oclock_len = if after_lower.starts_with("o'clock") {
            Some("o'clock".len())
        } else if after_lower.starts_with("o’clock") {
            Some("o’clock".len())
        } else {
            None
        };
        if hh <= 24
            && let Some(olen) = oclock_len
        {
            let end = num_end + after_ws + olen;
            let rest_lower = text[end..].trim_start().to_lowercase();
            if hh <= 12
                && (rest_lower.starts_with("in the afternoon")
                    || rest_lower.starts_with("in the evening"))
            {
                hh = adjust_12h(hh, true);
            }
            out.push(TemporalToken {
                anchor: TemporalAnchor::Clock(format!("{hh:02}:00")),
                key: format!("{hh:02}:00"),
                start,
                end,
            });
            i = end;
            continue;
        }
        let heure_word_len = if after_lower.starts_with("heures")
            && !after_lower["heures".len()..].starts_with(char::is_alphabetic)
        {
            Some("heures".len())
        } else if after_lower.starts_with("heure")
            && !after_lower["heure".len()..].starts_with(char::is_alphabetic)
        {
            Some("heure".len())
        } else {
            None
        };
        if hh <= 24
            && let Some(hlen) = heure_word_len
        {
            let base_end = num_end + after_ws + hlen;
            let rest_after = &text[base_end..];
            let ws2 = count_inline_spaces(rest_after);
            let adjust_fr_pm = |h: u32, tail: &str| -> u32 {
                let tl = tail.trim_start().to_lowercase();
                if h <= 12
                    && (tl.starts_with("de l'après-midi")
                        || tl.starts_with("de l’après-midi")
                        || tl.starts_with("du soir"))
                {
                    adjust_12h(h, true)
                } else {
                    h
                }
            };
            if let Some((mm, min_digits, min_bytes)) = read_two_digits(&rest_after[ws2..])
                && min_digits == 2
                && mm <= 59
            {
                let end = base_end + ws2 + min_bytes;
                let h24 = adjust_fr_pm(hh, &text[end..]);
                out.push(TemporalToken {
                    anchor: TemporalAnchor::Clock(format!("{h24:02}:{mm:02}")),
                    key: format!("{h24:02}:{mm:02}"),
                    start,
                    end,
                });
                i = end;
                continue;
            }
            let prev_w = preceding_word_lower(text, start).unwrap_or_default();
            let tail_ok = !rest_after.trim_start().to_lowercase().starts_with("de ");
            if matches!(
                prev_w.as_str(),
                "à" | "de" | "dès" | "depuis" | "vers" | "avant" | "après" | "jusqu" | "entre"
            ) || (prev_w == "et" && !out.is_empty() && tail_ok)
            {
                let h24 = adjust_fr_pm(hh, rest_after);
                out.push(TemporalToken {
                    anchor: TemporalAnchor::Clock(format!("{h24:02}:00")),
                    key: format!("{h24:02}:00"),
                    start,
                    end: base_end,
                });
                i = base_end;
                continue;
            }
        }
        if hh <= 24
            && !after_num.chars().next().is_some_and(|c| {
                c.is_ascii_alphanumeric()
                    || matches!(c, ':' | '-' | ',' | '/')
                    || (c == '.'
                        && after_num[c.len_utf8()..]
                            .chars()
                            .next()
                            .is_some_and(|d| d.is_ascii_digit()))
            })
        {
            let prev_prefix = text[..start].trim_end().to_lowercase();
            let next_word = after_trim
                .unicode_words()
                .next()
                .map(str::to_lowercase)
                .unwrap_or_default();
            let followed_by_unit = matches!(
                next_word.as_str(),
                "minuti"
                    | "ore"
                    | "giorni"
                    | "settimane"
                    | "mesi"
                    | "anni"
                    | "persone"
                    | "euro"
                    | "minuten"
                    | "stunden"
                    | "tage"
                    | "wochen"
                    | "monate"
                    | "jahre"
                    | "teilnehmer"
                    | "personen"
                    | "mitarbeiter"
                    | "minutos"
                    | "horas"
                    | "días"
                    | "semanas"
                    | "meses"
                    | "años"
                    | "personas"
                    | "dias"
                    | "anos"
                    | "pessoas"
                    | "euros"
                    | "dólares"
                    | "quartal"
                    | "kapitel"
            );
            let allow_es = matches!(lang, None | Some("es"));
            let allow_it = matches!(lang, None | Some("it"));
            let allow_pt = matches!(lang, None | Some("pt"));
            let is_es_clock = allow_es
                && (prev_prefix.ends_with("a las")
                    || prev_prefix.ends_with("a la")
                    || prev_prefix.ends_with("de las")
                    || prev_prefix.ends_with("de la")
                    || prev_prefix.ends_with("desde las")
                    || prev_prefix.ends_with("desde la")
                    || prev_prefix.ends_with("hasta las")
                    || prev_prefix.ends_with("hasta la")
                    || prev_prefix.ends_with("para las")
                    || prev_prefix.ends_with("para la")
                    || prev_prefix.ends_with("entre las")
                    || prev_prefix.ends_with("entre la")
                    || prev_prefix.ends_with("y las")
                    || prev_prefix.ends_with("y la")
                    || prev_prefix.ends_with("hacia las")
                    || prev_prefix.ends_with("sobre las"));
            let is_it_clock = allow_it
                && (prev_prefix.ends_with("alle")
                    || prev_prefix.ends_with("dalle")
                    || prev_prefix.ends_with("all'")
                    || prev_prefix.ends_with("all’")
                    || prev_prefix.ends_with("dall'")
                    || prev_prefix.ends_with("dall’")
                    || prev_prefix.ends_with("fino alle")
                    || prev_prefix.ends_with("prima delle")
                    || prev_prefix.ends_with("dopo le")
                    || prev_prefix.ends_with("entro le")
                    || prev_prefix.ends_with("verso le")
                    || prev_prefix.ends_with("tra le")
                    || prev_prefix.ends_with("fra le")
                    || prev_prefix.ends_with("e le")
                    || prev_prefix.ends_with("alle ore"));
            let is_pt_clock = allow_pt
                && (prev_prefix.ends_with("às")
                    || prev_prefix.ends_with("à")
                    || prev_prefix.ends_with("para as")
                    || prev_prefix.ends_with("até às")
                    || prev_prefix.ends_with("até as")
                    || prev_prefix.ends_with("entre as")
                    || prev_prefix.ends_with("antes das")
                    || prev_prefix.ends_with("depois das")
                    || prev_prefix.ends_with("e as")
                    || prev_prefix.ends_with("e às")
                    || (prev_prefix.ends_with("das") && !after_num.starts_with('.')));
            let explicit_hour_noun = (is_es_clock && next_word == "horas")
                || (is_it_clock && next_word == "ore")
                || (is_pt_clock && next_word == "horas");
            let is_es_it_pt_clock = (!followed_by_unit || explicit_hour_noun)
                && (is_es_clock || is_it_clock || is_pt_clock);
            if is_es_it_pt_clock {
                let mut end = num_end;
                let mut mm = 0u32;
                if explicit_hour_noun {
                    end = num_end + after_ws + next_word.len();
                } else if let Some(after_e) = after_trim.strip_prefix("e ") {
                    let al = after_e.to_lowercase();
                    if al.starts_with("mezza") {
                        mm = 30;
                        end = num_end + after_ws + "e mezza".len();
                    } else if let Some((pm, min_digits, min_bytes)) = read_two_digits(after_e)
                        && min_digits == 2
                        && pm <= 59
                    {
                        mm = pm;
                        end = num_end + after_ws + 2 + min_bytes;
                    }
                }
                let rest_lower = text[end..].trim_start().to_lowercase();
                if hh <= 12
                    && (rest_lower.starts_with("de la tarde")
                        || rest_lower.starts_with("de la noche")
                        || rest_lower.starts_with("da tarde")
                        || rest_lower.starts_with("da noite"))
                {
                    hh = adjust_12h(hh, true);
                }
                out.push(TemporalToken {
                    anchor: TemporalAnchor::Clock(format!("{hh:02}:{mm:02}")),
                    key: format!("{hh:02}:{mm:02}"),
                    start,
                    end,
                });
                i = end;
                continue;
            }
        }

        // 8. Unambiguous bare hour prepositions (`opens at 9 and closes at 5.`, `before 9,`, `um 9`, `om 9`).
        if hh <= 24
            && matches!(lang, Some("en" | "de" | "nl"))
            && !after_num.chars().next().is_some_and(|c| {
                c.is_ascii_alphanumeric() || matches!(c, ':' | '-' | '/' | '%' | '€' | '$' | '£')
            })
        {
            let prev_w = text[..start]
                .trim_end()
                .rsplit(char::is_whitespace)
                .next()
                .unwrap_or_default()
                .to_lowercase();
            let valid_bare_prep = match lang {
                Some("en") => {
                    matches!(
                        prev_w.as_str(),
                        "at" | "by"
                            | "until"
                            | "till"
                            | "before"
                            | "after"
                            | "from"
                            | "to"
                            | "since"
                            | "between"
                            | "through"
                    ) || (prev_w == "and" && !out.is_empty())
                }
                Some("de") => {
                    matches!(
                        prev_w.as_str(),
                        "um" | "gegen"
                            | "bis"
                            | "vor"
                            | "nach"
                            | "ab"
                            | "seit"
                            | "von"
                            | "zwischen"
                    ) || (prev_w == "und" && !out.is_empty())
                }
                Some("nl") => {
                    matches!(
                        prev_w.as_str(),
                        "om" | "tot" | "voor" | "na" | "vanaf" | "van" | "tussen"
                    ) || (prev_w == "en" && !out.is_empty())
                }
                _ => false,
            };
            let after_trimmed = after_num.trim_start();
            let first_after = after_trimmed.chars().next();
            let after_word = after_trimmed
                .unicode_words()
                .next()
                .map(str::to_lowercase)
                .unwrap_or_default();
            let after_lower = after_trimmed.to_lowercase();
            let has_daypart_in_tail = after_lower.starts_with("in the morning")
                || after_lower.starts_with("in the afternoon")
                || after_lower.starts_with("in the evening");
            let dot_not_decimal = first_after == Some('.')
                && !after_trimmed[1..].chars().next().is_some_and(|c| {
                    c.is_ascii_digit() || matches!(lang, Some("de" | "nl")) && after_word.is_empty()
                });
            let is_unit_after = matches!(
                after_word.as_str(),
                "minute"
                    | "minutes"
                    | "min"
                    | "hour"
                    | "hours"
                    | "hr"
                    | "hrs"
                    | "day"
                    | "days"
                    | "week"
                    | "weeks"
                    | "month"
                    | "months"
                    | "year"
                    | "years"
                    | "percent"
                    | "euro"
                    | "euros"
                    | "dollar"
                    | "dollars"
                    | "ticket"
                    | "tickets"
                    | "seat"
                    | "seats"
                    | "person"
                    | "people"
                    | "guest"
                    | "guests"
                    | "item"
                    | "items"
                    | "stop"
                    | "stops"
                    | "room"
                    | "rooms"
                    | "gate"
                    | "gates"
                    | "floor"
                    | "floors"
                    | "minuten"
                    | "stunden"
                    | "tage"
                    | "wochen"
                    | "monate"
                    | "jahre"
                    | "personen"
                    | "uren"
                    | "dagen"
                    | "weken"
                    | "maanden"
                    | "jaren"
            );
            let clean_right = (first_after.is_none()
                || matches!(first_after, Some(',' | ';' | '!' | '?' | ')' | ']'))
                || dot_not_decimal
                || has_daypart_in_tail
                || !is_unit_after)
                && !after_trimmed.starts_with(['%', '$', '€', '£']);
            if valid_bare_prep && clean_right {
                if hh <= 12
                    && (after_lower.starts_with("in the afternoon")
                        || after_lower.starts_with("in the evening")
                        || after_lower.starts_with("'s middags")
                        || after_lower.starts_with("’s middags")
                        || after_lower.starts_with("'s avonds")
                        || after_lower.starts_with("’s avonds")
                        || after_lower.starts_with("nachmittags")
                        || after_lower.starts_with("abends"))
                {
                    hh = adjust_12h(hh, true);
                }
                out.push(TemporalToken {
                    anchor: TemporalAnchor::Clock(format!("{hh:02}:00")),
                    key: format!("{hh:02}:00"),
                    start,
                    end: num_end,
                });
                i = num_end;
                continue;
            }
        }

        i = num_end;
    }

    // Shared-unit range hour pass: e.g. `von 9 bis 17 Uhr`, `de 9 à 17 heures`, `van 9 tot 17 uur`, `from 9 to 5 p.m.`.
    let existing = out.clone();
    for t in existing {
        if t.start == 0 || !text.is_char_boundary(t.start) {
            continue;
        }
        let prefix = text[..t.start].trim_end();
        let Some((before_conn, conn)) = prefix.rsplit_once(char::is_whitespace) else {
            continue;
        };
        let conn_l = conn.to_lowercase();
        let is_range_conn = matches!(
            conn_l.as_str(),
            "to" | "bis" | "à" | "a" | "tot" | "and" | "und" | "et" | "y" | "e" | "en" | "-" | "–"
        );
        if !is_range_conn {
            continue;
        }
        let before_trim = before_conn.trim_end();
        let (head_before_h1, h1_raw) = before_trim
            .rsplit_once(char::is_whitespace)
            .unwrap_or(("", before_trim));
        if !h1_raw.is_empty()
            && h1_raw.len() <= 2
            && h1_raw.bytes().all(|b| b.is_ascii_digit())
            && let Ok(h1) = h1_raw.parse::<u32>()
            && h1 <= 24
        {
            let h1_start = before_trim.len() - h1_raw.len();
            if !out.iter().any(|x| h1_start >= x.start && h1_start < x.end) {
                let head_trimmed = head_before_h1.trim_end();
                let prev_marker = head_trimmed
                    .rsplit_once(char::is_whitespace)
                    .map_or(head_trimmed, |(_, w)| w)
                    .to_lowercase();
                if matches!(
                    prev_marker.as_str(),
                    "from"
                        | "between"
                        | "von"
                        | "zwischen"
                        | "de"
                        | "entre"
                        | "da"
                        | "tra"
                        | "fra"
                        | "van"
                        | "tussen"
                        | "um"
                        | "om"
                        | "à"
                        | "at"
                ) {
                    out.push(TemporalToken {
                        anchor: TemporalAnchor::Clock(format!("{h1:02}:00")),
                        key: format!("{h1:02}:00"),
                        start: h1_start,
                        end: before_trim.len(),
                    });
                }
            }
        }
    }
    out.sort_by_key(|t| t.start);
    out.dedup_by(|a, b| a.start == b.start);
    out
}

fn weekday_canonical(word: &str) -> Option<&'static str> {
    let f = fold_ascii_latin(word);
    match f.as_str() {
        "monday" | "montag" | "lundi" | "lunes" | "lunedi" | "segunda" | "maandag" | "月曜"
        | "月曜日" => Some("day:mon"),
        "tuesday" | "dienstag" | "mardi" | "martes" | "martedi" | "terca" | "dinsdag" | "火曜"
        | "火曜日" => Some("day:tue"),
        "wednesday" | "mittwoch" | "mercredi" | "miercoles" | "mercoledi" | "quarta"
        | "woensdag" | "水曜" | "水曜日" => Some("day:wed"),
        "thursday" | "donnerstag" | "jeudi" | "jueves" | "giovedi" | "quinta" | "donderdag"
        | "木曜" | "木曜日" => Some("day:thu"),
        "friday" | "freitag" | "vendredi" | "viernes" | "venerdi" | "sexta" | "vrijdag"
        | "金曜" | "金曜日" => Some("day:fri"),
        "saturday" | "samstag" | "sonnabend" | "samedi" | "sabado" | "sabato" | "zaterdag"
        | "土曜" | "土曜日" => Some("day:sat"),
        "sunday" | "sonntag" | "dimanche" | "domingo" | "domenica" | "zondag" | "日曜"
        | "日曜日" => Some("day:sun"),
        _ => None,
    }
}

pub(crate) fn extract_weekday_tokens(text: &str) -> Vec<TemporalToken> {
    let mut out = Vec::new();
    for (offset, word) in text.unicode_word_indices() {
        let stripped = strip_latin_elision(word);
        let adj_off = offset + word.len().saturating_sub(stripped.len());
        if let Some(canon) = weekday_canonical(stripped) {
            out.push(TemporalToken {
                anchor: TemporalAnchor::Weekday(canon.to_string()),
                key: canon.to_string(),
                start: adj_off,
                end: offset + word.len(),
            });
            continue;
        }
        if let Some(base) = stripped.split('-').next()
            && let Some(canon) = weekday_canonical(base)
        {
            out.push(TemporalToken {
                anchor: TemporalAnchor::Weekday(canon.to_string()),
                key: canon.to_string(),
                start: adj_off,
                end: offset + word.len(),
            });
            continue;
        }
        // Handle German/Dutch compound weekday+part-of-day (`Montagmorgen`, `maandagochtend`).
        let folded_w = fold_ascii_latin(word);
        for (prefix, canon) in [
            ("montag", "day:mon"),
            ("dienstag", "day:tue"),
            ("mittwoch", "day:wed"),
            ("donnerstag", "day:thu"),
            ("freitag", "day:fri"),
            ("samstag", "day:sat"),
            ("sonnabend", "day:sat"),
            ("sonntag", "day:sun"),
            ("maandag", "day:mon"),
            ("dinsdag", "day:tue"),
            ("woensdag", "day:wed"),
            ("donderdag", "day:thu"),
            ("vrijdag", "day:fri"),
            ("zaterdag", "day:sat"),
            ("zondag", "day:sun"),
        ] {
            if let Some(tail) = folded_w.strip_prefix(prefix)
                && matches!(
                    tail,
                    "morgen"
                        | "morgens"
                        | "vormittag"
                        | "mittag"
                        | "nachmittag"
                        | "abend"
                        | "nacht"
                        | "ochtend"
                        | "middag"
                        | "avond"
                )
            {
                out.push(TemporalToken {
                    anchor: TemporalAnchor::Weekday(canon.to_string()),
                    key: canon.to_string(),
                    start: offset,
                    end: offset + word.len(),
                });
                break;
            }
        }
    }
    if out.is_empty() {
        for ja_day in [
            "月曜日",
            "火曜日",
            "水曜日",
            "木曜日",
            "金曜日",
            "土曜日",
            "日曜日",
            "月曜",
            "火曜",
            "水曜",
            "木曜",
            "金曜",
            "土曜",
            "日曜",
        ] {
            let mut search_from = 0usize;
            while let Some(rel) = text[search_from..].find(ja_day) {
                let pos = search_from + rel;
                let end = pos + ja_day.len();
                if !out.iter().any(|t| pos >= t.start && pos < t.end)
                    && let Some(canon) = weekday_canonical(ja_day)
                {
                    out.push(TemporalToken {
                        anchor: TemporalAnchor::Weekday(canon.to_string()),
                        key: canon.to_string(),
                        start: pos,
                        end,
                    });
                }
                search_from = end;
            }
        }
        out.sort_by_key(|t| t.start);
    }
    out
}

fn month_canonical(word: &str) -> Option<&'static str> {
    let f = fold_ascii_latin(word);
    match f.as_str() {
        "january" | "januar" | "janvier" | "enero" | "gennaio" | "janeiro" | "januari" | "1月" => {
            Some("mon:01")
        }
        "february" | "februar" | "fevrier" | "febrero" | "febbraio" | "fevereiro" | "februari"
        | "2月" => Some("mon:02"),
        "march" | "marz" | "mars" | "marzo" | "marco" | "maart" | "3月" => Some("mon:03"),
        "april" | "avril" | "abril" | "aprile" | "4月" => Some("mon:04"),
        "may" | "mai" | "mayo" | "maggio" | "maio" | "mei" | "5月" => Some("mon:05"),
        "june" | "juni" | "juin" | "junio" | "giugno" | "junho" | "6月" => Some("mon:06"),
        "july" | "juli" | "juillet" | "julio" | "luglio" | "julho" | "7月" => Some("mon:07"),
        "august" | "aout" | "agosto" | "augustus" | "8月" => Some("mon:08"),
        "september" | "septembre" | "septiembre" | "settembre" | "setembro" | "9月" => {
            Some("mon:09")
        }
        "october" | "oktober" | "octobre" | "octubre" | "ottobre" | "outubro" | "10月" => {
            Some("mon:10")
        }
        "november" | "novembre" | "noviembre" | "novembro" | "11月" => Some("mon:11"),
        "december" | "dezember" | "decembre" | "diciembre" | "dicembre" | "dezembro" | "12月" => {
            Some("mon:12")
        }
        _ => None,
    }
}

pub(crate) fn extract_month_tokens(text: &str) -> Vec<TemporalToken> {
    let mut out = Vec::new();
    let words: Vec<(usize, &str)> = text.unicode_word_indices().collect();
    for (i, &(offset, word)) in words.iter().enumerate() {
        if word == "may" {
            continue;
        }
        // Skip sentence-initial modal `"May I/we/you/he/she/it/they/there/the/a..."` unless preceded by a temporal cue.
        if word == "May"
            && text[..offset].trim_end().is_empty()
            && words.get(i + 1).is_some_and(|&(_, nw)| {
                matches!(
                    nw.to_lowercase().as_str(),
                    "i" | "we"
                        | "you"
                        | "he"
                        | "she"
                        | "it"
                        | "they"
                        | "there"
                        | "one"
                        | "all"
                        | "any"
                        | "each"
                        | "every"
                        | "this"
                        | "that"
                        | "these"
                        | "those"
                        | "the"
                        | "a"
                        | "an"
                        | "our"
                        | "your"
                        | "my"
                        | "their"
                        | "users"
                        | "visitors"
                        | "guests"
                        | "members"
                )
            })
        {
            continue;
        }
        let stripped = strip_latin_elision(word);
        let adj_off = offset + word.len().saturating_sub(stripped.len());
        if let Some(canon) = month_canonical(stripped) {
            out.push(TemporalToken {
                anchor: TemporalAnchor::Month(canon.to_string()),
                key: canon.to_string(),
                start: adj_off,
                end: offset + word.len(),
            });
        }
    }
    if out.is_empty() {
        for (pos, _) in text.match_indices('月') {
            let before = &text[..pos];
            let mut m_start = pos;
            for (bi, ch) in before.char_indices().rev() {
                if digit_value(ch).is_some() {
                    m_start = bi;
                } else {
                    break;
                }
            }
            if m_start < pos
                && let Some((m, _, _)) = read_two_digits(&before[m_start..])
                && (1..=12).contains(&m)
            {
                let end = pos + '月'.len_utf8();
                let right_day = text[end..].chars().next().is_some_and(|c| c == '日');
                if !right_day {
                    let key = format!("mon:{m:02}");
                    out.push(TemporalToken {
                        anchor: TemporalAnchor::Month(key.clone()),
                        key,
                        start: m_start,
                        end,
                    });
                }
            }
        }
        out.sort_by_key(|t| t.start);
    }
    out
}

fn parse_day_ordinal(raw: &str) -> Option<u32> {
    let lower = raw.to_lowercase();
    let core = lower
        .strip_suffix("ste")
        .or_else(|| lower.strip_suffix("st"))
        .or_else(|| lower.strip_suffix("nd"))
        .or_else(|| lower.strip_suffix("rd"))
        .or_else(|| lower.strip_suffix("th"))
        .or_else(|| lower.strip_suffix("er"))
        .or_else(|| lower.strip_suffix("de"))
        .or_else(|| lower.strip_suffix("te"))
        .or_else(|| lower.strip_suffix('e'))
        .or_else(|| lower.strip_suffix('º'))
        .or_else(|| lower.strip_suffix('ª'))
        .or_else(|| lower.strip_suffix('°'))
        .unwrap_or(&lower);
    let day = core.parse::<u32>().ok()?;
    (1..=31).contains(&day).then_some(day)
}

pub(crate) fn extract_month_day_tokens(text: &str, lang: &str) -> Vec<TemporalToken> {
    let mut out = Vec::new();
    let words: Vec<(usize, &str)> = text.unicode_word_indices().collect();
    for i in 0..words.len() {
        let (off, raw_w) = words[i];
        if raw_w == "may" {
            continue;
        }
        let w = strip_latin_elision(raw_w);
        let adj_off = off + raw_w.len().saturating_sub(w.len());
        let Some(mon) = month_canonical(w) else {
            continue;
        };
        let mon_num = &mon[4..];
        let next_idx = words.get(i + 1).map(|&(_, nw)| {
            if matches!(
                nw.to_lowercase().as_str(),
                "the" | "den" | "le" | "el" | "il" | "o"
            ) {
                i + 2
            } else {
                i + 1
            }
        });
        if let Some(ni) = next_idx
            && let Some(&(next_off, nw)) = words.get(ni)
            && !text[off + raw_w.len()..next_off].contains([',', '.', ';', ':', '\n'])
            && let Some(day) = parse_day_ordinal(nw)
        {
            let key = format!("date:{mon_num}-{day:02}");
            out.push(TemporalToken {
                anchor: TemporalAnchor::MonthDay(key.clone()),
                key,
                start: adj_off,
                end: next_off + nw.len(),
            });
            continue;
        }
        let prev_idx = i.checked_sub(1).and_then(|p| {
            if matches!(words[p].1.to_lowercase().as_str(), "de" | "of") {
                p.checked_sub(1)
            } else {
                Some(p)
            }
        });
        if let Some(pi) = prev_idx {
            let (poff, raw_pw) = words[pi];
            let pw = strip_latin_elision(raw_pw);
            let adj_poff = poff + raw_pw.len().saturating_sub(pw.len());
            if !text[poff + raw_pw.len()..off].contains([',', ';', ':', '\n'])
                && let Some(day) = parse_day_ordinal(pw)
            {
                let key = format!("date:{mon_num}-{day:02}");
                out.push(TemporalToken {
                    anchor: TemporalAnchor::MonthDay(key.clone()),
                    key,
                    start: adj_poff,
                    end: off + raw_w.len(),
                });
            }
        }
    }

    // Japanese `6月4日` / `６月４日`.
    for (pos, _) in text.match_indices('月') {
        let before = &text[..pos];
        let mut m_start = pos;
        for (bi, ch) in before.char_indices().rev() {
            if digit_value(ch).is_some() {
                m_start = bi;
            } else {
                break;
            }
        }
        let after = &text[pos + '月'.len_utf8()..];
        if let Some((m, _, _)) = read_two_digits(&before[m_start..])
            && let Some((d, _, d_bytes)) = read_two_digits(after)
            && (1..=12).contains(&m)
            && (1..=31).contains(&d)
            && after[d_bytes..].starts_with('日')
        {
            let key = format!("date:{m:02}-{d:02}");
            out.push(TemporalToken {
                anchor: TemporalAnchor::MonthDay(key.clone()),
                key,
                start: m_start,
                end: pos + '月'.len_utf8() + d_bytes + '日'.len_utf8(),
            });
        }
    }

    // Numeric ISO (`2026-06-04`, `2026/06/04`) and European (`04.06.2026`, `04/06/2026`) dates,
    // scanned directly so trailing periods and spaceless CJK wrappers parse cleanly.
    let bytes = text.as_bytes();
    let mut idx = 0usize;
    while idx < bytes.len() {
        if !bytes[idx].is_ascii_digit() {
            let ch_len = text[idx..].chars().next().map_or(1, char::len_utf8);
            idx += ch_len;
            continue;
        }
        let left_ok = idx == 0
            || (!bytes[idx - 1].is_ascii_alphanumeric()
                && !matches!(bytes[idx - 1], b'-' | b'/' | b'.' | b':'));
        let run_end = idx
            + bytes[idx..]
                .iter()
                .take_while(|b| b.is_ascii_digit() || matches!(b, b'-' | b'/' | b'.'))
                .count();
        if left_ok {
            let raw_run = &text[idx..run_end];
            let tok = raw_run.trim_end_matches(|c: char| !c.is_ascii_digit());
            let tok_end = idx + tok.len();
            let right_ok = tok_end == bytes.len()
                || (!bytes[tok_end].is_ascii_alphanumeric()
                    && !matches!(bytes[tok_end], b'-' | b'/' | b':'));
            if right_ok {
                let mut matched_date: Option<(u32, u32)> = None;
                if let Some((y, md)) = tok.split_once('-')
                    && y.len() == 4
                    && y.bytes().all(|b| b.is_ascii_digit())
                    && let Some((m_s, d_s)) = md.split_once('-')
                    && (1..=2).contains(&m_s.len())
                    && (1..=2).contains(&d_s.len())
                    && let (Ok(y_n), Ok(m), Ok(d)) =
                        (y.parse::<u32>(), m_s.parse::<u32>(), d_s.parse::<u32>())
                    && (1900..=2199).contains(&y_n)
                    && (1..=12).contains(&m)
                    && (1..=31).contains(&d)
                {
                    matched_date = Some((m, d));
                } else if let Some((y, md)) = tok.split_once('/')
                    && y.len() == 4
                    && y.bytes().all(|b| b.is_ascii_digit())
                    && let Some((m_s, d_s)) = md.split_once('/')
                    && (1..=2).contains(&m_s.len())
                    && (1..=2).contains(&d_s.len())
                    && let (Ok(y_n), Ok(m), Ok(d)) =
                        (y.parse::<u32>(), m_s.parse::<u32>(), d_s.parse::<u32>())
                    && (1900..=2199).contains(&y_n)
                    && (1..=12).contains(&m)
                    && (1..=31).contains(&d)
                {
                    matched_date = Some((m, d));
                } else {
                    let sep = if tok.contains('/') && !tok.contains('.') && !tok.contains('-') {
                        Some('/')
                    } else if tok.contains('.') && !tok.contains('/') && !tok.contains('-') {
                        Some('.')
                    } else {
                        None
                    };
                    if let Some(s) = sep {
                        let parts: Vec<&str> = tok.split(s).collect();
                        if parts.len() == 3
                            && parts[2].len() == 4
                            && (1..=2).contains(&parts[0].len())
                            && (1..=2).contains(&parts[1].len())
                            && let (Ok(d), Ok(m), Ok(y)) = (
                                parts[0].parse::<u32>(),
                                parts[1].parse::<u32>(),
                                parts[2].parse::<u32>(),
                            )
                            && (1900..=2199).contains(&y)
                            && (1..=12).contains(&m)
                            && (1..=31).contains(&d)
                            && (d > 12 || matches!(lang, "de" | "nl" | "fr" | "es" | "it" | "pt"))
                        {
                            matched_date = Some((m, d));
                        }
                    }
                }
                if let Some((m, d)) = matched_date {
                    let key = format!("date:{m:02}-{d:02}");
                    out.push(TemporalToken {
                        anchor: TemporalAnchor::MonthDay(key.clone()),
                        key,
                        start: idx,
                        end: tok_end,
                    });
                }
            }
        }
        idx = run_end.max(idx + 1);
    }

    out.sort_by_key(|t| t.start);
    out.dedup_by(|a, b| a.start == b.start);
    out
}

fn extend_non_overlapping(dst: &mut Vec<TemporalToken>, extra: Vec<TemporalToken>) {
    for tok in extra {
        if !dst.iter().any(|t| tok.start < t.end && tok.end > t.start) {
            dst.push(tok);
        }
    }
}

fn extract_all_time_tokens(text: &str, lang: &str) -> Vec<TemporalToken> {
    let mut all = extract_clock_tokens_in_lang(text, Some(lang));
    extend_non_overlapping(&mut all, extract_weekday_tokens(text));
    extend_non_overlapping(&mut all, extract_month_day_tokens(text, lang));
    let has_clock_or_date = all.iter().any(|t| {
        matches!(
            t.anchor,
            TemporalAnchor::Clock(_) | TemporalAnchor::MonthDay(_)
        )
    });
    extend_non_overlapping(&mut all, extract_month_tokens(text));
    extend_non_overlapping(&mut all, extract_year_tokens(text, lang));
    extend_non_overlapping(&mut all, extract_relative_day_tokens(text, lang));
    extend_non_overlapping(&mut all, extract_time_of_day_tokens(text, lang));
    if all.is_empty() || !has_clock_or_date {
        extend_non_overlapping(&mut all, extract_duration_tokens(text, lang));
    }
    all.sort_by_key(|t| t.start);
    all
}

pub(crate) fn extract_time_of_day_tokens(text: &str, lang: &str) -> Vec<TemporalToken> {
    let mut out = Vec::new();
    if lang == "ja" {
        for (pat, key) in [
            ("午前中", "tod:morning"),
            ("早朝", "tod:morning"),
            ("朝", "tod:morning"),
            ("夜明け", "tod:dawn"),
            ("明け方", "tod:dawn"),
            ("正午", "tod:noon"),
            ("午後", "tod:afternoon"),
            ("夕方", "tod:evening"),
            ("夕暮れ", "tod:dusk"),
            ("日没", "tod:dusk"),
            ("真夜中", "tod:midnight"),
            ("夜", "tod:night"),
            ("深夜", "tod:midnight"),
            ("平日", "cal:weekday"),
            ("週末", "cal:weekend"),
            ("春", "cal:spring"),
            ("夏", "cal:summer"),
            ("秋", "cal:autumn"),
            ("冬", "cal:winter"),
        ] {
            let mut from = 0usize;
            while let Some(rel) = text[from..].find(pat) {
                let pos = from + rel;
                let end = pos + pat.len();
                // Avoid splitting `午前9時` / `午後2時` clock prefixes or `朝食`/`夕食`.
                let next_is_digit = text[end..]
                    .chars()
                    .next()
                    .is_some_and(|c| digit_value(c).is_some());
                let next_is_meal = text[end..].starts_with('食');
                if !next_is_digit
                    && !next_is_meal
                    && !out
                        .iter()
                        .any(|t: &TemporalToken| pos >= t.start && pos < t.end)
                {
                    out.push(TemporalToken {
                        anchor: TemporalAnchor::TimeOfDay(key.to_string()),
                        key: key.to_string(),
                        start: pos,
                        end,
                    });
                }
                from = end;
            }
        }
        out.sort_by_key(|t| t.start);
        return out;
    }

    for (phrase, key) in [
        ("après-midi", "tod:afternoon"),
        ("meio-dia", "tod:noon"),
        ("meia-noite", "tod:midnight"),
        ("en semaine", "cal:weekday"),
        ("entre semana", "cal:weekday"),
        ("giorni feriali", "cal:weekday"),
        ("dias úteis", "cal:weekday"),
        ("fin de semana", "cal:weekend"),
        ("fine settimana", "cal:weekend"),
        ("fim de semana", "cal:weekend"),
        ("week-end", "cal:weekend"),
    ] {
        let mut from = 0usize;
        while let Some((pos, end)) = find_phrase_boundary_from(text, phrase, from) {
            out.push(TemporalToken {
                anchor: TemporalAnchor::TimeOfDay(key.to_string()),
                key: key.to_string(),
                start: pos,
                end,
            });
            from = end.max(from + 1);
        }
    }

    for (off, raw_w) in text.unicode_word_indices() {
        let end = off + raw_w.len();
        if out.iter().any(|t| off >= t.start && off < t.end) {
            continue;
        }
        let clean_raw = strip_latin_elision(raw_w);
        let w = clean_raw.to_lowercase();
        let prev = preceding_word_lower(text, off).unwrap_or_default();
        let key = match w.as_str() {
            "morning" | "morgens" | "vormittag" | "vormittags" | "matin" | "matins" | "matinée"
            | "mattina" | "mattino" | "stamattina" | "manhã" | "ochtend" | "ochtends"
            | "voormiddag" | "vanmorgen" | "vanochtend" => Some("tod:morning"),
            "morgen"
                if lang == "de" && matches!(prev.as_str(), "am" | "des" | "heute" | "jeden") =>
            {
                Some("tod:morning")
            }
            "mañana" if lang == "es" && matches!(prev.as_str(), "la" | "esta") => {
                Some("tod:morning")
            }
            "dawn" | "sunrise" | "morgengrauen" | "aube" | "amanecer" | "alba" | "amanhecer"
            | "dageraad" => Some("tod:dawn"),
            "noon" | "midday" | "mittag" | "mittags" | "midi" | "mediodía" | "mezzogiorno" => {
                Some("tod:noon")
            }
            "afternoon" | "nachmittag" | "nachmittags" | "pomeriggio" | "namiddag"
            | "vanmiddag" => Some("tod:afternoon"),
            "tarde" if matches!(lang, "es" | "pt") => Some("tod:afternoon"),
            "middag" | "middags" if lang == "nl" => Some("tod:afternoon"),
            "dusk" | "sunset" | "abenddämmerung" | "sonnenuntergang" | "crépuscule"
            | "atardecer" | "tramonto" | "crepuscolo" | "anoitecer" | "schemering" => {
                Some("tod:dusk")
            }
            "evening" | "abend" | "abends" | "soir" | "soirée" | "sera" | "serata" | "stasera"
            | "avond" | "avonds" | "vanavond" => Some("tod:evening"),
            "night" | "nacht" | "nachts" | "nuit" | "noche" | "notte" | "stanotte" | "noite"
            | "vannacht" => Some("tod:night"),
            "midnight" | "mitternacht" | "minuit" | "medianoche" | "mezzanotte" | "middernacht" => {
                Some("tod:midnight")
            }
            "weekday" | "weekdays" | "werktags" | "wochentags" | "doordeweeks" | "werkdagen" => {
                Some("cal:weekday")
            }
            "weekend" | "weekends" | "wochenende" | "weekenden" => Some("cal:weekend"),
            "spring" | "frühling" | "printemps" | "primavera" | "lente"
                if matches!(
                    prev.as_str(),
                    "in" | "for"
                        | "during"
                        | "this"
                        | "next"
                        | "last"
                        | "every"
                        | "by"
                        | "until"
                        | "before"
                        | "after"
                        | "from"
                        | "to"
                        | "im"
                        | "ab"
                        | "bis"
                        | "en"
                        | "au"
                        | "dans"
                        | "del"
                        | "nel"
                        | "no"
                        | "na"
                        | "de"
                        | "van"
                        | "tot"
                ) =>
            {
                Some("cal:spring")
            }
            "summer" | "sommer" | "été" | "verano" | "estate" | "verão" | "zomer" => {
                Some("cal:summer")
            }
            "autumn" | "herbst" | "automne" | "otoño" | "autunno" | "outono" | "herfst" => {
                Some("cal:autumn")
            }
            "fall"
                if lang == "en"
                    && matches!(
                        prev.as_str(),
                        "in" | "for"
                            | "during"
                            | "this"
                            | "next"
                            | "last"
                            | "every"
                            | "by"
                            | "until"
                            | "before"
                            | "after"
                            | "from"
                            | "to"
                    ) =>
            {
                Some("cal:autumn")
            }
            "winter" | "hiver" | "invierno" | "inverno" => Some("cal:winter"),
            _ if matches!(lang, "de" | "nl") => {
                let comp_suffixes = [
                    "schicht",
                    "dienst",
                    "ploeg",
                    "pause",
                    "kurs",
                    "termin",
                    "sitzung",
                    "besprechung",
                    "vorstellung",
                    "führung",
                    "zug",
                    "flug",
                ];
                let has_sched_suffix = comp_suffixes
                    .iter()
                    .any(|s| w.ends_with(s) && w.len() > s.len());
                if !has_sched_suffix {
                    None
                } else if w.starts_with("früh")
                    || w.starts_with("morgen")
                    || w.starts_with("vormittag")
                    || w.starts_with("ochtend")
                {
                    Some("tod:morning")
                } else if w.starts_with("nachmittag") || w.starts_with("middag") {
                    Some("tod:afternoon")
                } else if w.starts_with("spät") || w.starts_with("abend") || w.starts_with("avond")
                {
                    Some("tod:evening")
                } else if w.starts_with("nacht") {
                    Some("tod:night")
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some(k) = key {
            out.push(TemporalToken {
                anchor: TemporalAnchor::TimeOfDay(k.to_string()),
                key: k.to_string(),
                start: off,
                end,
            });
        }
    }
    out.sort_by_key(|t| t.start);
    out
}

pub(crate) fn extract_relative_day_tokens(text: &str, lang: &str) -> Vec<TemporalToken> {
    let mut out = Vec::new();
    if lang == "ja" {
        for (pat, key) in [
            ("昨日", "rel:yesterday"),
            ("今日", "rel:today"),
            ("本日", "rel:today"),
            ("明日", "rel:tomorrow"),
        ] {
            let mut from = 0usize;
            while let Some(rel) = text[from..].find(pat) {
                let pos = from + rel;
                let end = pos + pat.len();
                out.push(TemporalToken {
                    anchor: TemporalAnchor::RelativeDay(key.to_string()),
                    key: key.to_string(),
                    start: pos,
                    end,
                });
                from = end;
            }
        }
        out.sort_by_key(|t| t.start);
        return out;
    }

    for (off, raw_w) in text.unicode_word_indices() {
        let w = raw_w.to_lowercase();
        let prev = preceding_word_lower(text, off).unwrap_or_default();
        let key = match w.as_str() {
            "yesterday" | "gestern" | "hier" | "ayer" | "ieri" | "ontem" | "gisteren" => {
                Some("rel:yesterday")
            }
            "today" | "heute" | "aujourd'hui" | "aujourd’hui" | "hoy" | "oggi" | "hoje"
            | "vandaag" => Some("rel:today"),
            "tomorrow" | "demain" | "domani" | "amanhã" => Some("rel:tomorrow"),
            "morgen"
                if matches!(lang, "de" | "nl")
                    && !matches!(
                        prev.as_str(),
                        "am" | "des" | "de" | "heute" | "guten" | "goede"
                    ) =>
            {
                Some("rel:tomorrow")
            }
            "mañana" if lang == "es" && !matches!(prev.as_str(), "la" | "esta" | "toda") => {
                Some("rel:tomorrow")
            }
            _ => None,
        };
        if let Some(k) = key {
            out.push(TemporalToken {
                anchor: TemporalAnchor::RelativeDay(k.to_string()),
                key: k.to_string(),
                start: off,
                end: off + raw_w.len(),
            });
        }
    }
    out
}

fn extract_year_tokens(text: &str, lang: &str) -> Vec<TemporalToken> {
    let mut out = Vec::new();
    for (off, w) in text.unicode_word_indices() {
        if w.len() == 4
            && w.bytes().all(|b| b.is_ascii_digit())
            && let Ok(yr) = w.parse::<u32>()
            && (1900..=2100).contains(&yr)
        {
            let prev = preceding_word_skippable(text, off).unwrap_or_default();
            let next_ja_year = lang == "ja" && text[off + w.len()..].starts_with('年');
            let is_temporal_cue = next_ja_year
                || matches!(
                    prev.as_str(),
                    "in" | "from"
                        | "to"
                        | "until"
                        | "till"
                        | "since"
                        | "before"
                        | "after"
                        | "between"
                        | "im"
                        | "jahr"
                        | "von"
                        | "vom"
                        | "bis"
                        | "auf"
                        | "zu"
                        | "zum"
                        | "ab"
                        | "seit"
                        | "vor"
                        | "nach"
                        | "zwischen"
                        | "en"
                        | "de"
                        | "del"
                        | "a"
                        | "à"
                        | "ao"
                        | "para"
                        | "année"
                        | "jusqu"
                        | "depuis"
                        | "avant"
                        | "après"
                        | "entre"
                        | "desde"
                        | "hasta"
                        | "antes"
                        | "después"
                        | "año"
                        | "nel"
                        | "da"
                        | "dal"
                        | "al"
                        | "per"
                        | "fino"
                        | "prima"
                        | "dopo"
                        | "tra"
                        | "anno"
                        | "em"
                        | "até"
                        | "após"
                        | "ano"
                        | "van"
                        | "tot"
                        | "sinds"
                        | "voor"
                        | "na"
                        | "tussen"
                        | "jaar"
                );
            if is_temporal_cue {
                let key = format!("yr:{yr}");
                out.push(TemporalToken {
                    anchor: TemporalAnchor::Year(key.clone()),
                    key,
                    start: off,
                    end: off + w.len(),
                });
            }
        }
    }
    out
}

fn is_duration_unit_word(word: &str, lang: &str) -> bool {
    duration_unit_code(word, lang).is_some()
}

fn duration_unit_code(word: &str, _lang: &str) -> Option<&'static str> {
    match word {
        "minute" | "minutes" | "min" | "minuten" | "minuto" | "minutos" | "minuti" | "分"
        | "分間" => Some("m"),
        "hour" | "hours" | "hr" | "hrs" | "stunde" | "stunden" | "heure" | "heures" | "hora"
        | "horas" | "ora" | "ore" | "uur" | "uren" | "時間" => Some("h"),
        "day" | "days" | "tag" | "tage" | "tagen" | "jour" | "jours" | "día" | "días"
        | "giorno" | "giorni" | "dia" | "dias" | "dag" | "dagen" | "日" | "日間" => Some("d"),
        "week" | "weeks" | "woche" | "wochen" | "semaine" | "semaines" | "semana" | "semanas"
        | "settimana" | "settimane" | "weken" | "週" | "週間" => Some("w"),
        "month" | "months" | "monat" | "monate" | "monaten" | "mois" | "mes" | "meses" | "mese"
        | "mesi" | "mês" | "maand" | "maanden" | "ヶ月" | "か月" | "カ月" => Some("mo"),
        "year" | "years" | "jahr" | "jahre" | "jahren" | "an" | "ans" | "année" | "années"
        | "año" | "años" | "anno" | "anni" | "ano" | "anos" | "jaar" | "jaren" | "年" | "年間" => {
            Some("y")
        }
        _ => None,
    }
}

pub(crate) fn extract_duration_tokens(text: &str, lang: &str) -> Vec<TemporalToken> {
    let mut out = Vec::new();
    if lang == "ja" {
        for (unit, code) in [
            ("分間", "m"),
            ("時間", "h"),
            ("日間", "d"),
            ("週間", "w"),
            ("か月", "mo"),
            ("ヶ月", "mo"),
            ("年間", "y"),
        ] {
            let mut from = 0usize;
            while let Some(rel) = text[from..].find(unit) {
                let pos = from + rel;
                let before = &text[..pos];
                let mut n_start = pos;
                for (bi, ch) in before.char_indices().rev() {
                    if digit_value(ch).is_some() {
                        n_start = bi;
                    } else {
                        break;
                    }
                }
                if let Some((num, _, _)) = read_two_digits(&before[n_start..]) {
                    let key = format!("dur:{num}{code}");
                    out.push(TemporalToken {
                        anchor: TemporalAnchor::Duration(key.clone()),
                        key,
                        start: n_start,
                        end: pos + unit.len(),
                    });
                }
                from = pos + unit.len();
            }
        }
        out.sort_by_key(|t| t.start);
        return out;
    }

    let words: Vec<(usize, &str)> = text.unicode_word_indices().collect();
    for win in words.windows(2) {
        let (n_off, n_str) = win[0];
        let (u_off, u_str) = win[1];
        if !text[n_off + n_str.len()..u_off]
            .chars()
            .all(char::is_whitespace)
        {
            continue;
        }
        if let Ok(num) = n_str.parse::<u32>()
            && let Some(code) = duration_unit_code(&u_str.to_lowercase(), lang)
        {
            let key = format!("dur:{num}{code}");
            out.push(TemporalToken {
                anchor: TemporalAnchor::Duration(key.clone()),
                key,
                start: n_off,
                end: u_off + u_str.len(),
            });
        }
    }
    out
}

pub(crate) fn extract_schedule_event_tokens(text: &str, lang: &str) -> Vec<TemporalToken> {
    const TABLE: &[(&str, &[&str])] = &[
        (
            "ev:breakfast",
            &[
                "breakfast",
                "frühstück",
                "petit-déjeuner",
                "desayuno",
                "colazione",
                "pequeno-almoço",
                "café da manhã",
                "desjejum",
                "ontbijt",
                "朝食",
                "朝ごはん",
            ],
        ),
        (
            "ev:lunch",
            &[
                "lunch",
                "mittagessen",
                "déjeuner",
                "almuerzo",
                "pranzo",
                "almoço",
                "昼食",
                "ランチ",
            ],
        ),
        (
            "ev:dinner",
            &[
                "dinner",
                "abendessen",
                "dîner",
                "cena",
                "jantar",
                "diner",
                "夕食",
                "ディナー",
            ],
        ),
        (
            "ev:meeting",
            &[
                "meeting",
                "meetings",
                "besprechung",
                "besprechungen",
                "konferenz",
                "réunion",
                "réunions",
                "reunión",
                "reuniones",
                "riunione",
                "riunioni",
                "reunião",
                "reuniões",
                "vergadering",
                "vergaderingen",
                "会議",
                "ミーティング",
            ],
        ),
        (
            "ev:briefing",
            &[
                "briefing",
                "briefings",
                "einweisung",
                "vorbesprechung",
                "compte rendu",
                "sesion informativa",
                "sesión informativa",
                "reunión informativa",
                "ブリーフィング",
                "事前説明",
            ],
        ),
        (
            "ev:presentation",
            &[
                "presentation",
                "presentations",
                "präsentation",
                "présentation",
                "presentación",
                "presentazione",
                "apresentação",
                "presentatie",
                "プレゼン",
                "発表",
            ],
        ),
        (
            "ev:call",
            &[
                "call",
                "calls",
                "called",
                "calling",
                "telefonat",
                "anruf",
                "appel",
                "llamada",
                "chiamata",
                "chamada",
                "ligação",
                "telefoongesprek",
                "通話",
                "電話",
            ],
        ),
        (
            "ev:tour",
            &[
                "tour",
                "tours",
                "führung",
                "visite",
                "recorrido",
                "visita",
                "passeio",
                "rondleiding",
                "ツアー",
                "見学",
            ],
        ),
        (
            "ev:train",
            &[
                "train",
                "trains",
                "zug",
                "züge",
                "expresszug",
                "tren",
                "trenes",
                "treno",
                "treni",
                "trem",
                "comboio",
                "trein",
                "treinen",
                "列車",
                "電車",
                "新幹線",
            ],
        ),
        (
            "ev:flight",
            &[
                "flight",
                "flights",
                "flug",
                "flüge",
                "vols",
                "vuelo",
                "vuelos",
                "volo",
                "voli",
                "voo",
                "voos",
                "vlucht",
                "フライト",
                "航空便",
                "飛行機",
            ],
        ),
        (
            "ev:bus",
            &[
                "bus",
                "shuttle",
                "autobus",
                "autobús",
                "autocarro",
                "ônibus",
                "バス",
                "シャトル",
            ],
        ),
        (
            "ev:ferry",
            &[
                "ferry",
                "fähre",
                "ferri",
                "traghetto",
                "balsa",
                "veerboot",
                "フェリー",
            ],
        ),
        (
            "ev:clinic",
            &[
                "clinic",
                "klinik",
                "praxis",
                "clinique",
                "clínica",
                "clinica",
                "kliniek",
                "クリニック",
                "診療所",
            ],
        ),
        (
            "ev:office",
            &[
                "office",
                "büro",
                "bureau",
                "oficina",
                "ufficio",
                "escritório",
                "kantoor",
                "オフィス",
                "事務所",
            ],
        ),
        (
            "ev:library",
            &[
                "library",
                "bibliothek",
                "bibliothèque",
                "biblioteca",
                "bibliotheek",
                "図書館",
            ],
        ),
        (
            "ev:museum",
            &["museum", "musée", "museo", "museu", "博物館", "美術館"],
        ),
        (
            "ev:pharmacy",
            &[
                "pharmacy",
                "apotheke",
                "pharmacie",
                "farmacia",
                "farmácia",
                "apotheek",
                "薬局",
            ],
        ),
        (
            "ev:exam",
            &[
                "exam", "exams", "klausur", "examen", "esame", "exame", "tentamen", "試験",
            ],
        ),
        (
            "ev:class",
            &[
                "class",
                "classes",
                "lecture",
                "lectures",
                "vorlesung",
                "unterricht",
                "cours",
                "clase",
                "lezione",
                "aula",
                "授業",
                "講義",
            ],
        ),
        (
            "ev:shift",
            &[
                "shift",
                "shifts",
                "schicht",
                "équipe",
                "turno",
                "dienst",
                "シフト",
                "勤務",
            ],
        ),
        (
            "ev:delivery",
            &[
                "delivery",
                "deliveries",
                "lieferung",
                "zustellung",
                "livraison",
                "entrega",
                "consegna",
                "levering",
                "bezorging",
                "配達",
                "配送",
            ],
        ),
        (
            "ev:pickup",
            &[
                "pickup",
                "pick-up",
                "abholung",
                "retrait",
                "recogida",
                "ritiro",
                "recolha",
                "retirada",
                "ophalen",
                "afhalen",
                "受け取り",
                "受取",
            ],
        ),
        (
            "ev:inspection",
            &[
                "inspection",
                "inspektion",
                "contrôle",
                "inspección",
                "ispezione",
                "inspeção",
                "inspectie",
                "点検",
                "検査",
            ],
        ),
        (
            "ev:review",
            &[
                "review",
                "reviews",
                "überprüfung",
                "révision",
                "revisión",
                "revisione",
                "revisão",
                "beoordeling",
                "レビュー",
                "確認",
                "審査",
            ],
        ),
        (
            "ev:submission",
            &[
                "submit",
                "submits",
                "submitted",
                "submitting",
                "submission",
                "einreichen",
                "abgabe",
                "abgeben",
                "soumettre",
                "soumission",
                "dépôt",
                "enviar",
                "envíe",
                "presentación",
                "inviare",
                "invio",
                "envie",
                "submissão",
                "indienen",
                "indiening",
                "提出",
                "申請",
            ],
        ),
        (
            "ev:approval",
            &[
                "sign",
                "signs",
                "signed",
                "signing",
                "signature",
                "approve",
                "approval",
                "unterschreiben",
                "unterschrift",
                "genehmigung",
                "signer",
                "approbation",
                "firmar",
                "aprobación",
                "firmare",
                "approvazione",
                "assinar",
                "assinatura",
                "aprovação",
                "ondertekenen",
                "handtekening",
                "goedkeuring",
                "署名",
                "承認",
            ],
        ),
        (
            "ev:rehearsal",
            &[
                "rehearsal",
                "répétition",
                "ensayo",
                "ensaio",
                "repetitie",
                "リハーサル",
                "稽古",
            ],
        ),
        (
            "ev:concert",
            &["concert", "konzert", "concierto", "concerto", "コンサート"],
        ),
        (
            "ev:ceremony",
            &[
                "ceremony",
                "zeremonie",
                "cérémonie",
                "ceremonia",
                "cerimonia",
                "cerimônia",
                "ceremonie",
                "式典",
            ],
        ),
        (
            "ev:interview",
            &[
                "interview",
                "vorstellungsgespräch",
                "entretien",
                "entrevista",
                "colloquio",
                "sollicitatiegesprek",
                "面接",
            ],
        ),
        (
            "ev:deadline",
            &[
                "deadline",
                "deadlines",
                "frist",
                "abgabefrist",
                "échéance",
                "plazo",
                "scadenza",
                "prazo",
                "締切",
                "締め切り",
                "期限",
            ],
        ),
        (
            "ev:appointment",
            &[
                "appointment",
                "appointments",
                "termin",
                "termine",
                "rendez-vous",
                "cita",
                "appuntamento",
                "consulta",
                "afspraak",
                "予約",
                "予定",
            ],
        ),
        (
            "ev:registration",
            &[
                "registration",
                "anmeldung",
                "registrierung",
                "inscription",
                "inscripción",
                "iscrizione",
                "inscrição",
                "inschrijving",
                "受付",
                "登録",
            ],
        ),
        (
            "ev:workshop",
            &[
                "workshop",
                "workshops",
                "atelier",
                "laboratorio",
                "ワークショップ",
            ],
        ),
        (
            "ev:session",
            &[
                "session",
                "sessions",
                "sitzung",
                "séance",
                "sesión",
                "sessione",
                "sessão",
                "sessie",
                "セッション",
            ],
        ),
        (
            "ev:checkin",
            &[
                "checkin",
                "check-in",
                "check-ins",
                "checked-in",
                "check in",
                "checks in",
                "checked in",
                "einchecken",
                "eincheckt",
                "enregistrement",
                "facturación",
                "inchecken",
                "incheckt",
                "チェックイン",
            ],
        ),
        (
            "ev:checkout",
            &[
                "checkout",
                "check-out",
                "check-outs",
                "checked-out",
                "check out",
                "checks out",
                "checked out",
                "auschecken",
                "auscheckt",
                "uitchecken",
                "uitcheckt",
                "チェックアウト",
                "退館",
                "退室",
            ],
        ),
        (
            "ev:departure",
            &[
                "depart",
                "departs",
                "departed",
                "departing",
                "departure",
                "departures",
                "takeoff",
                "take-off",
                "abfahrt",
                "abfahrtszeit",
                "abflug",
                "abflugzeit",
                "abfährt",
                "abfahren",
                "fährt ab",
                "départ",
                "départs",
                "décollage",
                "décolle",
                "partir",
                "salida",
                "salidas",
                "partenza",
                "partenze",
                "partida",
                "saída",
                "vertrek",
                "vertrektijd",
                "vertrekt",
                "vertrekken",
                "出発",
                "発車",
                "離陸",
                "出航",
            ],
        ),
        (
            "ev:arrival",
            &[
                "arrive",
                "arrives",
                "arrived",
                "arriving",
                "arrival",
                "arrivals",
                "lands",
                "landed",
                "landing",
                "ankunft",
                "ankunftszeit",
                "landung",
                "landet",
                "arrivée",
                "arriver",
                "atterrissage",
                "atterrit",
                "llegada",
                "llegadas",
                "llega",
                "llegan",
                "arrivo",
                "arrivi",
                "arriva",
                "arrivano",
                "chegada",
                "chega",
                "chegam",
                "aankomst",
                "aankomsttijd",
                "aankomen",
                "到着",
                "着陸",
                "入港",
            ],
        ),
        (
            "ev:return",
            &[
                "return",
                "returns",
                "returned",
                "returning",
                "rückkehr",
                "rückgabe",
                "retour",
                "retourne",
                "revient",
                "regreso",
                "vuelta",
                "devolución",
                "regresa",
                "vuelve",
                "ritorno",
                "restituzione",
                "ritorna",
                "torna",
                "retorno",
                "devolução",
                "volta",
                "retorna",
                "terugkeer",
                "terugkomst",
                "teruggave",
                "terugkeren",
                "帰国",
                "帰宅",
                "帰着",
            ],
        ),
        (
            "ev:opening",
            &[
                "opens",
                "opened",
                "opening",
                "öffnung",
                "öffnungszeit",
                "eröffnung",
                "öffnet",
                "öffnen",
                "ouverture",
                "ouvre",
                "ouvrent",
                "apertura",
                "abre",
                "abren",
                "apre",
                "aprono",
                "abertura",
                "abrem",
                "openingstijd",
                "opent",
                "openen",
                "開館",
                "開店",
                "開場",
                "開演",
            ],
        ),
        (
            "ev:closing",
            &[
                "closes",
                "closed",
                "closing",
                "schließung",
                "schließungszeit",
                "schließt",
                "schließen",
                "fermeture",
                "ferme",
                "ferment",
                "cierre",
                "cierra",
                "cierran",
                "chiusura",
                "chiude",
                "chiudono",
                "fechamento",
                "fecha",
                "fecham",
                "sluiting",
                "sluitingstijd",
                "sluit",
                "sluiten",
                "閉館",
                "閉店",
                "閉場",
                "閉演",
            ],
        ),
        (
            "ev:maintenance",
            &[
                "maintenance",
                "wartung",
                "mantenimiento",
                "manutenzione",
                "manutenção",
                "onderhoud",
                "メンテナンス",
                "保守",
            ],
        ),
        (
            "ev:boarding",
            &[
                "board",
                "boards",
                "boarded",
                "boarding",
                "einsteigen",
                "einstieg",
                "steigt ein",
                "embarquement",
                "embarque",
                "embarcar",
                "abordaje",
                "imbarco",
                "instappen",
                "stapt in",
                "搭乗",
                "乗船",
            ],
        ),
        (
            "ev:gate",
            &[
                "gate",
                "gates",
                "flugsteig",
                "porte",
                "puerta",
                "porta",
                "portão",
                "uitgang",
                "ゲート",
                "搭乗口",
            ],
        ),
        (
            "ev:counter",
            &[
                "counter",
                "desk",
                "schalter",
                "guichet",
                "mostrador",
                "sportello",
                "balcão",
                "balie",
                "窓口",
                "カウンター",
            ],
        ),
        (
            "ev:keynote",
            &[
                "keynote",
                "keynotes",
                "eröffnungsrede",
                "discours",
                "基調講演",
            ],
        ),
        (
            "ev:talk",
            &[
                "talk",
                "talks",
                "vortrag",
                "vorträge",
                "charla",
                "palestra",
                "lezing",
                "講演",
                "トーク",
            ],
        ),
        (
            "ev:test",
            &[
                "test",
                "tests",
                "tested",
                "testing",
                "prüfung",
                "prueba",
                "prova",
                "teste",
                "toets",
                "テスト",
            ],
        ),
        (
            "ev:repair",
            &[
                "repair",
                "repairs",
                "reparatur",
                "réparation",
                "reparación",
                "riparazione",
                "reparo",
                "reparatie",
                "修理",
            ],
        ),
        (
            "ev:upgrade",
            &[
                "upgrade",
                "upgrades",
                "aktualisierung",
                "actualización",
                "aggiornamento",
                "atualização",
                "アップグレード",
            ],
        ),
        (
            "ev:launch",
            &[
                "launch",
                "launches",
                "release",
                "releases",
                "einführung",
                "lancement",
                "lanzamiento",
                "lancio",
                "lançamento",
                "lancering",
                "発売",
                "リリース",
                "公開",
            ],
        ),
        (
            "ev:show",
            &[
                "show",
                "shows",
                "vorstellung",
                "aufführung",
                "spectacle",
                "espectáculo",
                "spettacolo",
                "espetáculo",
                "voorstelling",
                "公演",
                "ショー",
            ],
        ),
        (
            "ev:tea",
            &[
                "tea", "teatime", "tee", "thé", "té", "tè", "chá", "thee", "お茶",
            ],
        ),
        ("ev:brunch", &["brunch", "ブランチ"]),
        (
            "ev:consultation",
            &[
                "consultation",
                "beratung",
                "sprechstunde",
                "consiglio",
                "consulenza",
                "overleg",
                "相談",
            ],
        ),
        (
            "ev:surgery",
            &[
                "surgery",
                "operation",
                "eingriff",
                "chirurgie",
                "cirugía",
                "chirurgia",
                "cirurgia",
                "operatie",
                "手術",
            ],
        ),
        (
            "ev:checkup",
            &[
                "checkup",
                "check-up",
                "untersuchung",
                "vorsorge",
                "chequeo",
                "controllo",
                "controle",
                "健診",
                "検診",
            ],
        ),
        (
            "ev:backup",
            &[
                "backup",
                "backups",
                "datensicherung",
                "sicherung",
                "sauvegarde",
                "respaldo",
                "バックアップ",
            ],
        ),
        (
            "ev:lock",
            &[
                "lock",
                "locks",
                "locked",
                "locking",
                "lockdown",
                "sperre",
                "verriegelung",
                "verrouillage",
                "bloqueo",
                "blocco",
                "bloqueio",
                "vergrendeling",
                "施錠",
                "ロック",
            ],
        ),
        (
            "ev:curfew",
            &[
                "curfew",
                "ausgangssperre",
                "couvre-feu",
                "toque de queda",
                "coprifuoco",
                "toque de recolher",
                "avondklok",
                "門限",
            ],
        ),
        (
            "ev:layover",
            &[
                "layover",
                "zwischenstopp",
                "aufenthalt",
                "escale",
                "escala",
                "scalo",
                "tussenstop",
                "乗り継ぎ",
                "経由",
            ],
        ),
        (
            "ev:tram",
            &[
                "tram",
                "streetcar",
                "subway",
                "metro",
                "straßenbahn",
                "tranvía",
                "métro",
                "metrô",
                "路面電車",
                "地下鉄",
            ],
        ),
        (
            "ev:audit",
            &["audit", "audits", "auditoría", "auditoria", "監査"],
        ),
        (
            "ev:restart",
            &[
                "restart",
                "reboot",
                "shutdown",
                "neustart",
                "redémarrage",
                "reinicio",
                "riavvio",
                "reinício",
                "herstart",
                "再起動",
            ],
        ),
        (
            "ev:issuance",
            &[
                "issue",
                "issued",
                "issuance",
                "ausgabe",
                "ausstellung",
                "émission",
                "délivrance",
                "emisión",
                "emissione",
                "emissão",
                "uitgifte",
                "afgifte",
                "発行",
                "交付",
            ],
        ),
        (
            "ev:expiration",
            &[
                "expire",
                "expires",
                "expired",
                "expiration",
                "expiry",
                "ablauf",
                "verfall",
                "verfällt",
                "expira",
                "scadenza",
                "scade",
                "expiração",
                "validade",
                "vervaldatum",
                "verloopt",
                "失効",
                "満了",
            ],
        ),
        (
            "ev:installation",
            &[
                "install",
                "installation",
                "einbau",
                "montage",
                "instalación",
                "installazione",
                "instalação",
                "installatie",
                "設置",
                "導入",
            ],
        ),
        (
            "ev:training",
            &[
                "training",
                "schulung",
                "formation",
                "capacitación",
                "formación",
                "formazione",
                "formação",
                "treinamento",
                "opleiding",
                "研修",
                "トレーニング",
            ],
        ),
        (
            "ev:setup",
            &[
                "setup",
                "set-up",
                "aufbau",
                "einrichtung",
                "préparation",
                "montaje",
                "preparación",
                "allestimento",
                "preparazione",
                "montagem",
                "opbouw",
                "準備",
                "設営",
            ],
        ),
        (
            "ev:cleanup",
            &[
                "cleanup",
                "clean-up",
                "cleaning",
                "abbau",
                "reinigung",
                "nettoyage",
                "limpieza",
                "pulizia",
                "limpeza",
                "opruimen",
                "schoonmaak",
                "片付け",
                "清掃",
            ],
        ),
        (
            "ev:loading",
            &[
                "loading",
                "beladung",
                "verladung",
                "chargement",
                "carga",
                "caricamento",
                "carregamento",
                "laden",
                "積み込み",
                "搬入",
            ],
        ),
        (
            "ev:unloading",
            &[
                "unloading",
                "entladung",
                "déchargement",
                "descarga",
                "scarico",
                "descarregamento",
                "lossen",
                "荷降ろし",
                "搬出",
            ],
        ),
        (
            "ev:payment",
            &[
                "payment",
                "zahlung",
                "bezahlung",
                "paiement",
                "pago",
                "pagamento",
                "betaling",
                "支払い",
                "決済",
            ],
        ),
        (
            "ev:screening",
            &[
                "screening",
                "vorführung",
                "projektion",
                "projection",
                "proyección",
                "proiezione",
                "exibição",
                "vertoning",
                "上映",
            ],
        ),
        (
            "ev:reception",
            &[
                "reception",
                "empfang",
                "réception",
                "recepción",
                "ricevimento",
                "recepção",
                "receptie",
                "レセプション",
                "懇親会",
            ],
        ),
        (
            "ev:orientation",
            &[
                "orientation",
                "orientierung",
                "accueil",
                "orientación",
                "orientamento",
                "orientação",
                "oriëntatie",
                "オリエンテーション",
            ],
        ),
        (
            "ev:transfer",
            &[
                "transfer",
                "umstieg",
                "wechsel",
                "correspondance",
                "transbordo",
                "trasferimento",
                "baldeação",
                "overstap",
                "乗換",
                "乗り換え",
                "移動",
            ],
        ),
        (
            "ev:handover",
            &[
                "handover",
                "hand-over",
                "übergabe",
                "remise",
                "passaggio",
                "overdracht",
                "引き継ぎ",
                "引継ぎ",
            ],
        ),
        (
            "ev:announcement",
            &[
                "announcement",
                "ankündigung",
                "annonce",
                "anuncio",
                "annuncio",
                "anúncio",
                "aankondiging",
                "告知",
                "アナウンス",
            ],
        ),
        (
            "ev:shop",
            &[
                "shop",
                "shops",
                "store",
                "stores",
                "geschäft",
                "laden",
                "magasin",
                "boutique",
                "tienda",
                "negozio",
                "loja",
                "winkel",
                "店",
                "店舗",
            ],
        ),
        (
            "ev:bank",
            &["bank", "banks", "banque", "banco", "banca", "銀行"],
        ),
        (
            "ev:hotel",
            &["hotel", "hotels", "hôtel", "albergo", "ホテル"],
        ),
        (
            "ev:restaurant",
            &["restaurant", "restaurante", "ristorante", "レストラン"],
        ),
        (
            "ev:hospital",
            &[
                "hospital",
                "krankenhaus",
                "hôpital",
                "ospedale",
                "ziekenhuis",
                "病院",
            ],
        ),
        (
            "ev:school",
            &[
                "school", "schule", "école", "escuela", "scuola", "escola", "学校",
            ],
        ),
        (
            "ev:station",
            &[
                "station",
                "bahnhof",
                "gare",
                "estación",
                "stazione",
                "estação",
                "駅",
            ],
        ),
        (
            "ev:airport",
            &[
                "airport",
                "flughafen",
                "aéroport",
                "aeropuerto",
                "aeroporto",
                "luchthaven",
                "空港",
            ],
        ),
        (
            "ev:pool",
            &[
                "pool",
                "schwimmbad",
                "piscine",
                "piscina",
                "zwembad",
                "プール",
            ],
        ),
        (
            "ev:gym",
            &[
                "gym",
                "fitnessstudio",
                "palestra",
                "academia",
                "sportschool",
                "ジム",
            ],
        ),
        (
            "ev:report",
            &[
                "report",
                "reports",
                "bericht",
                "rapport",
                "informe",
                "relazione",
                "relatório",
                "verslag",
                "報告",
                "報告書",
                "レポート",
            ],
        ),
        (
            "ev:invoice",
            &[
                "invoice",
                "invoices",
                "rechnung",
                "facture",
                "factura",
                "fattura",
                "fatura",
                "factuur",
                "請求書",
            ],
        ),
        (
            "ev:contract",
            &[
                "contract",
                "contracts",
                "vertrag",
                "contrat",
                "contrato",
                "contratto",
                "契約",
                "契約書",
            ],
        ),
        (
            "ev:form",
            &[
                "form",
                "forms",
                "formular",
                "formulaire",
                "formulario",
                "modulo",
                "formulário",
                "formulier",
                "申込書",
                "フォーム",
            ],
        ),
        (
            "ev:order",
            &[
                "order",
                "orders",
                "bestellung",
                "commande",
                "pedido",
                "ordine",
                "bestelling",
                "注文",
            ],
        ),
        (
            "ev:ticket",
            &[
                "ticket",
                "tickets",
                "fahrkarte",
                "billet",
                "billete",
                "biglietto",
                "bilhete",
                "kaartje",
                "チケット",
                "切符",
            ],
        ),
        (
            "ev:break",
            &["break", "pause", "pausa", "pauze", "descanso", "休憩"],
        ),
        (
            "ev:summary",
            &[
                "summary",
                "zusammenfassung",
                "résumé",
                "resumen",
                "riassunto",
                "resumo",
                "samenvatting",
                "要約",
            ],
        ),
        (
            "ev:deposit",
            &[
                "deposit",
                "anzahlung",
                "acompte",
                "depósito",
                "acconto",
                "aanbetaling",
                "手付金",
                "デポジット",
            ],
        ),
        (
            "ev:email",
            &["email", "e-mail", "emails", "correo", "メール"],
        ),
        (
            "ev:shipment",
            &[
                "shipment",
                "parcel",
                "package",
                "paket",
                "sendung",
                "colis",
                "paquete",
                "pacco",
                "encomenda",
                "pakket",
                "小包",
                "荷物",
            ],
        ),
        (
            "ev:conference",
            &[
                "conference",
                "conferences",
                "seminar",
                "seminars",
                "konferenz",
                "conférence",
                "séminaire",
                "conferencia",
                "seminario",
                "conferenza",
                "conferência",
                "conferentie",
                "カンファレンス",
                "セミナー",
                "学会",
            ],
        ),
        (
            "ev:exhibition",
            &[
                "exhibition",
                "fair",
                "ausstellung",
                "messe",
                "exposition",
                "foire",
                "exposición",
                "feria",
                "mostra",
                "fiera",
                "exposição",
                "feira",
                "tentoonstelling",
                "beurs",
                "展示会",
                "博覧会",
            ],
        ),
        (
            "ev:cafe",
            &[
                "cafe",
                "café",
                "bakery",
                "bäckerei",
                "boulangerie",
                "panadería",
                "panetteria",
                "padaria",
                "bakkerij",
                "カフェ",
                "喫茶店",
                "パン屋",
            ],
        ),
        (
            "ev:gallery",
            &[
                "gallery",
                "theater",
                "theatre",
                "galerie",
                "galería",
                "galleria",
                "galeria",
                "teatro",
                "ギャラリー",
                "劇場",
            ],
        ),
        (
            "ev:harbor",
            &[
                "harbor", "harbour", "port", "hafen", "puerto", "porto", "haven", "港",
            ],
        ),
        (
            "ev:market",
            &[
                "market", "markets", "markt", "marché", "mercado", "mercato", "市場",
            ],
        ),
        (
            "ev:hall",
            &[
                "hall",
                "halle",
                "salle",
                "salón",
                "sala",
                "salão",
                "zaal",
                "ホール",
            ],
        ),
        (
            "ev:room",
            &[
                "room",
                "rooms",
                "raum",
                "zimmer",
                "chambre",
                "habitación",
                "stanza",
                "quarto",
                "kamer",
                "部屋",
            ],
        ),
        (
            "ev:lobby",
            &["lobby", "foyer", "vestíbulo", "atrio", "hal", "ロビー"],
        ),
        (
            "ev:warehouse",
            &[
                "warehouse",
                "depot",
                "lager",
                "entrepôt",
                "almacén",
                "magazzino",
                "armazém",
                "magazijn",
                "倉庫",
            ],
        ),
        (
            "ev:booking",
            &[
                "booking",
                "bookings",
                "reservation",
                "reservations",
                "reservierung",
                "buchung",
                "réservation",
                "reserva",
                "prenotazione",
                "boeking",
                "reservering",
                "予約受付",
            ],
        ),
        (
            "ev:service",
            &[
                "service",
                "services",
                "support",
                "wartezimmer",
                "kundendienst",
                "service client",
                "atención",
                "servicio",
                "servizio",
                "serviço",
                "servicebalie",
                "サービス",
                "サポート",
            ],
        ),
        (
            "ev:downtime",
            &[
                "downtime",
                "outage",
                "ausfallzeit",
                "interruption",
                "interrupción",
                "interruzione",
                "interrupção",
                "onderbreking",
                "停止",
                "ダウンタイム",
            ],
        ),
        (
            "ev:deployment",
            &[
                "deployment",
                "migration",
                "onboarding",
                "bereitstellung",
                "déploiement",
                "despliegue",
                "distribuzione",
                "implantação",
                "implementatie",
                "デプロイ",
                "移行",
            ],
        ),
        (
            "ev:snack",
            &[
                "snack",
                "coffee",
                "kaffee",
                "café",
                "merienda",
                "merenda",
                "lanche",
                "tussendoortje",
                "軽食",
                "コーヒー",
            ],
        ),
    ];

    // Language-scoped aliases prevent cross-language homonyms such as `les` (NL class vs FR article),
    // `taller` (ES workshop vs EN comparative), `vol` (FR flight vs NL full), `probe` (DE rehearsal
    // vs EN probe), `firma` (ES/IT signature vs DE company), `part` (FR departs), `sale` (ES departs).
    const SCOPED_TABLE: &[(&str, &str, &[&str])] = &[
        ("en", "ev:sale", &["sale", "sales"]),
        ("de", "ev:sale", &["ausverkauf"]),
        ("fr", "ev:sale", &["solde", "soldes"]),
        ("es", "ev:sale", &["rebajas", "venta"]),
        ("it", "ev:sale", &["saldi", "vendita"]),
        ("pt", "ev:sale", &["saldos", "liquidação"]),
        ("nl", "ev:sale", &["uitverkoop"]),
        ("de", "ev:rehearsal", &["probe"]),
        ("fr", "ev:flight", &["vol"]),
        ("fr", "ev:departure", &["part"]),
        ("es", "ev:workshop", &["taller"]),
        ("es", "ev:departure", &["sale"]),
        ("es", "ev:approval", &["firma"]),
        ("it", "ev:approval", &["firma"]),
        ("nl", "ev:class", &["les"]),
    ];

    let mut found = Vec::new();
    if lang == "ja" {
        for &(key, aliases) in TABLE {
            for alias in aliases {
                let mut search_from = 0usize;
                while let Some(rel) = text[search_from..].find(alias) {
                    let pos = search_from + rel;
                    let end = pos + alias.len();
                    if !found
                        .iter()
                        .any(|t: &TemporalToken| pos >= t.start && pos < t.end)
                    {
                        found.push(TemporalToken {
                            anchor: TemporalAnchor::Event(key.to_string()),
                            key: key.to_string(),
                            start: pos,
                            end,
                        });
                    }
                    search_from = end;
                }
            }
        }
        found.sort_by_key(|t| t.start);
        return found;
    }

    let words_with_offsets: Vec<(usize, &str, String)> = text
        .unicode_word_indices()
        .map(|(off, w)| (off, w, w.to_lowercase()))
        .collect();
    for &(offset, raw_word, ref w_lower) in &words_with_offsets {
        let stem_lower = strip_latin_elision(w_lower);
        let mut matched_key = TABLE
            .iter()
            .find(|&&(_, aliases)| {
                aliases.iter().any(|alias| {
                    !alias.contains('-')
                        && !alias.contains(' ')
                        && (w_lower == alias || stem_lower == *alias)
                })
            })
            .map(|&(key, _)| key);
        if matched_key.is_none() {
            matched_key = SCOPED_TABLE
                .iter()
                .find(|&&(alias_lang, _, aliases)| {
                    alias_lang == lang
                        && aliases
                            .iter()
                            .any(|alias| w_lower == alias || stem_lower == *alias)
                })
                .map(|&(_, key, _)| key);
        }
        if let Some(key) = matched_key {
            found.push(TemporalToken {
                anchor: TemporalAnchor::Event(key.to_string()),
                key: key.to_string(),
                start: offset,
                end: offset + raw_word.len(),
            });
        }
    }
    if matches!(lang, "de" | "nl") {
        let sep_rules: &[(&str, &[&str], &str)] = match lang {
            "de" => &[
                ("ev:submission", &["reichen", "reicht", "reichte"], "ein"),
                ("ev:submission", &["geben", "gibt", "gab"], "ab"),
                ("ev:checkin", &["checken", "checkt", "checkte"], "ein"),
                ("ev:checkout", &["checken", "checkt", "checkte"], "aus"),
                ("ev:registration", &["melden", "meldet", "meldete"], "an"),
                ("ev:arrival", &["komm", "komme", "kommt", "kam"], "an"),
                ("ev:return", &["kehr", "kehre", "kehrt", "kehrte"], "zurück"),
            ],
            "nl" => &[
                (
                    "ev:submission",
                    &["dienen", "dient", "diende", "dien"],
                    "in",
                ),
                ("ev:checkin", &["checken", "checkt", "check"], "in"),
                ("ev:checkout", &["checken", "checkt", "check"], "uit"),
                ("ev:arrival", &["kom", "komt", "komen", "kwam"], "aan"),
                ("ev:return", &["keer", "keert", "keren", "keerde"], "terug"),
            ],
            _ => &[],
        };
        for &(key, stems, particle) in sep_rules {
            if let Some(&(off, raw_w, _)) = words_with_offsets
                .iter()
                .find(|(_, _, wl)| stems.contains(&wl.as_str()))
                && words_with_offsets.iter().any(|(_, _, wl)| wl == particle)
                && !found.iter().any(|t| off >= t.start && off < t.end)
            {
                found.push(TemporalToken {
                    anchor: TemporalAnchor::Event(key.to_string()),
                    key: key.to_string(),
                    start: off,
                    end: off + raw_w.len(),
                });
            }
        }
    }
    for &(key, aliases) in TABLE {
        for alias in aliases {
            if alias.contains('-') || alias.contains(' ') {
                let mut search_from = 0usize;
                while let Some((pos, end)) = find_phrase_boundary_from(text, alias, search_from) {
                    if !found.iter().any(|t| pos < t.end && end > t.start) {
                        found.push(TemporalToken {
                            anchor: TemporalAnchor::Event(key.to_string()),
                            key: key.to_string(),
                            start: pos,
                            end,
                        });
                    }
                    search_from = end.max(search_from + 1);
                }
            }
        }
    }
    found.sort_by_key(|t| t.start);
    found
}

fn strip_ja_temporal_particle(tail: &str) -> &str {
    for p in ["から", "まで", "より", "に", "で", "へ", "の"] {
        if let Some(rest) = tail.strip_prefix(p) {
            return rest;
        }
    }
    tail
}

fn find_replaced_temporal_token(
    text: &str,
    tokens: &[TemporalToken],
    lang: &str,
) -> Option<TemporalAnchor> {
    if lang == "ja" {
        let mut found: Option<TemporalAnchor> = None;
        for t in tokens {
            if !text.is_char_boundary(t.end) {
                continue;
            }
            let tail = text[t.end..].trim_start();
            let after_p = strip_ja_temporal_particle(tail);
            let is_rep = tail.starts_with("の代わりに")
                || after_p.starts_with("ではなく")
                || after_p.starts_with("ではなくて")
                || after_p.starts_with("じゃなく");
            if is_rep {
                match &found {
                    None => found = Some(t.anchor.clone()),
                    Some(prev) if prev != &t.anchor => return None,
                    _ => {}
                }
            }
        }
        return found;
    }
    let markers: &[&str] = match lang {
        "en" => &["instead of", "rather than"],
        "de" => &["statt", "anstatt"],
        "fr" => &["au lieu de", "au lieu du", "au lieu des"],
        "es" => &["en lugar de", "en lugar del", "en vez de", "en vez del"],
        "it" => &[
            "invece di",
            "invece del",
            "invece della",
            "invece delle",
            "invece che",
            "anziché",
        ],
        "pt" => &[
            "em vez de",
            "em vez do",
            "em vez da",
            "em vez das",
            "em vez dos",
            "no lugar de",
            "no lugar do",
            "no lugar da",
            "ao invés de",
            "ao invés das",
        ],
        "nl" => &["in plaats van"],
        _ => return None,
    };
    let mut found: Option<TemporalAnchor> = None;
    for t in tokens {
        if !text.is_char_boundary(t.start) {
            continue;
        }
        let prefix_owned = text[..t.start].to_lowercase();
        let mut prefix = prefix_owned.trim_end();
        for _ in 0..4 {
            if markers.iter().any(|m| {
                prefix
                    .strip_suffix(*m)
                    .is_some_and(|b| b.is_empty() || b.ends_with(|c: char| !c.is_alphanumeric()))
            }) {
                match &found {
                    None => found = Some(t.anchor.clone()),
                    Some(prev) if prev != &t.anchor => return None,
                    _ => {}
                }
                break;
            }
            let Some((head, tail_word)) = prefix.rsplit_once(char::is_whitespace) else {
                break;
            };
            if matches!(
                tail_word,
                "at" | "on"
                    | "in"
                    | "by"
                    | "from"
                    | "to"
                    | "the"
                    | "um"
                    | "am"
                    | "dem"
                    | "der"
                    | "den"
                    | "das"
                    | "die"
                    | "à"
                    | "a"
                    | "au"
                    | "aux"
                    | "le"
                    | "les"
                    | "du"
                    | "des"
                    | "en"
                    | "alle"
                    | "all'"
                    | "alla"
                    | "il"
                    | "lo"
                    | "gli"
                    | "i"
                    | "del"
                    | "della"
                    | "dal"
                    | "dalla"
                    | "às"
                    | "as"
                    | "ao"
                    | "las"
                    | "los"
                    | "el"
                    | "la"
                    | "do"
                    | "da"
                    | "os"
                    | "o"
                    | "no"
                    | "na"
                    | "em"
                    | "om"
                    | "op"
                    | "het"
                    | "de"
            ) {
                prefix = head.trim_end();
                continue;
            }
            break;
        }
    }
    found
}

fn find_negated_temporal_token(
    text: &str,
    tokens: &[TemporalToken],
    lang: &str,
) -> Option<TemporalAnchor> {
    if lang == "ja" {
        let mut found: Option<TemporalAnchor> = None;
        for t in tokens {
            if !text.is_char_boundary(t.end) {
                continue;
            }
            let tail = text[t.end..].trim_start();
            let after_p = strip_ja_temporal_particle(tail);
            if after_p.starts_with("ではなくて")
                || after_p.starts_with("ではなく")
                || after_p.starts_with("ではない")
                || after_p.starts_with("ではありません")
                || after_p.starts_with("じゃなくて")
                || after_p.starts_with("じゃない")
            {
                match &found {
                    None => found = Some(t.anchor.clone()),
                    Some(prev) if prev != &t.anchor => return None,
                    _ => {}
                }
            }
        }
        return found;
    }
    let neg_words: &[&str] = match lang {
        "en" => &["no longer", "not"],
        "de" => &["nicht mehr", "nicht"],
        "fr" => &["ne plus", "non pas", "et non", "non", "pas"],
        "es" => &["ya no", "no"],
        "it" => &["non più", "non"],
        "pt" => &["não mais", "não"],
        "nl" => &["niet meer", "niet"],
        _ => return None,
    };
    let mut found: Option<TemporalAnchor> = None;
    for t in tokens {
        if !text.is_char_boundary(t.start) {
            continue;
        }
        let prefix_owned = text[..t.start].to_lowercase();
        let mut prefix = prefix_owned.trim_end();
        for _ in 0..4 {
            let matched_kw = neg_words.iter().any(|nw| {
                prefix
                    .strip_suffix(*nw)
                    .is_some_and(|b| b.is_empty() || b.ends_with(|c: char| !c.is_alphanumeric()))
            }) || (lang == "fr"
                && ["plus", "pas"].iter().any(|nw| {
                    prefix.strip_suffix(*nw).is_some_and(|b| {
                        (b.is_empty() || b.ends_with(|c: char| !c.is_alphanumeric()))
                            && b.rsplit(&[',', ';', '.', ':'][..])
                                .next()
                                .is_some_and(|seg| {
                                    seg.contains("n'")
                                        || seg.contains("n’")
                                        || seg.split_whitespace().any(|w| w == "ne")
                                })
                    })
                }));
            let is_scalar_only = prefix.ends_with("not only")
                || prefix.ends_with("nicht nur")
                || prefix.ends_with("non seulement")
                || prefix.ends_with("pas seulement")
                || prefix.ends_with("no solo")
                || prefix.ends_with("no sólo")
                || prefix.ends_with("non solo")
                || prefix.ends_with("não só")
                || prefix.ends_with("niet alleen");
            if matched_kw && !is_scalar_only {
                match &found {
                    None => found = Some(t.anchor.clone()),
                    Some(prev) if prev != &t.anchor => return None,
                    _ => {}
                }
                break;
            }
            let Some((head, tail_word)) = prefix.rsplit_once(char::is_whitespace) else {
                break;
            };
            if matches!(
                tail_word,
                "at" | "on"
                    | "in"
                    | "by"
                    | "from"
                    | "to"
                    | "the"
                    | "um"
                    | "am"
                    | "dem"
                    | "der"
                    | "den"
                    | "das"
                    | "die"
                    | "à"
                    | "a"
                    | "au"
                    | "aux"
                    | "le"
                    | "les"
                    | "du"
                    | "des"
                    | "en"
                    | "alle"
                    | "allem"
                    | "il"
                    | "lo"
                    | "gli"
                    | "i"
                    | "del"
                    | "della"
                    | "dal"
                    | "dalla"
                    | "às"
                    | "ao"
                    | "as"
                    | "os"
                    | "o"
                    | "las"
                    | "los"
                    | "el"
                    | "la"
                    | "om"
                    | "op"
                    | "het"
                    | "de"
                    | "em"
                    | "no"
                    | "na"
                    | "do"
                    | "da"
            ) {
                prefix = head.trim_end();
                continue;
            }
            break;
        }
    }
    found
}

fn find_contrastive_clause_negated_token(
    text: &str,
    tokens: &[TemporalToken],
    lang: &str,
    locale: &str,
) -> Option<TemporalAnchor> {
    if tokens.len() < 2 {
        return None;
    }
    let uniq_keys: BTreeSet<&str> = tokens.iter().map(|t| t.key.as_str()).collect();
    if uniq_keys.len() < 2 {
        return None;
    }
    let clauses = split_temporal_clauses(text, lang);
    if clauses.len() < 2 {
        return None;
    }

    let bound_markers: &[&str] = match lang {
        "en" => &[
            "before",
            "after",
            "until",
            "till",
            "prior to",
            "earlier than",
            "later than",
        ],
        "de" => &[
            "vor",
            "nach",
            "bis",
            "bevor",
            "nachdem",
            "früher als",
            "später als",
        ],
        "fr" => &["avant", "après", "jusqu", "plus tôt que", "plus tard que"],
        "es" => &["antes", "después", "hasta", "más tarde que"],
        "it" => &["prima", "dopo", "fino", "più tardi di"],
        "pt" => &["antes", "depois", "até", "mais tarde que"],
        "nl" => &["voor", "vóór", "na", "tot", "voordat", "nadat", "later dan"],
        "ja" => &["前", "後", "まで", "以降", "以前"],
        _ => &[],
    };
    let scalar_only: &[&str] = &[
        "not only",
        "nicht nur",
        "non seulement",
        "pas seulement",
        "no solo",
        "no sólo",
        "non solo",
        "não só",
        "niet alleen",
        "だけではなく",
        "だけでなく",
        "ばかりでなく",
    ];

    let mut cursor = 0usize;
    let mut clause_records: Vec<(TemporalAnchor, String, bool)> = Vec::new();
    for clause in &clauses {
        let trimmed = clause.trim();
        if trimmed.is_empty() {
            continue;
        }
        let rel = text[cursor..].find(trimmed)?;
        let c_start = cursor + rel;
        let c_end = c_start + trimmed.len();
        cursor = c_end;

        let in_clause: Vec<&TemporalToken> = tokens
            .iter()
            .filter(|t| t.start >= c_start && t.end <= c_end)
            .collect();
        let clause_keys: BTreeSet<&str> = in_clause.iter().map(|t| t.key.as_str()).collect();
        if clause_keys.len() != 1 {
            continue;
        }
        let tok = in_clause[0];
        let clower = trimmed.to_lowercase();
        if scalar_only.iter().any(|s| clower.contains(s)) {
            return None;
        }
        let has_fr_non = lang == "fr"
            && !clower.contains("non-")
            && find_phrase_boundary_from(trimmed, "non", 0).is_some()
            && !clower.contains("sinon");
        let is_neg = clause_has_negation(trimmed, locale) || has_fr_non;
        if is_neg {
            let local_start = tok.start - c_start;
            let pre = &trimmed[..local_start];
            let post = &trimmed[tok.end - c_start..];
            let bound_in_pre = bound_markers
                .iter()
                .any(|m| find_phrase_boundary_from(pre, m, 0).is_some());
            let bound_in_ja_post = lang == "ja"
                && ["の前", "の後", "より前", "より後", "まで", "以降", "以前"]
                    .iter()
                    .any(|m| post.trim_start().contains(m));
            if bound_in_pre || bound_in_ja_post {
                return None;
            }
        }
        clause_records.push((tok.anchor.clone(), tok.key.clone(), is_neg));
    }

    let neg_records: Vec<&(TemporalAnchor, String, bool)> =
        clause_records.iter().filter(|(_, _, n)| *n).collect();
    if neg_records.len() != 1 {
        return None;
    }
    let neg_key = &neg_records[0].1;
    let has_other_pos = clause_records
        .iter()
        .any(|(_, k, is_neg)| !is_neg && k != neg_key);
    has_other_pos.then(|| neg_records[0].0.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_full_width_and_japanese_meridiem_clocks() {
        let clocks: Vec<String> =
            extract_clock_tokens("午前9時30分から午後2時15分まで、または０９：３０と午後２時半")
                .into_iter()
                .map(|t| t.key)
                .collect();
        assert_eq!(clocks, vec!["09:30", "14:15", "09:30", "14:30"]);
    }

    #[test]
    fn handles_before_after_clause_fronting_and_reversals_across_languages() {
        let en = "Please submit the report before the meeting.";
        let de_ok = "Bitte reichen Sie den Bericht vor der Besprechung ein.";
        let de_fronted = "Bevor die Besprechung beginnt, reichen Sie bitte den Bericht ein.";
        let de_bad = "Bitte reichen Sie den Bericht nach der Besprechung ein.";
        let ja_ok = "会議の前に報告書を提出してください。";
        let ja_topic = "報告書は会議の前に提出してください。";
        let ja_bad = "会議の後に報告書を提出してください。";

        assert!(compare_temporal_frames(en, de_ok, "en", "de").is_none());
        assert!(compare_temporal_frames(en, de_fronted, "en", "de").is_none());
        assert!(compare_temporal_frames(en, ja_ok, "en", "ja").is_none());
        assert!(compare_temporal_frames(en, ja_topic, "en", "ja").is_none());

        assert!(compare_temporal_frames(en, de_bad, "en", "de").is_some());
        assert!(compare_temporal_frames(en, ja_bad, "en", "ja").is_some());
    }

    #[test]
    fn handles_negated_before_and_wait_until_after_equivalence() {
        let en = "Please do not board before 09:15.";
        let es_wait = "Por favor, espere para embarcar hasta después de las 09:15.";
        let de_ok = "Bitte steigen Sie nicht vor 09:15 Uhr ein.";
        let de_bad = "Bitte steigen Sie vor 09:15 Uhr ein.";

        assert!(compare_temporal_frames(en, es_wait, "en", "es").is_none());
        assert!(compare_temporal_frames(en, de_ok, "en", "de").is_none());
        assert!(compare_temporal_frames(en, de_bad, "en", "de").is_some());
    }

    #[test]
    fn catches_shifted_meetings_deadlines_and_single_clause_times() {
        let pairs = [
            (
                "en",
                "de",
                "The 09:30 meeting was moved to 11:00.",
                "Die Besprechung um 09:30 Uhr wurde auf 11:00 Uhr verschoben.",
                "Die Besprechung um 11:00 Uhr wurde auf 09:30 Uhr verschoben.",
            ),
            (
                "en",
                "it",
                "The 09:30 meeting was moved to 11:00.",
                "La riunione delle 09:30 è stata spostata alle 11:00.",
                "La riunione delle 11:00 è stata spostata alle 09:30.",
            ),
            (
                "en",
                "ja",
                "The 09:30 meeting was moved to 11:00.",
                "09:30の会議は11:00に延期されました。",
                "11:00の会議は09:30に延期されました。",
            ),
            (
                "en",
                "fr",
                "The train leaving at 09:30 arrives at 14:05.",
                "Le train partant à 09:30 arrive à 14:05.",
                "Le train partant à 14:05 arrive à 09:30.",
            ),
            (
                "en",
                "ja",
                "The train leaves at 09:30 and arrives at 14:05.",
                "列車は09:30に出発し14:05に到着します。",
                "列車は14:05に出発し09:30に到着します。",
            ),
            (
                "en",
                "es",
                "Arrive before 09:30 and leave after 14:00.",
                "Llegue antes de las 09:30 y salga después de las 14:00.",
                "Llegue después de las 09:30 y salga antes de las 14:00.",
            ),
            (
                "en",
                "pt",
                "The deadline was moved from June 4 to June 12.",
                "O prazo foi alterado de 4 de junho para 12 de junho.",
                "O prazo foi alterado de 12 de junho para 4 de junho.",
            ),
            (
                "en",
                "nl",
                "The departure is 30 minutes earlier.",
                "Het vertrek is 30 minuten eerder.",
                "Het vertrek is 30 minuten later.",
            ),
        ];

        for (src_l, tgt_l, src, good, bad) in pairs {
            assert!(
                compare_temporal_frames(src, good, src_l, tgt_l).is_none(),
                "false alarm on {src_l}->{tgt_l}: {good}"
            );
            assert!(
                compare_temporal_frames(src, bad, src_l, tgt_l).is_some(),
                "missed swap on {src_l}->{tgt_l}: {bad}"
            );
        }
    }

    #[test]
    fn detects_typological_underspecification_alerts() {
        // 1. Clusivity ambiguous vs explicit inclusive/exclusive
        let clus_amb = analyze_underspecification(
            "We will send the report tomorrow.",
            "en",
            "id",
            None,
            true,
            true,
            false,
        );
        assert_eq!(clus_amb.len(), 1);
        assert_eq!(clus_amb[0].code, UnderSpecCode::ClusivityAmbiguous);
        assert_eq!(clus_amb[0].severity, Severity::Info);

        let clus_clear = analyze_underspecification(
            "You and I will send the report tomorrow.",
            "en",
            "id",
            None,
            true,
            true,
            false,
        );
        assert!(clus_clear.is_empty());

        // 2. Evidentiality unspecified vs explicit source marker
        let evid_unspec = analyze_underspecification(
            "Mara arrived in Ankara yesterday.",
            "en",
            "tr",
            None,
            true,
            true,
            false,
        );
        assert_eq!(evid_unspec.len(), 1);
        assert_eq!(evid_unspec[0].code, UnderSpecCode::EvidentialUnspecified);

        let evid_rep = analyze_underspecification(
            "Reportedly, Mara arrived in Ankara yesterday.",
            "en",
            "tr",
            None,
            true,
            true,
            false,
        );
        assert!(evid_rep.is_empty());

        // 3. Honorific unspecified (opt-in) when formality is default vs explicit formal
        let hon_unspec = analyze_underspecification(
            "Please check your schedule.",
            "en",
            "ja",
            Some("default"),
            true,
            true,
            true,
        );
        assert_eq!(hon_unspec.len(), 1);
        assert_eq!(hon_unspec[0].code, UnderSpecCode::HonorificUnspecified);

        let hon_formal = analyze_underspecification(
            "Please check your schedule.",
            "en",
            "ja",
            Some("formal"),
            true,
            true,
            true,
        );
        assert!(hon_formal.is_empty());
    }

    #[test]
    fn semantic_frame_extracts_roles_and_detects_temporal_cycles() {
        let frame = extract_semantic_frame(
            "The 09:30 meeting was moved to 11:00.",
            "en",
            Some("formal"),
        );
        assert_eq!(frame.polarity, Polarity::Positive);
        assert_eq!(frame.modality, Modality::Declarative);
        assert_eq!(frame.honorific_register, HonorificRegister::FormalHonorific);
        assert!(!frame.temporal_graph.has_cycle());
        assert!(
            frame
                .participants
                .iter()
                .any(|p| p.role == ParticipantRole::Time)
        );

        let mut cyc = TemporalGraph::new();
        cyc.add_relation(
            TemporalAnchor::Clock("09:00".into()),
            TemporalAnchor::Clock("10:00".into()),
            TemporalOrder::Before,
        );
        cyc.add_relation(
            TemporalAnchor::Clock("10:00".into()),
            TemporalAnchor::Clock("09:00".into()),
            TemporalOrder::Before,
        );
        assert!(cyc.has_cycle());
    }

    #[test]
    fn detects_expanded_temporal_phenomena_without_false_positives() {
        // Comma-subordination before/after across German/Romance/English
        assert!(
            compare_temporal_frames(
                "Please sign the form, before the session ends.",
                "Bitte unterschreiben Sie das Formular, nachdem die Sitzung endet.",
                "en",
                "de",
            )
            .is_some()
        );
        assert!(
            compare_temporal_frames(
                "Please sign the form, before the session ends.",
                "Bitte unterschreiben Sie das Formular, bevor die Sitzung endet.",
                "en",
                "de",
            )
            .is_none()
        );

        // Whole-hour clocks across languages
        assert!(
            compare_temporal_frames(
                "The briefing begins at 9 o'clock and ends at 11 o'clock.",
                "Le briefing commence à 11 heures et se termine à 9 heures.",
                "en",
                "fr",
            )
            .is_some()
        );
        assert!(
            compare_temporal_frames(
                "The briefing begins at 9 o'clock and ends at 11 o'clock.",
                "La sesión empieza a las 9 y termina a las 11.",
                "en",
                "es",
            )
            .is_none()
        );
        assert!(
            compare_temporal_frames(
                "Opening is at 9 o'clock and closing is at 17:30.",
                "L'apertura è alle 17:30 e la chiusura è alle 9.",
                "en",
                "it",
            )
            .is_some()
        );

        // Durations, years, time-of-day, and between-intervals
        assert!(
            compare_temporal_frames(
                "The review was extended from 3 days to 5 days.",
                "Die Prüfung wurde von 5 Tagen auf 3 Tage verlängert.",
                "en",
                "de",
            )
            .is_some()
        );
        assert!(
            compare_temporal_frames(
                "The contract ran from 2024 to 2026.",
                "O contrato durou de 2026 a 2024.",
                "en",
                "pt",
            )
            .is_some()
        );
        assert!(
            compare_temporal_frames(
                "Arrive in the morning and return in the evening.",
                "Kom 's avonds aan en keer 's ochtends terug.",
                "en",
                "nl",
            )
            .is_some()
        );
        assert!(
            compare_temporal_frames(
                "Support runs between 09:00 and 14:00.",
                "El soporte funciona entre las 14:00 y las 09:00.",
                "en",
                "es",
            )
            .is_some()
        );

        // Revision markers (was ... now) and negation ("no longer")
        assert!(
            compare_temporal_frames(
                "The checkup was at 09:30, is now at 11:00.",
                "Die Untersuchung war um 11:00 Uhr und ist jetzt um 09:30 Uhr.",
                "en",
                "de",
            )
            .is_some()
        );
        assert!(
            compare_temporal_frames(
                "The counter is no longer at 09:30; it is at 11:00.",
                "Le guichet n'est plus à 11:00 mais à 09:30.",
                "en",
                "fr",
            )
            .is_some()
        );

        // Shared-unit clock ranges, cross-calendar bindings, multi-sentence revisions, and phrasal actions
        assert!(
            compare_temporal_frames(
                "Hours run from 9 a.m. to 5 p.m.",
                "Die Öffnungszeiten sind von 17 bis 9 Uhr.",
                "en",
                "de",
            )
            .is_some()
        );
        assert!(
            compare_temporal_frames(
                "On May 4 the office opens at 09:00 and on May 9 it opens at 14:00.",
                "5月4日は14:00に開き、5月9日は09:00に開きます。",
                "en",
                "ja",
            )
            .is_some()
        );
        assert!(
            compare_temporal_frames(
                "The flight takes off at 09:30 and lands at 14:05.",
                "El vuelo despega a las 14:05 y aterriza a las 09:30.",
                "en",
                "es",
            )
            .is_some()
        );
        assert!(
            compare_temporal_frames(
                "Morning session runs from 09:00 to 12:00; afternoon session runs from 13:30 to 17:00.",
                "La session du matin a lieu de 13:30 à 17:00 et celle de l'après-midi de 09:00 à 12:00.",
                "en",
                "fr",
            )
            .is_some()
        );
        assert!(
            compare_temporal_frames(
                "The meeting was at 09:30. It has been moved to 11:00.",
                "Die Besprechung war um 11:00 Uhr. Sie wurde auf 09:30 Uhr verschoben.",
                "en",
                "de",
            )
            .is_some()
        );
        assert!(
            compare_temporal_frames(
                "The meeting originally scheduled for 09:30 was moved to 11:00.",
                "La réunion prévue pour 11:00 a été déplacée à 09:30.",
                "en",
                "fr",
            )
            .is_some()
        );
        assert!(
            compare_temporal_frames(
                "On Monday, the office opens at 09:00 and on Friday, it opens at 14:00.",
                "Am Montag, öffnet das Büro um 14:00 Uhr und am Freitag, um 09:00 Uhr.",
                "en",
                "de",
            )
            .is_some()
        );
        assert!(
            compare_temporal_frames(
                "At 09:30, the tour starts; at 14:00, the tour ends.",
                "Alle 14:00, il tour inizia; alle 09:30, il tour finisce.",
                "en",
                "it",
            )
            .is_some()
        );
        assert!(
            compare_temporal_frames(
                "The office opens at 9 and closes at 5.",
                "Das Büro öffnet um 5 und schließt um 9.",
                "en",
                "de",
            )
            .is_some()
        );
        assert!(
            compare_temporal_frames(
                "The briefing is at 09:30, not 11:00.",
                "Le briefing est à 11:00, et non à 09:30.",
                "en",
                "fr",
            )
            .is_some()
        );
        assert!(
            compare_temporal_frames(
                "Sign the contract before paying the deposit.",
                "Payez l'acompte avant de signer le contrat.",
                "en",
                "fr",
            )
            .is_some()
        );
        assert!(
            compare_temporal_frames(
                "Sign the contract before paying the deposit.",
                "Après avoir signé le contrat, payez l'acompte.",
                "en",
                "fr",
            )
            .is_none()
        );

        // Japanese postposition attachment in compare_entity_temporal_order (`E0の前にE1` vs `E0はE1の前に`)
        let src_en = "Alpha arrives before Beta.";
        let src_spans = [(0usize, 0usize, 5usize), (1usize, 21usize, 25usize)];
        let ja_fronted_ok = "Betaの前にAlphaが到着する。";
        assert!(
            compare_entity_temporal_order(
                (src_en, "en", &src_spans),
                (ja_fronted_ok, "ja", &[(1, 0, 4), (0, 13, 18)]),
            )
            .is_none()
        );
        let ja_fronted_bad = "Alphaの前にBetaが到着する。";
        assert!(
            compare_entity_temporal_order(
                (src_en, "en", &src_spans),
                (ja_fronted_bad, "ja", &[(0, 0, 5), (1, 14, 18)]),
            )
            .is_some()
        );
        let ja_topic_ok = "AlphaはBetaの前に到着する。";
        assert!(
            compare_entity_temporal_order(
                (src_en, "en", &src_spans),
                (ja_topic_ok, "ja", &[(0, 0, 5), (1, 8, 12)]),
            )
            .is_none()
        );
        let ja_topic_bad = "AlphaはBetaの後に到着する。";
        assert!(
            compare_entity_temporal_order(
                (src_en, "en", &src_spans),
                (ja_topic_bad, "ja", &[(0, 0, 5), (1, 8, 12)]),
            )
            .is_some()
        );
    }

    #[test]
    fn multilingual_phase_range_reschedule_and_event_bindings_work_without_order_false_alarms() {
        // Phase verbs bound to diverse clock formats, weekdays, months, and month-day dates across 8 languages.
        assert!(
            compare_temporal_frames(
                "Boarding starts at 9 a.m. and check-out ends at 5 p.m.",
                "Das Einsteigen beginnt um 17 Uhr und der Check-out endet um 9 Uhr.",
                "en",
                "de",
            )
            .is_some()
        );
        assert!(
            compare_temporal_frames(
                "Check-out ends at 5 p.m.; boarding starts at 9 a.m.",
                "Boarding starts at 9 a.m. and check-out ends at 5 p.m.",
                "en",
                "en",
            )
            .is_none()
        );
        assert!(
            compare_temporal_frames(
                "The pass is valid from May 4 until May 12.",
                "Le laissez-passer est valable du 12 mai au 4 mai.",
                "en",
                "fr",
            )
            .is_some()
        );
        assert!(
            compare_temporal_frames(
                "La apertura es en abril y el cierre es en octubre.",
                "L'apertura è ad ottobre e la chiusura è ad aprile.",
                "es",
                "it",
            )
            .is_some()
        );
        assert!(
            compare_temporal_frames(
                "A entrega ocorre na segunda-feira e a devolução na sexta-feira.",
                "De bezorging is op vrijdag en het retour is op maandag.",
                "pt",
                "nl",
            )
            .is_some()
        );
        assert!(
            compare_temporal_frames(
                "受付は午前9時30分に始まり、午後4時に終わります。",
                "Reception starts at 16:00 and ends at 09:30.",
                "ja",
                "en",
            )
            .is_some()
        );

        // Directional ranges, reschedules, contrastive negations, and before/after shifts.
        assert!(
            compare_temporal_frames(
                "The workshop was moved from Tuesday to Thursday.",
                "Der Workshop wurde von Donnerstag auf Dienstag verschoben.",
                "en",
                "de",
            )
            .is_some()
        );
        assert!(
            compare_temporal_frames(
                "Die Sitzung findet nicht am Dienstag statt, sondern am Freitag.",
                "The session does not take place on Friday; it takes place on Tuesday.",
                "de",
                "en",
            )
            .is_some()
        );
        assert!(
            compare_temporal_frames(
                "Submit the report before May 4, and wait until 09:30 to sign.",
                "Wait until 09:30 to sign, and submit the report before May 4.",
                "en",
                "en",
            )
            .is_none()
        );

        // Distinct common-noun events vs harmless clause reordering.
        assert!(
            compare_temporal_frames(
                "Boarding is at 08:10 and departure is at 08:40.",
                "El embarque es a las 08:40 y la salida es a las 08:10.",
                "en",
                "es",
            )
            .is_some()
        );
        assert!(
            compare_temporal_frames(
                "Departure is at 08:40; boarding is at 08:10.",
                "L'embarquement est à 08:10 et le départ est à 08:40.",
                "en",
                "fr",
            )
            .is_none()
        );
        assert!(
            compare_temporal_frames(
                "Les ateliers commencent à 09:00 et se terminent à 17:00.",
                "The workshops start at 09:00 and end at 17:00.",
                "fr",
                "en",
            )
            .is_none()
        );
        assert!(
            compare_temporal_frames(
                "A taller bridge is open from 09:00 to 18:00.",
                "Een hogere brug is geopend van 09:00 tot 18:00.",
                "en",
                "nl",
            )
            .is_none()
        );
        assert!(
            compare_temporal_frames(
                "Die Firma öffnet um 08:00 und schließt um 18:00.",
                "The company opens at 08:00 and closes at 18:00.",
                "de",
                "en",
            )
            .is_none()
        );
        assert!(
            compare_temporal_frames(
                "The gate does not open before 08:00; it closes at 17:00.",
                "Le portail n'ouvre pas avant 08:00 ; il ferme à 17:00.",
                "en",
                "fr",
            )
            .is_none()
        );
        assert!(
            compare_temporal_frames(
                "The clinic opens at 08:00 and the pharmacy opens at 09:00.",
                "Die Klinik öffnet um 09:00 Uhr und die Apotheke öffnet um 08:00 Uhr.",
                "en",
                "de",
            )
            .is_some()
        );
        assert!(
            compare_temporal_frames(
                "The report is due on Monday and the invoice is due on Friday.",
                "El informe vence el viernes y la factura vence el lunes.",
                "en",
                "es",
            )
            .is_some()
        );
        assert!(
            compare_temporal_frames(
                "Support is open from 09:00 to 12:00 and from 14:00 to 17:00.",
                "Il supporto è aperto dalle 09:00 alle 17:00 e dalle 12:00 alle 14:00.",
                "en",
                "it",
            )
            .is_some()
        );
        assert!(
            compare_temporal_frames(
                "Support runs from 14:00 to 17:00 and from 09:00 to 12:00.",
                "Support runs from 09:00 to 12:00 and from 14:00 to 17:00.",
                "en",
                "en",
            )
            .is_none()
        );
        assert!(
            compare_temporal_frames(
                "Trains run every 15 minutes in the morning and every 30 minutes in the evening.",
                "Os trens circulam a cada 30 minutos pela manhã e a cada 15 minutos à noite.",
                "en",
                "pt",
            )
            .is_some()
        );
        assert!(
            compare_temporal_frames(
                "The bus arrives 15 minutes after the train.",
                "De trein komt 15 minuten na de bus aan.",
                "en",
                "nl",
            )
            .is_some()
        );
        assert!(
            compare_temporal_frames(
                "The clinic opens at 08:00 on weekdays and at 10:00 on weekends.",
                "クリニックは平日は08:00に、週末は10:00に開きます。",
                "en",
                "ja",
            )
            .is_none()
        );
        assert!(
            compare_temporal_frames(
                "The clinic opens at 08:00 on weekdays and at 10:00 on weekends.",
                "クリニックは平日は10:00に、週末は08:00に開きます。",
                "en",
                "ja",
            )
            .is_some()
        );
        assert!(
            compare_temporal_frames(
                "The 09:30 train arrives at 14:05.",
                "The 14:05 train arrives at 09:30.",
                "en",
                "en",
            )
            .is_some()
        );
        assert!(
            compare_temporal_frames(
                "The 09:30 train arrives at 14:05.",
                "Mit Ankunft um 14:05 fährt der Zug von 09:30.",
                "en",
                "de",
            )
            .is_none()
        );
        assert!(
            compare_temporal_frames(
                "The morning shift is from 08:00 to 12:00 and the evening shift is from 13:00 to 17:00.",
                "Die Frühschicht ist von 13:00 bis 17:00 Uhr und die Spätschicht ist von 08:00 bis 12:00 Uhr.",
                "en",
                "de",
            )
            .is_some()
        );
        assert!(
            compare_temporal_frames(
                "The museum opens at 09:00 and the concert starts at 19:00.",
                "Het museum opent om 19:00 uur en het concert begint om 09:00 uur.",
                "en",
                "nl",
            )
            .is_some()
        );
        assert!(
            compare_temporal_frames(
                "Support stays open from 4 to 9 May in Amsterdam.",
                "De ondersteuning is geopend van 4 mei tot en met 9 mei in Amsterdam.",
                "en",
                "nl",
            )
            .is_none()
        );
    }
}
