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
        for category_filter in 0u8..8u8 {
            let collect_pairs = |graph: &TemporalGraph| -> BTreeSet<(String, String)> {
                graph
                    .edges
                    .iter()
                    .filter(|e| e.relation == TemporalOrder::CoOccurs)
                    .filter(|e| match category_filter {
                        0 => {
                            matches!(e.earlier, TemporalAnchor::Phase(_)) && e.later.is_time_value()
                        }
                        1 => {
                            matches!(e.earlier, TemporalAnchor::Revision(_))
                                && e.later.is_time_value()
                        }
                        2 => {
                            matches!(e.earlier, TemporalAnchor::Event(_)) && e.later.is_time_value()
                        }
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
                        _ => {
                            matches!(e.earlier, TemporalAnchor::TimeOfDay(_))
                                && matches!(e.later, TemporalAnchor::Clock(_))
                        }
                    })
                    .map(|e| (e.earlier.canonical_key(), e.later.canonical_key()))
                    .collect()
            };
            let sp = collect_pairs(self);
            let tp = collect_pairs(other);
            if sp.len() >= 2 && tp.len() == sp.len() && sp != tp {
                let sa: BTreeSet<&str> = sp.iter().map(|p| p.0.as_str()).collect();
                let ta: BTreeSet<&str> = tp.iter().map(|p| p.0.as_str()).collect();
                let sv: BTreeSet<&str> = sp.iter().map(|p| p.1.as_str()).collect();
                let tv: BTreeSet<&str> = tp.iter().map(|p| p.1.as_str()).collect();
                if sa == ta && sv == tv && sa.len() >= 2 && sv.len() >= 2 {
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

        // Check ReplacedWith / Excluded anchor equivalence when both sides specify one.
        let unique_single_rel =
            |graph: &TemporalGraph, kind: TemporalOrder| -> Option<TemporalAnchor> {
                let set: BTreeSet<&TemporalAnchor> = graph
                    .edges
                    .iter()
                    .filter(|e| e.relation == kind)
                    .map(|e| &e.earlier)
                    .collect();
                (set.len() == 1)
                    .then(|| set.into_iter().next().cloned())
                    .flatten()
            };
        if let (Some(sr), Some(tr)) = (
            unique_single_rel(self, TemporalOrder::ReplacedWith),
            unique_single_rel(other, TemporalOrder::ReplacedWith),
        ) && sr != tr
        {
            return TemporalComparison::ShiftExcludedConflict;
        }
        if let (Some(se), Some(te)) = (
            unique_single_rel(self, TemporalOrder::Excluded),
            unique_single_rel(other, TemporalOrder::Excluded),
        ) && se != te
        {
            return TemporalComparison::ShiftExcludedConflict;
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
    let cross_sentence = sents.len() <= 2;

    for (sent_start, sent) in sents {
        let _ = sent_start;
        extract_sentence_temporal_graph(sent, lang, locale, &mut graph, !cross_sentence);
    }
    if cross_sentence {
        extract_clause_and_local_attachments(text, lang, &mut graph);
    }

    // Extract replacement & negation exclusions across clocks, weekdays, month-days, and relative/duration anchors.
    let clocks = extract_clock_tokens_in_lang(text, Some(lang));
    let days = extract_weekday_tokens(text);
    let dates = extract_month_day_tokens(text, lang);
    let tods = extract_time_of_day_tokens(text, lang);
    let rels = extract_relative_day_tokens(text, lang);
    let years = extract_year_tokens(text, lang);
    let durs = extract_duration_tokens(text, lang);
    for toks in [&clocks, &days, &dates, &tods, &rels, &years, &durs] {
        if let Some(tok) = find_replaced_temporal_token(text, toks, lang) {
            graph.add_relation(tok.clone(), tok, TemporalOrder::ReplacedWith);
        }
        if let Some(tok) = find_negated_temporal_token(text, toks, lang) {
            graph.add_relation(tok.clone(), tok, TemporalOrder::Excluded);
        }
    }

    graph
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
                .unwrap_or_default();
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
            "後ろ倒し",
            "ずらし",
            "ずれ",
            "改定",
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
            "shift",
            "shifts",
            "shifted",
            "reschedule",
            "reschedules",
            "rescheduled",
            "postpone",
            "postpones",
            "postponed",
            "delay",
            "delays",
            "delayed",
            "push",
            "pushes",
            "pushed",
            "advance",
            "advances",
            "advanced",
            "change",
            "changes",
            "changed",
            "update",
            "updates",
            "updated",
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
        ],
        "fr" => &[
            "reporté",
            "reportée",
            "reporter",
            "décalé",
            "décalée",
            "décaler",
            "avancé",
            "avancée",
            "avancer",
            "repoussé",
            "repoussée",
            "retardé",
            "retardée",
            "modifié",
            "modifiée",
            "prolongé",
            "prolongée",
            "déplacé",
            "déplacée",
            "passé",
            "passée",
            "passe",
            "changé",
            "changée",
        ],
        "es" => &[
            "trasladado",
            "trasladada",
            "trasladó",
            "pospuesto",
            "pospuesta",
            "pospuso",
            "adelantado",
            "adelantada",
            "adelantó",
            "retrasado",
            "retrasada",
            "retrasó",
            "cambiado",
            "cambiada",
            "cambió",
            "aplazado",
            "aplazada",
            "aplazó",
            "reprogramado",
            "reprogramada",
            "reprogramó",
            "pasó",
            "movido",
            "movida",
            "movió",
            "extendido",
            "extendió",
            "prorrogó",
        ],
        "it" => &[
            "spostato",
            "spostata",
            "spostare",
            "spostò",
            "rimandato",
            "rimandata",
            "rimandò",
            "posticipato",
            "posticipata",
            "posticipò",
            "anticipato",
            "anticipata",
            "anticipò",
            "cambiato",
            "cambiata",
            "cambiò",
            "rinviato",
            "rinviata",
            "rinviò",
            "prorogato",
            "prorogata",
            "passato",
            "passata",
            "passò",
            "esteso",
            "estesa",
        ],
        "pt" => &[
            "adiado",
            "adiada",
            "adiar",
            "adiou",
            "transferido",
            "transferida",
            "transferiu",
            "antecipado",
            "antecipada",
            "antecipou",
            "alterado",
            "alterada",
            "alterou",
            "remarcado",
            "remarcada",
            "remarcou",
            "mudado",
            "mudada",
            "mudou",
            "atrasado",
            "atrasada",
            "atrasou",
            "passou",
            "estendido",
            "estendida",
            "prorrogado",
            "prorrogou",
        ],
        "nl" => &[
            "verplaatst",
            "verplaatsen",
            "verplaatste",
            "verzet",
            "verzetten",
            "verzette",
            "uitgesteld",
            "uitstellen",
            "vervroegd",
            "vervroegen",
            "gewijzigd",
            "wijzigen",
            "verlengd",
            "verschoven",
            "verschoof",
        ],
        _ => &[],
    };
    words.iter().any(|w| preds.contains(w))
}

fn is_origin_prep(w: &str, lang: &str) -> bool {
    match lang {
        "en" => matches!(w, "from" | "since"),
        "de" => matches!(w, "von" | "vom" | "ab"),
        "fr" => matches!(w, "de" | "du" | "dès" | "depuis"),
        "es" => matches!(w, "de" | "desde" | "del"),
        "it" => matches!(w, "da" | "dal" | "dalla" | "dalle" | "dallo" | "dall"),
        "pt" => matches!(w, "de" | "das" | "do" | "da" | "dos" | "desde"),
        "nl" => matches!(w, "van" | "vanaf" | "vanuit"),
        _ => false,
    }
}

fn is_goal_prep(w: &str, lang: &str) -> bool {
    match lang {
        "en" => matches!(w, "to" | "until" | "till" | "through" | "into"),
        "de" => matches!(w, "bis" | "auf" | "zu" | "zum" | "zur"),
        "fr" => matches!(
            w,
            "à" | "a" | "au" | "aux" | "jusqu'à" | "jusqu'au" | "pour"
        ),
        "es" => matches!(w, "a" | "al" | "hasta" | "para"),
        "it" => matches!(w, "a" | "al" | "alle" | "all" | "alla" | "fino" | "per"),
        "pt" => matches!(w, "a" | "ao" | "à" | "aos" | "às" | "as" | "até" | "para"),
        "nl" => matches!(w, "tot" | "naar" | "op"),
        _ => false,
    }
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
            "-" | "–" | "—" | "->" | "〜" | "～" | "to" | "bis" | "until" | "till"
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

        let prev_a = preceding_word_skippable(sent, a.start).unwrap_or_default();
        let prev_b = preceding_word_skippable(sent, b.start).unwrap_or_default();

        // Check fronted goal before origin: "moved to 11:00 from 09:00".
        if is_goal_prep(&prev_a, lang) && is_origin_prep(&prev_b, lang) {
            graph.add_relation(
                b.anchor.clone(),
                a.anchor.clone(),
                TemporalOrder::ShiftedFromTo,
            );
            continue;
        }

        let between_has_goal = between_trim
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
        if !has_choice_verb(sent, lang) {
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
                | "attendre"
                | "attendez"
                | "esperar"
                | "espere"
                | "aspettare"
                | "aspetti"
                | "wachten"
                | "wacht"
                | "vent"
        )
    })
}

fn is_scheduled_marker_before(sent: &str, offset: usize, lang: &str) -> bool {
    let prefix = &sent[..offset];
    let lower = prefix.to_lowercase();
    let tail_words: Vec<&str> = lower.unicode_words().rev().take(3).collect();
    let cues: &[&str] = match lang {
        "en" => &["scheduled", "planned", "set", "slated", "originally"],
        "de" => &["geplant", "vorgesehen", "angesetzt", "ursprünglich"],
        "fr" => &["prévu", "prévue", "planifié", "planifiée", "initialement"],
        "es" => &["previsto", "prevista", "programado", "programada"],
        "it" => &["previsto", "prevista", "pianificato", "pianificata"],
        "pt" => &["previsto", "prevista", "agendado", "agendada"],
        "nl" => &["gepland", "geplande", "oorspronkelijk"],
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
            ("antes de", true, true),
            ("antes que", true, true),
            ("previo a", true, true),
            ("precede a", true, true),
            ("a más tardar", true, false),
            ("antes", true, true),
            ("hasta que", true, true),
            ("hasta", true, true),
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
                    if direct.is_empty() && matches!(lang, "de" | "nl") {
                        let split_at = sub.len().saturating_sub(raw_right.len() + marker.len());
                        let uniq: BTreeSet<TemporalAnchor> =
                            extract_schedule_event_tokens(&sub, lang)
                                .into_iter()
                                .filter(|e| e.end <= split_at)
                                .map(|e| e.anchor)
                                .collect();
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
                    let neg =
                        clause_has_negation(clean_left, locale) && !is_wait_verb(clean_left, lang);
                    let eff_before = if neg { !is_before } else { is_before };
                    if left_a != right_a {
                        let (e, l) = if eff_before {
                            (left_a, right_a)
                        } else {
                            (right_a, left_a)
                        };
                        graph.add_relation(e.clone(), l.clone(), TemporalOrder::Before);
                    }
                    if right_a.is_time_value() {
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
    if time_tokens.len() != 1 {
        return;
    }
    let tok = &time_tokens[0];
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

    let neg = clause_has_negation(clause, locale) && !is_wait_verb(clause, lang);
    let wait_until = is_wait_verb(clause, lang);

    for &(marker, is_upper, _) in markers {
        let matched = trimmed.strip_suffix(marker).is_some_and(|before| {
            before.is_empty() || before.ends_with(|c: char| !c.is_alphanumeric())
        });
        if matched {
            // Avoid spatial/non-temporal `by <author>` or `from <place>` (we already know `tok` is a TimeAnchor)
            // Wait: `"wait until 09:30"` = LowerBound (`>= 09:30`), whereas `"open until 09:30"` = UpperBound!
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
    let neg = clause_has_negation(sent, locale) && !is_wait_verb(sent, "ja");
    let wait_until = is_wait_verb(sent, "ja");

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

    for &(marker, is_before) in ja_markers {
        if let Some(pos) = sent.find(marker) {
            let left = &sent[..pos];
            let right = &sent[pos + marker.len()..];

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
                "es" => &["antes de", "antes", "precede a"],
                "it" => &["prima di", "prima del", "prima della", "prima", "precede"],
                "pt" => &["antes de", "antes do", "antes da", "antes", "precede"],
                "nl" => &["voordat", "voor", "eerder dan"],
                _ => &[],
            };
            let after_markers: &[&str] = match lang {
                "en" => &["after", "later than", "following", "follows"],
                "de" => &["nachdem", "nach", "später als", "folgt auf"],
                "fr" => &["après", "suite à", "suit"],
                "es" => &["después de", "después", "tras", "sigue a"],
                "it" => &["dopo", "segue"],
                "pt" => &["depois de", "depois", "após", "segue"],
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
            "voordat" | "nadat" | "voor" | "na" | "tot"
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
        let comma_split = (ch == ','
            && !(prev.is_some_and(|p| p.is_ascii_digit())
                && next.is_some_and(|n| n.is_ascii_digit()))
            && !starts_with_temporal_subordinator(&sent[byte_pos + 1..], lang))
            || matches!(ch, '、' | '，');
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
    if !times.is_empty() {
        let uniq: BTreeSet<TemporalAnchor> = times.into_iter().map(|t| t.anchor).collect();
        if uniq.len() == 1 {
            return uniq.into_iter().collect();
        }
    }
    let events = extract_schedule_event_tokens(clause, lang);
    let uniq_events: BTreeSet<TemporalAnchor> = events.into_iter().map(|e| e.anchor).collect();
    if uniq_events.len() == 1 {
        return uniq_events.into_iter().collect();
    }
    if let Some(phase) = classify_activity_phase(clause, lang) {
        return vec![TemporalAnchor::Phase(phase)];
    }
    Vec::new()
}

fn extract_clause_and_local_attachments(sent: &str, lang: &str, graph: &mut TemporalGraph) {
    let clauses = split_temporal_clauses(sent, lang);
    let mut rev_orig_times = Vec::new();
    let mut rev_upd_times = Vec::new();
    let mut phase_orig_times = Vec::new();
    let mut phase_dest_times = Vec::new();
    let mut past_copula_times = Vec::new();

    for clause in &clauses {
        let times = extract_all_time_tokens(clause, lang);
        let events = extract_schedule_event_tokens(clause, lang);
        let phase = classify_activity_phase(clause, lang);
        let rev = classify_revision_order(clause, lang);

        if times.len() == 1 {
            let t_anchor = &times[0].anchor;
            if let Some(p) = phase {
                graph.add_relation(
                    TemporalAnchor::Phase(p),
                    t_anchor.clone(),
                    TemporalOrder::CoOccurs,
                );
                match p {
                    TemporalPhaseTag::Origin => phase_orig_times.push(t_anchor.clone()),
                    TemporalPhaseTag::Destination => phase_dest_times.push(t_anchor.clone()),
                }
            }
            if let Some(r) = rev {
                graph.add_relation(
                    TemporalAnchor::Revision(r),
                    t_anchor.clone(),
                    TemporalOrder::CoOccurs,
                );
                match r {
                    RevisionOrder::Original => rev_orig_times.push(t_anchor.clone()),
                    RevisionOrder::Updated => rev_upd_times.push(t_anchor.clone()),
                }
            } else if phase.is_none() && clause_has_past_copula(clause, lang) {
                past_copula_times.push(t_anchor.clone());
            }
            if events.len() == 1 {
                graph.add_relation(
                    events[0].anchor.clone(),
                    t_anchor.clone(),
                    TemporalOrder::CoOccurs,
                );
            }
        } else if times.len() >= 2 {
            let clocks: Vec<&TemporalToken> = times
                .iter()
                .filter(|t| matches!(t.anchor, TemporalAnchor::Clock(_)))
                .collect();
            let qualifiers: Vec<&TemporalToken> = times
                .iter()
                .filter(|t| {
                    matches!(
                        t.anchor,
                        TemporalAnchor::Weekday(_)
                            | TemporalAnchor::MonthDay(_)
                            | TemporalAnchor::Month(_)
                            | TemporalAnchor::Year(_)
                            | TemporalAnchor::RelativeDay(_)
                            | TemporalAnchor::TimeOfDay(_)
                    )
                })
                .collect();
            if clocks.len() == 1 && !qualifiers.is_empty() {
                let c_a = &clocks[0].anchor;
                for q in &qualifiers {
                    graph.add_relation(q.anchor.clone(), c_a.clone(), TemporalOrder::CoOccurs);
                }
                if let Some(p) = phase {
                    graph.add_relation(
                        TemporalAnchor::Phase(p),
                        c_a.clone(),
                        TemporalOrder::CoOccurs,
                    );
                    match p {
                        TemporalPhaseTag::Origin => phase_orig_times.push(c_a.clone()),
                        TemporalPhaseTag::Destination => phase_dest_times.push(c_a.clone()),
                    }
                }
                if let Some(r) = rev {
                    graph.add_relation(
                        TemporalAnchor::Revision(r),
                        c_a.clone(),
                        TemporalOrder::CoOccurs,
                    );
                    match r {
                        RevisionOrder::Original => rev_orig_times.push(c_a.clone()),
                        RevisionOrder::Updated => rev_upd_times.push(c_a.clone()),
                    }
                }
                if events.len() == 1 {
                    graph.add_relation(
                        events[0].anchor.clone(),
                        c_a.clone(),
                        TemporalOrder::CoOccurs,
                    );
                }
            } else {
                // Intra-clause local event/phase-to-time attachment!
                extract_intra_clause_bindings(clause, lang, &times, &events, graph);
                // Also bind a single clause-level qualifier/event/revision across a two-clock interval (`Morning session: 09:00-12:00`).
                if clocks.len() == 2 {
                    for c in &clocks {
                        for q in &qualifiers {
                            graph.add_relation(
                                q.anchor.clone(),
                                c.anchor.clone(),
                                TemporalOrder::CoOccurs,
                            );
                        }
                        if events.len() == 1 {
                            graph.add_relation(
                                events[0].anchor.clone(),
                                c.anchor.clone(),
                                TemporalOrder::CoOccurs,
                            );
                        }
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
    }

    if rev_orig_times.is_empty() && past_copula_times.len() == 1 && rev_upd_times.len() == 1 {
        rev_orig_times.push(past_copula_times[0].clone());
    }

    if rev_orig_times.len() == 1
        && rev_upd_times.len() == 1
        && rev_orig_times[0] != rev_upd_times[0]
    {
        graph.add_relation(
            rev_orig_times[0].clone(),
            rev_upd_times[0].clone(),
            TemporalOrder::ShiftedFromTo,
        );
    }
    let eff_orig = if phase_orig_times.is_empty() {
        &rev_orig_times
    } else {
        &phase_orig_times
    };
    let eff_dest = if phase_dest_times.is_empty() {
        &rev_upd_times
    } else {
        &phase_dest_times
    };
    if eff_orig.len() == 1 && eff_dest.len() == 1 && eff_orig[0] != eff_dest[0] {
        graph.add_relation(
            eff_orig[0].clone(),
            eff_dest[0].clone(),
            TemporalOrder::Before,
        );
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
            "was" | "were" | "war" | "waren" | "était" | "étaient" | "era" | "eran" | "fue" | "foi"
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
    let clocks: Vec<&TemporalToken> = times
        .iter()
        .filter(|t| matches!(t.anchor, TemporalAnchor::Clock(_)))
        .collect();
    let target_times = if clocks.len() >= 2 {
        clocks
    } else {
        times.iter().collect()
    };

    if lang == "ja" {
        // Head-final: each time attaches to the nearest following event/phase before the next time.
        for (i, t) in target_times.iter().enumerate() {
            let next_t_start = target_times.get(i + 1).map_or(clause.len(), |n| n.start);
            let tail = &clause[t.end..next_t_start];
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
            let local_evs: Vec<&TemporalToken> = events
                .iter()
                .filter(|e| e.start >= t.end && e.end <= next_t_start)
                .collect();
            if local_evs.len() == 1 {
                graph.add_relation(
                    local_evs[0].anchor.clone(),
                    t.anchor.clone(),
                    TemporalOrder::CoOccurs,
                );
            }
            if let Some(p) = classify_activity_phase(tail, "ja") {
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
    if events.len() >= 2 && events.len() == target_times.len() {
        for t in &target_times {
            let mut best_ev: Option<(&TemporalToken, usize)> = None;
            let mut second_dist = usize::MAX;
            for ev in events {
                let dist = if ev.end <= t.start {
                    let gap = &clause[ev.end..t.start];
                    if gap.contains([',', ';']) {
                        continue;
                    }
                    t.start - ev.end
                } else if t.end <= ev.start {
                    let gap = &clause[t.end..ev.start];
                    if gap.contains([',', ';']) {
                        continue;
                    }
                    // Pre-nominal `[Time] [Event]` modifier is slightly tighter than distant cross-clause gap.
                    if gap.unicode_words().count() <= 1 {
                        ev.start - t.end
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

    // Also detect single-clause dual-phase phrases like "The train leaving at 09:30 arrives at 14:05."
    if target_times.len() == 2 {
        let mid_start = target_times[0].end;
        let mid_end = target_times[1].start;
        let left_seg = &clause[..target_times[0].start];
        let mid_seg = &clause[mid_start..mid_end];
        let right_seg = &clause[target_times[1].end..];

        let p0 = classify_activity_phase(left_seg, lang)
            .or_else(|| classify_activity_phase(&clause[..target_times[0].end], lang));
        let p1 = classify_activity_phase(mid_seg, lang)
            .or_else(|| classify_activity_phase(right_seg, lang))
            .or_else(|| classify_activity_phase(&clause[mid_start..], lang));
        if let (Some(a), Some(b)) = (p0, p1)
            && a != b
        {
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
    }
}

pub(crate) fn split_temporal_clauses(text: &str, lang: &str) -> Vec<String> {
    let base = split_clauses_with_coordinators(text, lang);
    let splits: &[&str] = match lang {
        "en" => &[" before ", " after ", " followed by ", " prior to "],
        "de" => &[
            " bevor ",
            " vor ",
            " nachdem ",
            " danach ",
            " anschließend ",
        ],
        "fr" => &[" avant de ", " avant ", " après ", " ensuite "],
        "es" => &[" antes de ", " antes ", " después de ", " después "],
        "it" => &[" prima di ", " prima ", " dopo ", " in seguito "],
        "pt" => &[
            " antes de ",
            " antes ",
            " depois de ",
            " depois ",
            " em seguida ",
        ],
        "nl" => &[" voordat ", " voor ", " nadat ", " daarna ", " vervolgens "],
        _ => &[],
    };
    let mut out = Vec::new();
    for clause in base {
        let clocks = extract_clock_tokens_in_lang(&clause, Some(lang));
        let mut split_done = false;
        if clocks.len() == 2 {
            if lang == "ja" {
                for marker in [
                    "して",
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
                    if let Some(pos) = clause.find(marker) {
                        let cut = pos + marker.len();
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
            } else {
                let lower = clause.to_lowercase();
                for sep in splits {
                    if let Some(pos) = lower.find(sep)
                        && clause.is_char_boundary(pos)
                        && clause.is_char_boundary(pos + 1)
                    {
                        let left = clause[..pos].trim();
                        let right = clause[pos + 1..].trim();
                        if extract_clock_tokens_in_lang(left, Some(lang)).len() == 1
                            && extract_clock_tokens_in_lang(right, Some(lang)).len() == 1
                        {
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
        if non_time_words <= 2 && covered_bytes > 0 {
            let right_times = extract_all_time_tokens(right_preview, lang);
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

pub(crate) fn classify_activity_phase(clause: &str, lang: &str) -> Option<TemporalPhaseTag> {
    if lang == "ja" {
        let origin = [
            "出発",
            "発車",
            "開館",
            "開店",
            "開演",
            "開始",
            "始発",
            "離陸",
            "出航",
            "往路",
            "搭乗",
            "乗車",
            "チェックイン",
            "朝",
            "午前",
            "朝食",
        ]
        .iter()
        .any(|p| clause.contains(p));
        let dest = [
            "到着",
            "終着",
            "閉館",
            "閉店",
            "閉演",
            "終了",
            "終電",
            "着陸",
            "入港",
            "復路",
            "帰着",
            "降車",
            "チェックアウト",
            "夕方",
            "午後",
            "夕食",
            "深夜",
        ]
        .iter()
        .any(|p| clause.contains(p));
        return match (origin, dest) {
            (true, false) => Some(TemporalPhaseTag::Origin),
            (false, true) => Some(TemporalPhaseTag::Destination),
            _ => None,
        };
    }

    let lower = clause.to_lowercase();
    let words: Vec<&str> = lower.unicode_words().collect();
    let has_any = |list: &[&str]| words.iter().any(|w| list.contains(w));

    let origin_core = has_any(&[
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
        "frühstück",
        "hinfahrt",
        "hinflug",
        "einstieg",
        "start",
        "starts",
        "started",
        "startet",
        "begin",
        "begins",
        "began",
        "beginnt",
        "beginn",
        "part",
        "partir",
        "départ",
        "décollage",
        "ouverture",
        "aller",
        "sale",
        "salida",
        "apertura",
        "ida",
        "madrugada",
        "desayuno",
        "parte",
        "partenza",
        "andata",
        "colazione",
        "partida",
        "saída",
        "abertura",
        "início",
        "vertrekt",
        "vertrek",
        "vertrok",
        "opening",
        "instappen",
        "heenreis",
        "ontbijt",
        "commence",
        "empieza",
        "comienza",
        "inizia",
        "comincia",
        "começa",
        "begint",
        "open",
        "opens",
        "opened",
        "öffnet",
        "ouvre",
        "abre",
        "apre",
        "opent",
        "board",
        "boarding",
        "boards",
        "boarded",
        "embarque",
        "embarquement",
        "imbarco",
        "embark",
        "embarks",
        "embarked",
        "sail",
        "sails",
        "sailed",
        "zarpa",
        "salpa",
        "décolle",
        "despega",
        "decolla",
        "decola",
        "opstijgen",
        "allume",
        "enciende",
        "accende",
        "déverrouille",
        "desbloquea",
        "sblocca",
        "desbloqueia",
        "ontgrendelt",
        "unterschreiben",
    ]) || (lang == "en"
        && (lower.contains("takes off")
            || lower.contains("take off")
            || lower.contains("took off")
            || lower.contains("check in")
            || lower.contains("checks in")
            || lower.contains("checked in")
            || lower.contains("sets sail")
            || lower.contains("set sail")
            || lower.contains("picks up")
            || lower.contains("pick up")
            || lower.contains("picked up")
            || lower.contains("logs in")
            || lower.contains("signs in")
            || lower.contains("turns on")
            || lower.contains("switches on")
            || lower.contains("powers on")))
        || (lang == "de"
            && ((has_any(&["fährt", "fuhr", "hebt", "hob", "legt", "holt", "flogen"])
                && has_any(&["ab"]))
                || (has_any(&["checkt", "checkte", "schaltet", "steigt"]) && has_any(&["ein"]))
                || (has_any(&["meldet", "meldete"]) && has_any(&["an"]))
                || (has_any(&["schließt", "schloss"]) && has_any(&["auf"]))))
        || (lang == "nl"
            && ((has_any(&["stijgt", "steeg", "haalt"]) && has_any(&["op"]))
                || (has_any(&["checkt", "stapt"]) && has_any(&["in"]))
                || (has_any(&["vaart"]) && has_any(&["uit"]))
                || (has_any(&["zet", "schakelt", "meldt"]) && has_any(&["aan"]))));

    let dest_core = has_any(&[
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
        "rückfahrt",
        "rückflug",
        "rückkehr",
        "ausstieg",
        "mitternacht",
        "abendessen",
        "reach",
        "reaches",
        "reached",
        "arriver",
        "arrivée",
        "fermeture",
        "clôture",
        "retour",
        "dîner",
        "minuit",
        "llega",
        "llegada",
        "cierre",
        "finaliza",
        "regreso",
        "vuelta",
        "cena",
        "medianoche",
        "arriva",
        "arrivo",
        "chiusura",
        "ritorno",
        "mezzanotte",
        "chega",
        "chegada",
        "fechamento",
        "encerramento",
        "retorno",
        "volta",
        "jantar",
        "desembarque",
        "aankomst",
        "sluiting",
        "terugkeer",
        "terugkomst",
        "diner",
        "middernacht",
        "end",
        "ends",
        "ended",
        "endet",
        "eindigt",
        "finish",
        "finishes",
        "termine",
        "termina",
        "finisce",
        "close",
        "closes",
        "closed",
        "schließt",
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
        "landung",
        "atterrissage",
        "atterrit",
        "aterrizaje",
        "aterriza",
        "atterraggio",
        "atterra",
        "aterrissagem",
        "aterra",
        "landt",
        "landde",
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
        "verfällt",
        "caduca",
        "vence",
        "scade",
        "expira",
        "verloopt",
        "éteint",
        "spegne",
        "verrouille",
        "bloquea",
        "blocca",
        "tranca",
    ]) || (lang == "en"
        && (lower.contains("check out")
            || lower.contains("checks out")
            || lower.contains("checked out")
            || lower.contains("drops off")
            || lower.contains("drop off")
            || lower.contains("dropped off")
            || lower.contains("logs out")
            || lower.contains("signs out")
            || lower.contains("turns off")
            || lower.contains("switches off")
            || lower.contains("powers off")
            || lower.contains("shuts down")))
        || (lang == "de"
            && ((has_any(&["komm", "kommt", "kam", "legt"]) && has_any(&["an"]))
                || (has_any(&["checkt", "checkte", "schaltet", "steigt"]) && has_any(&["aus"]))
                || (has_any(&["meldet", "läuft", "schließt", "gibt"]) && has_any(&["ab"]))
                || (has_any(&["fährt"]) && has_any(&["herunter"]))))
        || (lang == "nl"
            && ((has_any(&["kom", "komt", "kwam", "meert"]) && has_any(&["aan"]))
                || (has_any(&["checkt", "stapt", "zet", "schakelt"]) && has_any(&["uit"]))
                || (has_any(&["zet", "meldt", "sluit", "geeft"]) && has_any(&["af"]))
                || (has_any(&["keer", "keert", "keerde"]) && has_any(&["terug"]))));

    let (origin, dest) = if origin_core || dest_core {
        (origin_core, dest_core)
    } else {
        let origin_tod = has_any(&[
            "morning",
            "morgens",
            "vormittags",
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
        let orig = ["最初", "当初", "以前", "もともと", "元々", "変更前", "旧"]
            .iter()
            .any(|p| clause.contains(p));
        let upd = ["最後", "最終", "現在", "今は", "変更後", "新しい", "新たな"]
            .iter()
            .any(|p| clause.contains(p));
        return match (orig, upd) {
            (true, false) => Some(RevisionOrder::Original),
            (false, true) => Some(RevisionOrder::Updated),
            _ => None,
        };
    }

    let lower = clause.to_lowercase();
    let words: Vec<&str> = lower.unicode_words().collect();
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
        "later",
        "subsequently",
        "afterwards",
        "currently",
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
        let lower = ch.to_ascii_lowercase();
        match lower {
            'ä' | 'á' | 'à' | 'â' | 'ã' | 'å' => out.push('a'),
            'é' | 'è' | 'ê' | 'ë' => out.push('e'),
            'í' | 'ì' | 'î' | 'ï' => out.push('i'),
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' | 'ø' => out.push('o'),
            'ú' | 'ù' | 'û' | 'ü' => out.push('u'),
            'ñ' => out.push('n'),
            'ç' => out.push('c'),
            'ß' => out.push_str("ss"),
            'ý' | 'ÿ' => out.push('y'),
            'ž' => out.push('z'),
            'š' => out.push('s'),
            'č' => out.push('c'),
            'ł' => out.push('l'),
            _ => {
                for lc in ch.to_lowercase() {
                    out.push(lc);
                }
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
        let word = cur
            .unicode_words()
            .next_back()
            .filter(|w| cur.ends_with(w) || cur.trim_end_matches('.').ends_with(w))?;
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
                        | "in"
                        | "on"
                        | "von"
                        | "vom"
                        | "ab"
                        | "nach"
                        | "zu"
                        | "bis"
                        | "auf"
                        | "de"
                        | "du"
                        | "des"
                        | "depuis"
                        | "dès"
                        | "para"
                        | "até"
                        | "desde"
                        | "hasta"
                        | "da"
                        | "fino"
                        | "van"
                        | "vanaf"
                        | "tot"
                        | "naar"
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

fn parse_am_pm_suffix(after: &str) -> Option<(bool, usize)> {
    let ws = after.bytes().take_while(|&b| b == b' ').count();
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
                let after = text[end..].trim_start().to_lowercase();
                let before_word = preceding_word_lower(text, start).unwrap_or_default();
                let ampm = parse_am_pm_suffix(&text[end..]);
                let clock_cue = after.starts_with("uhr")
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
                    );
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
        let ws_after = after_num.bytes().take_while(|&b| b == b' ').count();
        if let Some(unit_ch) = after_num[ws_after..]
            .chars()
            .next()
            .filter(|&c| c == 'h' || c == 'u')
        {
            let unit_pos = num_end + ws_after;
            let after_unit = &text[unit_pos + 1..];
            let ws_min = after_unit.bytes().take_while(|&b| b == b' ').count();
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
            } else if ws_after == 0
                && !after_unit
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphanumeric())
                && hh <= 24
            {
                let prev_w = preceding_word_lower(text, start).unwrap_or_default();
                let prev_dash = text[..start].trim_end().ends_with(['-', '–', '—']);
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
                    );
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
            let _ = unit_ch;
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
            && (after_num[ws_after..].starts_with("Uhr")
                || after_num[ws_after..].starts_with("uur"))
            && hh <= 24
        {
            let mut end = num_end + ws_after + 3;
            let mut mm = 0u32;
            let after_uhr = &text[end..];
            let ws2 = after_uhr.bytes().take_while(|&b| b == b' ').count();
            if let Some((parsed_m, min_digits, min_bytes)) = read_two_digits(&after_uhr[ws2..])
                && min_digits == 2
                && parsed_m <= 59
            {
                mm = parsed_m;
                end += ws2 + min_bytes;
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
        if hh <= 24
            && after_lower.starts_with("heures")
            && !after_lower["heures".len()..].starts_with(char::is_alphabetic)
        {
            let base_end = num_end + after_ws + "heures".len();
            let rest_after = &text[base_end..];
            let ws2 = rest_after.bytes().take_while(|&b| b == b' ').count();
            if let Some((mm, min_digits, min_bytes)) = read_two_digits(&rest_after[ws2..])
                && min_digits == 2
                && mm <= 59
            {
                let end = base_end + ws2 + min_bytes;
                out.push(TemporalToken {
                    anchor: TemporalAnchor::Clock(format!("{hh:02}:{mm:02}")),
                    key: format!("{hh:02}:{mm:02}"),
                    start,
                    end,
                });
                i = end;
                continue;
            }
            let prev_w = preceding_word_lower(text, start).unwrap_or_default();
            if matches!(
                prev_w.as_str(),
                "à" | "de" | "dès" | "vers" | "avant" | "après" | "jusqu" | "entre"
            ) {
                out.push(TemporalToken {
                    anchor: TemporalAnchor::Clock(format!("{hh:02}:00")),
                    key: format!("{hh:02}:00"),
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
                    || prev_prefix.ends_with("de las")
                    || prev_prefix.ends_with("desde las")
                    || prev_prefix.ends_with("hasta las")
                    || prev_prefix.ends_with("para las")
                    || prev_prefix.ends_with("entre las"));
            let is_it_clock = allow_it
                && (prev_prefix.ends_with("alle")
                    || prev_prefix.ends_with("dalle")
                    || prev_prefix.ends_with("fino alle")
                    || prev_prefix.ends_with("alle ore"));
            let is_pt_clock = allow_pt
                && (prev_prefix.ends_with("às")
                    || prev_prefix.ends_with("para as")
                    || prev_prefix.ends_with("até às")
                    || (prev_prefix.ends_with("das") && !after_num.starts_with('.')));
            let is_es_it_pt_clock =
                !followed_by_unit && (is_es_clock || is_it_clock || is_pt_clock);
            if is_es_it_pt_clock {
                let mut end = num_end;
                let mut mm = 0u32;
                if let Some(after_e) = after_trim.strip_prefix("e ") {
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
                Some("en") => matches!(
                    prev_w.as_str(),
                    "at" | "by" | "until" | "till" | "before" | "after" | "from" | "to" | "since"
                ),
                Some("de") => matches!(
                    prev_w.as_str(),
                    "um" | "gegen" | "bis" | "vor" | "nach" | "ab" | "seit" | "von"
                ),
                Some("nl") => matches!(
                    prev_w.as_str(),
                    "om" | "tot" | "voor" | "na" | "vanaf" | "van"
                ),
                _ => false,
            };
            let after_trimmed = after_num.trim_start();
            let first_after = after_trimmed.chars().next();
            let after_word = after_trimmed
                .unicode_words()
                .next()
                .map(str::to_lowercase)
                .unwrap_or_default();
            let dot_not_decimal = first_after == Some('.')
                && !after_trimmed[1..].chars().next().is_some_and(|c| {
                    c.is_ascii_digit() || matches!(lang, Some("de" | "nl")) && after_word.is_empty()
                });
            let clean_right = first_after.is_none()
                || matches!(first_after, Some(',' | ';' | '!' | '?' | ')' | ']'))
                || dot_not_decimal
                || matches!(
                    after_word.as_str(),
                    "and"
                        | "or"
                        | "but"
                        | "then"
                        | "to"
                        | "until"
                        | "till"
                        | "sharp"
                        | "today"
                        | "tomorrow"
                        | "und"
                        | "oder"
                        | "aber"
                        | "dann"
                        | "bis"
                        | "en"
                        | "of"
                        | "maar"
                        | "tot"
                );
            if valid_bare_prep && clean_right {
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
        let Some((head_before_h1, h1_raw)) = before_trim
            .rsplit_once(char::is_whitespace)
            .map_or_else(|| Some(("", before_trim)), |(h, w)| Some((h, w)))
        else {
            continue;
        };
        if !h1_raw.is_empty()
            && h1_raw.len() <= 2
            && h1_raw.bytes().all(|b| b.is_ascii_digit())
            && let Ok(h1) = h1_raw.parse::<u32>()
            && h1 <= 24
        {
            let h1_start = before_trim.len() - h1_raw.len();
            if !out.iter().any(|x| h1_start >= x.start && h1_start < x.end) {
                let prev_marker = head_before_h1
                    .trim_end()
                    .rsplit_once(char::is_whitespace)
                    .map_or_else(|| head_before_h1.trim_end(), |(_, w)| w)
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
        if let Some(canon) = weekday_canonical(word) {
            out.push(TemporalToken {
                anchor: TemporalAnchor::Weekday(canon.to_string()),
                key: canon.to_string(),
                start: offset,
                end: offset + word.len(),
            });
            continue;
        }
        if let Some(base) = word.split('-').next()
            && let Some(canon) = weekday_canonical(base)
        {
            out.push(TemporalToken {
                anchor: TemporalAnchor::Weekday(canon.to_string()),
                key: canon.to_string(),
                start: offset,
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
    for (offset, word) in text.unicode_word_indices() {
        if word == "may" {
            continue;
        }
        if let Some(canon) = month_canonical(word) {
            out.push(TemporalToken {
                anchor: TemporalAnchor::Month(canon.to_string()),
                key: canon.to_string(),
                start: offset,
                end: offset + word.len(),
            });
        }
    }
    if out.is_empty() {
        for m in (1u8..=12).rev() {
            let needle = format!("{m}月");
            let mut search_from = 0usize;
            while let Some(rel) = text[search_from..].find(&needle) {
                let pos = search_from + rel;
                let end = pos + needle.len();
                let left_digit = text[..pos]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_ascii_digit());
                let right_day = text[end..].chars().next().is_some_and(|c| c == '日');
                if !left_digit && !right_day {
                    let key = format!("mon:{m:02}");
                    out.push(TemporalToken {
                        anchor: TemporalAnchor::Month(key.clone()),
                        key,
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

fn parse_day_ordinal(raw: &str) -> Option<u32> {
    let lower = raw.to_lowercase();
    let core = lower
        .strip_suffix("st")
        .or_else(|| lower.strip_suffix("nd"))
        .or_else(|| lower.strip_suffix("rd"))
        .or_else(|| lower.strip_suffix("th"))
        .or_else(|| lower.strip_suffix("er"))
        .or_else(|| lower.strip_suffix('º'))
        .or_else(|| lower.strip_suffix('ª'))
        .unwrap_or(&lower);
    let day = core.parse::<u32>().ok()?;
    (1..=31).contains(&day).then_some(day)
}

pub(crate) fn extract_month_day_tokens(text: &str, lang: &str) -> Vec<TemporalToken> {
    let mut out = Vec::new();
    let words: Vec<(usize, &str)> = text.unicode_word_indices().collect();
    for i in 0..words.len() {
        let (off, w) = words[i];
        if w == "may" {
            continue;
        }
        let Some(mon) = month_canonical(w) else {
            continue;
        };
        let mon_num = &mon[4..];
        if let Some(&(next_off, nw)) = words.get(i + 1)
            && !text[off + w.len()..next_off].contains([',', '.', ';', ':', '\n'])
            && let Some(day) = parse_day_ordinal(nw)
        {
            let key = format!("date:{mon_num}-{day:02}");
            out.push(TemporalToken {
                anchor: TemporalAnchor::MonthDay(key.clone()),
                key,
                start: off,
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
            let (poff, pw) = words[pi];
            if !text[poff + pw.len()..off].contains([',', ';', ':', '\n'])
                && let Some(day) = parse_day_ordinal(pw)
            {
                let key = format!("date:{mon_num}-{day:02}");
                out.push(TemporalToken {
                    anchor: TemporalAnchor::MonthDay(key.clone()),
                    key,
                    start: poff,
                    end: off + w.len(),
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

    // Numeric ISO (`2026-06-04`) and European dotted (`04.06.2026`) dates.
    for (offset, tok) in text.split_whitespace().map(|s| {
        let start = s.as_ptr() as usize - text.as_ptr() as usize;
        (
            start,
            s.trim_matches(|c: char| !c.is_ascii_digit() && c != '-' && c != '.'),
        )
    }) {
        let delta = tok.as_ptr() as usize - (text.as_ptr() as usize + offset);
        let tok_start = offset + delta;
        let tok_end = tok_start + tok.len();
        if let Some((y, md)) = tok.split_once('-')
            && y.len() == 4
            && y.bytes().all(|b| b.is_ascii_digit())
            && let Some((m_s, d_s)) = md.split_once('-')
            && let (Ok(m), Ok(d)) = (m_s.parse::<u32>(), d_s.parse::<u32>())
            && (1..=12).contains(&m)
            && (1..=31).contains(&d)
        {
            let key = format!("date:{m:02}-{d:02}");
            out.push(TemporalToken {
                anchor: TemporalAnchor::MonthDay(key.clone()),
                key,
                start: tok_start,
                end: tok_end,
            });
        } else if let Some((y, md)) = tok.split_once('/')
            && y.len() == 4
            && y.bytes().all(|b| b.is_ascii_digit())
            && let Some((m_s, d_s)) = md.split_once('/')
            && let (Ok(m), Ok(d)) = (m_s.parse::<u32>(), d_s.parse::<u32>())
            && (1..=12).contains(&m)
            && (1..=31).contains(&d)
        {
            let key = format!("date:{m:02}-{d:02}");
            out.push(TemporalToken {
                anchor: TemporalAnchor::MonthDay(key.clone()),
                key,
                start: tok_start,
                end: tok_end,
            });
        } else if tok.split('/').count() == 3 {
            let parts: Vec<&str> = tok.split('/').collect();
            if parts[2].len() == 4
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
                let key = format!("date:{m:02}-{d:02}");
                out.push(TemporalToken {
                    anchor: TemporalAnchor::MonthDay(key.clone()),
                    key,
                    start: tok_start,
                    end: tok_end,
                });
            }
        } else {
            let parts: Vec<&str> = tok.split('.').collect();
            if parts.len() == 3
                && parts[2].len() == 4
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
                let key = format!("date:{m:02}-{d:02}");
                out.push(TemporalToken {
                    anchor: TemporalAnchor::MonthDay(key.clone()),
                    key,
                    start: tok_start,
                    end: tok_end,
                });
            }
        }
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
    extend_non_overlapping(&mut all, extract_month_tokens(text));
    extend_non_overlapping(&mut all, extract_year_tokens(text, lang));
    extend_non_overlapping(&mut all, extract_relative_day_tokens(text, lang));
    extend_non_overlapping(&mut all, extract_time_of_day_tokens(text, lang));
    if all.is_empty() {
        all.extend(extract_duration_tokens(text, lang));
    }
    all.sort_by_key(|t| t.start);
    all
}

fn extract_time_of_day_tokens(text: &str, lang: &str) -> Vec<TemporalToken> {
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
        let w = raw_w.to_lowercase();
        let prev = preceding_word_lower(text, off).unwrap_or_default();
        let key = match w.as_str() {
            "morning" | "morgens" | "vormittag" | "vormittags" | "matin" | "matinée"
            | "mattina" | "mattino" | "manhã" | "ochtend" | "ochtends" | "voormiddag" => {
                Some("tod:morning")
            }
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
            "afternoon" | "nachmittag" | "nachmittags" | "pomeriggio" | "namiddag" => {
                Some("tod:afternoon")
            }
            "tarde" if matches!(lang, "es" | "pt") => Some("tod:afternoon"),
            "middag" | "middags" if lang == "nl" => Some("tod:afternoon"),
            "dusk" | "sunset" | "abenddämmerung" | "sonnenuntergang" | "crépuscule"
            | "atardecer" | "tramonto" | "crepuscolo" | "anoitecer" | "schemering" => {
                Some("tod:dusk")
            }
            "evening" | "abend" | "abends" | "soir" | "soirée" | "sera" | "serata" | "avond"
            | "avonds" => Some("tod:evening"),
            "night" | "nacht" | "nachts" | "nuit" | "noche" | "notte" | "noite" => {
                Some("tod:night")
            }
            "midnight" | "mitternacht" | "minuit" | "medianoche" | "mezzanotte" | "middernacht" => {
                Some("tod:midnight")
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

fn extract_relative_day_tokens(text: &str, lang: &str) -> Vec<TemporalToken> {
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

fn extract_duration_tokens(text: &str, lang: &str) -> Vec<TemporalToken> {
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
                "informe",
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
                "vol",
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
                "les",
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
                "firma",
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
                "probe",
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
                "taller",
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
                "check in",
                "checks in",
                "checked in",
                "einchecken",
                "enregistrement",
                "facturación",
                "inchecken",
                "チェックイン",
            ],
        ),
        (
            "ev:checkout",
            &[
                "checkout",
                "check-out",
                "check out",
                "checks out",
                "checked out",
                "auschecken",
                "uitchecken",
                "チェックアウト",
            ],
        ),
        (
            "ev:departure",
            &[
                "departure",
                "departures",
                "takeoff",
                "abfahrt",
                "abfahrtszeit",
                "abflug",
                "abflugzeit",
                "départ",
                "décollage",
                "salida",
                "salidas",
                "partenza",
                "partenze",
                "partida",
                "saída",
                "vertrek",
                "vertrektijd",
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
                "landing",
                "ankunft",
                "ankunftszeit",
                "landung",
                "arrivée",
                "arriver",
                "atterrissage",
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
                "retour",
                "retourne",
                "revient",
                "regreso",
                "vuelta",
                "regresa",
                "vuelve",
                "ritorno",
                "ritorna",
                "torna",
                "retorno",
                "volta",
                "retorna",
                "terugkeer",
                "terugkomst",
                "terugkeren",
                "帰国",
                "帰宅",
                "帰着",
            ],
        ),
        (
            "ev:opening",
            &[
                "opening",
                "öffnung",
                "öffnungszeit",
                "eröffnung",
                "ouverture",
                "apertura",
                "abertura",
                "openingstijd",
                "開館",
                "開店",
                "開場",
                "開演",
            ],
        ),
        (
            "ev:closing",
            &[
                "closing",
                "schließung",
                "schließungszeit",
                "fermeture",
                "cierre",
                "chiusura",
                "fechamento",
                "sluiting",
                "sluitingstijd",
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
                "boarding",
                "einsteigen",
                "embarquement",
                "embarque",
                "imbarco",
                "instappen",
                "搭乗",
            ],
        ),
        ("ev:gate", &["flugsteig", "搭乗口"]),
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
                "prüfung",
                "examen",
                "prueba",
                "prova",
                "teste",
                "toets",
                "試験",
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
        let stem_lower = w_lower
            .split_once(['\'', '’'])
            .and_then(|(pref, stem)| {
                (matches!(
                    pref,
                    "l" | "d"
                        | "s"
                        | "n"
                        | "c"
                        | "j"
                        | "m"
                        | "t"
                        | "qu"
                        | "un"
                        | "all"
                        | "dall"
                        | "dell"
                        | "nell"
                        | "sull"
                        | "coll"
                ) && !stem.is_empty())
                .then_some(stem)
            })
            .unwrap_or(w_lower.as_str());
        for &(key, aliases) in TABLE {
            let hit = aliases.iter().any(|alias| {
                if alias.contains('-') || alias.contains(' ') {
                    false
                } else {
                    w_lower == alias || stem_lower == *alias
                }
            });
            if hit {
                found.push(TemporalToken {
                    anchor: TemporalAnchor::Event(key.to_string()),
                    key: key.to_string(),
                    start: offset,
                    end: offset + raw_word.len(),
                });
                break;
            }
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
            let is_rep = tail.starts_with("の代わりに")
                || tail.starts_with("ではなく")
                || tail.starts_with("じゃなく");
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
                    | "um"
                    | "am"
                    | "à"
                    | "a"
                    | "au"
                    | "aux"
                    | "en"
                    | "alle"
                    | "all'"
                    | "alla"
                    | "às"
                    | "as"
                    | "ao"
                    | "das"
                    | "las"
                    | "los"
                    | "el"
                    | "la"
                    | "om"
                    | "op"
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
            let after_p = tail
                .strip_prefix('に')
                .or_else(|| tail.strip_prefix('で'))
                .unwrap_or(tail);
            if after_p.starts_with("ではなく")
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
        for _ in 0..3 {
            let is_neg = neg_words.iter().any(|nw| {
                prefix
                    .strip_suffix(*nw)
                    .is_some_and(|b| b.is_empty() || b.ends_with(|c: char| !c.is_alphanumeric()))
            }) || (lang == "fr"
                && prefix.strip_suffix("plus").is_some_and(|b| {
                    (b.is_empty() || b.ends_with(|c: char| !c.is_alphanumeric()))
                        && b.rsplit(&[',', ';', '.', ':'][..])
                            .next()
                            .is_some_and(|seg| {
                                seg.contains("n'")
                                    || seg.contains("n’")
                                    || seg.split_whitespace().any(|w| w == "ne")
                            })
                }));
            if is_neg {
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
                    | "um"
                    | "am"
                    | "à"
                    | "a"
                    | "au"
                    | "en"
                    | "alle"
                    | "allem"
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
                    | "em"
                    | "no"
                    | "na"
            ) {
                prefix = head.trim_end();
                continue;
            }
            break;
        }
    }
    found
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
}
