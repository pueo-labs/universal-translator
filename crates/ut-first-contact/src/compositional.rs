//! Compositional multi-argument CCG grammar induction (`Action(Agent, Theme, Modifier)` + polarity + SVO/SOV/VSO/VOS word-order typology) with sequential beam-particle Bayesian belief updates, active Expected Information Gain (EIG) query selection, and formal `EquivalenceClass` isomorphism abstention when competing grammars are observationally indistinguishable.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::schema::{AbstentionReason, EquivalenceClass, ExperimentProposal};

/// Grammatical polarity of a proposition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Polarity {
    Affirmative,
    Negative,
}

/// Core transitive clause word-order typology over Agent (S), Action (V), and Theme (O).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum WordOrderTypology {
    Svo,
    Sov,
    Vso,
    Vos,
}

impl WordOrderTypology {
    pub const ALL: [Self; 4] = [Self::Svo, Self::Sov, Self::Vso, Self::Vos];

    pub fn label(self) -> &'static str {
        match self {
            Self::Svo => "SVO",
            Self::Sov => "SOV",
            Self::Vso => "VSO",
            Self::Vos => "VOS",
        }
    }
}

/// Syntactic attachment site of the modifier relative to Theme or Action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModifierPosition {
    PreTheme,
    PostTheme,
    PreAction,
    PostAction,
}

impl ModifierPosition {
    pub const ALL: [Self; 4] = [
        Self::PreTheme,
        Self::PostTheme,
        Self::PreAction,
        Self::PostAction,
    ];
}

/// Syntactic placement of overt negation marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolarityPosition {
    ClauseInitial,
    PreVerbal,
    PostVerbal,
    ClauseFinal,
}

impl PolarityPosition {
    pub const ALL: [Self; 4] = [
        Self::ClauseInitial,
        Self::PreVerbal,
        Self::PostVerbal,
        Self::ClauseFinal,
    ];
}

/// Semantic slot role inside a linear utterance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SlotRole {
    Agent,
    Action,
    Theme,
    Modifier,
    PolarityNeg,
}

/// Combinatory Categorial Grammar (CCG) syntactic category.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum CcgCategory {
    S,
    Np,
    Forward(Box<CcgCategory>, Box<CcgCategory>),
    Backward(Box<CcgCategory>, Box<CcgCategory>),
}

impl CcgCategory {
    pub fn fwd(res: CcgCategory, arg: CcgCategory) -> Self {
        Self::Forward(Box::new(res), Box::new(arg))
    }

    pub fn bwd(res: CcgCategory, arg: CcgCategory) -> Self {
        Self::Backward(Box::new(res), Box::new(arg))
    }

    /// Forward function application (`X/Y  Y => X`).
    pub fn apply_forward(&self, right: &Self) -> Option<Self> {
        match self {
            Self::Forward(res, arg) if arg.as_ref() == right => Some((**res).clone()),
            _ => None,
        }
    }

    /// Backward function application (`Y  X\Y => X`).
    pub fn apply_backward(&self, left: &Self) -> Option<Self> {
        match self {
            Self::Backward(res, arg) if arg.as_ref() == left => Some((**res).clone()),
            _ => None,
        }
    }

    /// Forward harmonic composition (`X/Y  Y/Z => X/Z`).
    pub fn compose_forward(&self, right: &Self) -> Option<Self> {
        match (self, right) {
            (Self::Forward(x, y1), Self::Forward(y2, z)) if y1 == y2 => {
                Some(Self::fwd((**x).clone(), (**z).clone()))
            }
            _ => None,
        }
    }

    /// Backward harmonic composition (`Y\Z  X\Y => X\Z`).
    pub fn compose_backward(&self, left: &Self) -> Option<Self> {
        match (left, self) {
            (Self::Backward(y1, z), Self::Backward(x, y2)) if y1 == y2 => {
                Some(Self::bwd((**x).clone(), (**z).clone()))
            }
            _ => None,
        }
    }
}

impl fmt::Display for CcgCategory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::S => write!(f, "S"),
            Self::Np => write!(f, "NP"),
            Self::Forward(res, arg) => write!(f, "({res}/{arg})"),
            Self::Backward(res, arg) => write!(f, "({res}\\{arg})"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CcgCombinator {
    Lexical,
    ForwardApply,
    BackwardApply,
    ForwardCompose,
    BackwardCompose,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CcgDerivationNode {
    pub span: (usize, usize),
    pub category: CcgCategory,
    pub combinator: CcgCombinator,
    pub semantic_repr: String,
    pub children: Vec<CcgDerivationNode>,
}

/// Complete structural CCG grammar over clause order, modifier attachment, and polarity placement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct CompositionalGrammar {
    pub word_order: WordOrderTypology,
    pub modifier_pos: ModifierPosition,
    pub polarity_pos: PolarityPosition,
}

impl CompositionalGrammar {
    /// Enumerate all 64 structural grammars (`4 x 4 x 4`).
    pub fn all_structural_grammars() -> Vec<Self> {
        let mut out = Vec::with_capacity(64);
        for word_order in WordOrderTypology::ALL {
            for modifier_pos in ModifierPosition::ALL {
                for polarity_pos in PolarityPosition::ALL {
                    out.push(Self {
                        word_order,
                        modifier_pos,
                        polarity_pos,
                    });
                }
            }
        }
        out
    }

    pub fn description(&self) -> String {
        format!(
            "{}:{:?}:{:?}",
            self.word_order.label(),
            self.modifier_pos,
            self.polarity_pos
        )
    }

    /// Verb CCG syntactic category realizing `word_order`.
    pub fn verb_category(&self) -> CcgCategory {
        match self.word_order {
            WordOrderTypology::Svo => {
                // Takes Theme on right -> (S\NP), then Agent on left -> S
                CcgCategory::fwd(
                    CcgCategory::bwd(CcgCategory::S, CcgCategory::Np),
                    CcgCategory::Np,
                )
            }
            WordOrderTypology::Sov => {
                // Takes Theme on left -> (S\NP), then Agent on left -> S
                CcgCategory::bwd(
                    CcgCategory::bwd(CcgCategory::S, CcgCategory::Np),
                    CcgCategory::Np,
                )
            }
            WordOrderTypology::Vso | WordOrderTypology::Vos => {
                // Takes two NP arguments sequentially on the right -> S
                CcgCategory::fwd(
                    CcgCategory::fwd(CcgCategory::S, CcgCategory::Np),
                    CcgCategory::Np,
                )
            }
        }
    }

    /// CCG lexical category for each semantic slot under this grammar.
    pub fn category_for_slot(&self, role: SlotRole) -> CcgCategory {
        let v_cat = self.verb_category();
        match role {
            SlotRole::Agent | SlotRole::Theme => CcgCategory::Np,
            SlotRole::Action => v_cat,
            SlotRole::Modifier => match self.modifier_pos {
                ModifierPosition::PreTheme => CcgCategory::fwd(CcgCategory::Np, CcgCategory::Np),
                ModifierPosition::PostTheme => CcgCategory::bwd(CcgCategory::Np, CcgCategory::Np),
                ModifierPosition::PreAction => CcgCategory::fwd(v_cat.clone(), v_cat),
                ModifierPosition::PostAction => CcgCategory::bwd(v_cat.clone(), v_cat),
            },
            SlotRole::PolarityNeg => match self.polarity_pos {
                PolarityPosition::ClauseInitial => CcgCategory::fwd(CcgCategory::S, CcgCategory::S),
                PolarityPosition::ClauseFinal => CcgCategory::bwd(CcgCategory::S, CcgCategory::S),
                PolarityPosition::PreVerbal => CcgCategory::fwd(v_cat.clone(), v_cat),
                PolarityPosition::PostVerbal => CcgCategory::bwd(v_cat.clone(), v_cat),
            },
        }
    }

    /// Exact ordered sequence of slot roles generated by this CCG grammar.
    pub fn slot_sequence(&self, has_modifier: bool, polarity: Polarity) -> Vec<SlotRole> {
        let mut slots = match self.word_order {
            WordOrderTypology::Svo => vec![SlotRole::Agent, SlotRole::Action, SlotRole::Theme],
            WordOrderTypology::Sov => vec![SlotRole::Agent, SlotRole::Theme, SlotRole::Action],
            WordOrderTypology::Vso => vec![SlotRole::Action, SlotRole::Agent, SlotRole::Theme],
            WordOrderTypology::Vos => vec![SlotRole::Action, SlotRole::Theme, SlotRole::Agent],
        };

        if has_modifier {
            match self.modifier_pos {
                ModifierPosition::PreTheme => {
                    if let Some(idx) = slots.iter().position(|r| *r == SlotRole::Theme) {
                        slots.insert(idx, SlotRole::Modifier);
                    }
                }
                ModifierPosition::PostTheme => {
                    if let Some(idx) = slots.iter().position(|r| *r == SlotRole::Theme) {
                        slots.insert(idx + 1, SlotRole::Modifier);
                    }
                }
                ModifierPosition::PreAction => {
                    if let Some(idx) = slots.iter().position(|r| *r == SlotRole::Action) {
                        slots.insert(idx, SlotRole::Modifier);
                    }
                }
                ModifierPosition::PostAction => {
                    if let Some(idx) = slots.iter().position(|r| *r == SlotRole::Action) {
                        slots.insert(idx + 1, SlotRole::Modifier);
                    }
                }
            }
        }

        if polarity == Polarity::Negative {
            match self.polarity_pos {
                PolarityPosition::ClauseInitial => slots.insert(0, SlotRole::PolarityNeg),
                PolarityPosition::ClauseFinal => slots.push(SlotRole::PolarityNeg),
                PolarityPosition::PreVerbal => {
                    if let Some(idx) = slots.iter().position(|r| *r == SlotRole::Action) {
                        slots.insert(idx, SlotRole::PolarityNeg);
                    }
                }
                PolarityPosition::PostVerbal => {
                    if let Some(idx) = slots.iter().position(|r| *r == SlotRole::Action) {
                        slots.insert(idx + 1, SlotRole::PolarityNeg);
                    }
                }
            }
        }
        slots
    }

    /// Build a genuine CCG CKY-chart derivation proving the token sequence reduces to `S`.
    pub fn build_ccg_derivation(
        &self,
        tokens: &[String],
        prop: &Proposition,
    ) -> Option<CcgDerivationNode> {
        let slots = self.slot_sequence(prop.modifier.is_some(), prop.polarity);
        if tokens.len() != slots.len() || tokens.is_empty() {
            return None;
        }
        let n = tokens.len();

        #[derive(Clone)]
        struct ChartEntry {
            cat: CcgCategory,
            sem: SemanticState,
            node: CcgDerivationNode,
        }

        #[derive(Clone, PartialEq, Eq)]
        struct SemanticState {
            agent: Option<String>,
            action: Option<String>,
            theme: Option<String>,
            modifier: Option<String>,
            negative: bool,
            /// Counts consumed NP arguments on the verb spine so VSO/VOS bind roles accurately.
            np_args_consumed: u8,
        }

        let mut chart: Vec<Vec<Vec<ChartEntry>>> = vec![vec![Vec::new(); n + 1]; n];
        for (i, (&role, tok)) in slots.iter().zip(tokens.iter()).enumerate() {
            let cat = self.category_for_slot(role);
            let mut sem = SemanticState {
                agent: None,
                action: None,
                theme: None,
                modifier: None,
                negative: false,
                np_args_consumed: 0,
            };
            match role {
                SlotRole::Agent => sem.agent = Some(prop.agent.clone()),
                SlotRole::Theme => sem.theme = Some(prop.theme.clone()),
                SlotRole::Action => sem.action = Some(prop.action.clone()),
                SlotRole::Modifier => sem.modifier = prop.modifier.clone(),
                SlotRole::PolarityNeg => sem.negative = true,
            }
            let sem_str = format!("{tok}:{role:?}");
            chart[i][i + 1].push(ChartEntry {
                cat,
                sem,
                node: CcgDerivationNode {
                    span: (i, i + 1),
                    category: self.category_for_slot(role),
                    combinator: CcgCombinator::Lexical,
                    semantic_repr: sem_str,
                    children: Vec::new(),
                },
            });
        }

        let combine_semantics = |fun_sem: &SemanticState,
                                 arg_sem: &SemanticState,
                                 word_order: WordOrderTypology|
         -> Option<SemanticState> {
            // Modifier or Polarity operator applying to NP or Verb
            if fun_sem.action.is_none() && (fun_sem.modifier.is_some() || fun_sem.negative) {
                let mut merged = arg_sem.clone();
                if let Some(m) = &fun_sem.modifier {
                    if merged.modifier.is_some() {
                        return None;
                    }
                    merged.modifier = Some(m.clone());
                }
                if fun_sem.negative {
                    if merged.negative {
                        return None;
                    }
                    merged.negative = true;
                }
                return Some(merged);
            }
            // Verb (or partially saturated VP) consuming an NP argument
            if fun_sem.action.is_some() && arg_sem.action.is_none() && !arg_sem.negative {
                let mut merged = fun_sem.clone();
                if let Some(m) = &arg_sem.modifier {
                    if merged.modifier.is_some() {
                        return None;
                    }
                    merged.modifier = Some(m.clone());
                }
                let expects_agent_first = matches!(word_order, WordOrderTypology::Vso);
                if merged.np_args_consumed == 0 {
                    if expects_agent_first {
                        let a = arg_sem.agent.as_ref()?;
                        merged.agent = Some(a.clone());
                    } else {
                        let t = arg_sem.theme.as_ref()?;
                        merged.theme = Some(t.clone());
                    }
                } else if merged.np_args_consumed == 1 {
                    if expects_agent_first {
                        let t = arg_sem.theme.as_ref()?;
                        merged.theme = Some(t.clone());
                    } else {
                        let a = arg_sem.agent.as_ref()?;
                        merged.agent = Some(a.clone());
                    }
                } else {
                    return None;
                }
                merged.np_args_consumed += 1;
                return Some(merged);
            }
            None
        };

        for span_len in 2..=n {
            for i in 0..=(n - span_len) {
                let j = i + span_len;
                let mut new_entries = Vec::new();
                for (k, right_span) in chart.iter().enumerate().take(j).skip(i + 1) {
                    for left in &chart[i][k] {
                        for right in &right_span[j] {
                            if let Some(res_cat) = left.cat.apply_forward(&right.cat)
                                && let Some(sem) =
                                    combine_semantics(&left.sem, &right.sem, self.word_order)
                            {
                                let sem_repr = format_sem_state(
                                    sem.action.as_deref(),
                                    sem.agent.as_deref(),
                                    sem.theme.as_deref(),
                                    sem.modifier.as_deref(),
                                    sem.negative,
                                );
                                new_entries.push(ChartEntry {
                                    cat: res_cat.clone(),
                                    sem,
                                    node: CcgDerivationNode {
                                        span: (i, j),
                                        category: res_cat,
                                        combinator: CcgCombinator::ForwardApply,
                                        semantic_repr: sem_repr,
                                        children: vec![left.node.clone(), right.node.clone()],
                                    },
                                });
                            }
                            if let Some(res_cat) = right.cat.apply_backward(&left.cat)
                                && let Some(sem) =
                                    combine_semantics(&right.sem, &left.sem, self.word_order)
                            {
                                let sem_repr = format_sem_state(
                                    sem.action.as_deref(),
                                    sem.agent.as_deref(),
                                    sem.theme.as_deref(),
                                    sem.modifier.as_deref(),
                                    sem.negative,
                                );
                                new_entries.push(ChartEntry {
                                    cat: res_cat.clone(),
                                    sem,
                                    node: CcgDerivationNode {
                                        span: (i, j),
                                        category: res_cat,
                                        combinator: CcgCombinator::BackwardApply,
                                        semantic_repr: sem_repr,
                                        children: vec![left.node.clone(), right.node.clone()],
                                    },
                                });
                            }
                        }
                    }
                }
                chart[i][j].extend(new_entries);
            }
        }

        chart[0][n].iter().find_map(|entry| {
            let matches_prop = entry.cat == CcgCategory::S
                && entry.sem.agent.as_deref() == Some(prop.agent.as_str())
                && entry.sem.action.as_deref() == Some(prop.action.as_str())
                && entry.sem.theme.as_deref() == Some(prop.theme.as_str())
                && entry.sem.modifier == prop.modifier
                && entry.sem.negative == (prop.polarity == Polarity::Negative);
            matches_prop.then(|| entry.node.clone())
        })
    }
}

fn format_sem_state(
    action: Option<&str>,
    agent: Option<&str>,
    theme: Option<&str>,
    modifier: Option<&str>,
    negative: bool,
) -> String {
    let core = format!(
        "{}({}, {}, {})",
        action.unwrap_or("_"),
        agent.unwrap_or("_"),
        theme.unwrap_or("_"),
        modifier.unwrap_or("-")
    );
    if negative {
        format!("NOT({core})")
    } else {
        core
    }
}

/// Grounded multi-argument proposition `Action(Agent, Theme, Modifier)` + `Polarity`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Proposition {
    pub agent: String,
    pub action: String,
    pub theme: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modifier: Option<String>,
    pub polarity: Polarity,
}

impl Proposition {
    pub fn canonical_label(&self) -> String {
        let m = self.modifier.as_deref().unwrap_or("-");
        let p = match self.polarity {
            Polarity::Affirmative => "+",
            Polarity::Negative => "-",
        };
        format!("{p}{}({}, {}, {m})", self.action, self.agent, self.theme)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompositionalOntology {
    pub agents: Vec<String>,
    pub actions: Vec<String>,
    pub themes: Vec<String>,
    pub modifiers: Vec<String>,
}

/// Concept identity bound to a surface token in a particle lexicon.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum ConceptKey {
    Agent(String),
    Action(String),
    Theme(String),
    Modifier(String),
    PolarityNeg,
}

impl ConceptKey {
    pub fn for_slot(prop: &Proposition, slot: SlotRole) -> Option<Self> {
        match slot {
            SlotRole::Agent => Some(Self::Agent(prop.agent.clone())),
            SlotRole::Action => Some(Self::Action(prop.action.clone())),
            SlotRole::Theme => Some(Self::Theme(prop.theme.clone())),
            SlotRole::Modifier => prop.modifier.as_ref().map(|m| Self::Modifier(m.clone())),
            SlotRole::PolarityNeg => {
                (prop.polarity == Polarity::Negative).then_some(Self::PolarityNeg)
            }
        }
    }
}

/// Grounded or cross-situationally ambiguous multi-argument observation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompositionalObservation {
    pub event_id: u64,
    pub tokens: Vec<String>,
    pub candidate_propositions: Vec<Proposition>,
    pub accepted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replaces_event_id: Option<u64>,
}

/// Single particle in the sequential Bayesian beam over `(CCG Grammar, Lexicon)`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GrammarParticle {
    pub grammar: CompositionalGrammar,
    pub concept_to_tok: BTreeMap<ConceptKey, String>,
    pub tok_to_concept: BTreeMap<String, ConceptKey>,
    pub log_weight: f64,
    pub posterior_prob: f64,
    pub consistent_hits: usize,
    pub slip_count: usize,
}

impl GrammarParticle {
    fn new(grammar: CompositionalGrammar) -> Self {
        Self {
            grammar,
            concept_to_tok: BTreeMap::new(),
            tok_to_concept: BTreeMap::new(),
            log_weight: 0.0,
            posterior_prob: 0.0,
            consistent_hits: 0,
            slip_count: 0,
        }
    }

    /// Parse `tokens` strictly under this particle's CCG grammar and learned lexicon.
    pub fn parse_tokens(
        &self,
        tokens: &[String],
        ontology: &CompositionalOntology,
    ) -> Option<(Proposition, CcgDerivationNode)> {
        for has_mod in [true, false] {
            for polarity in [Polarity::Affirmative, Polarity::Negative] {
                let slots = self.grammar.slot_sequence(has_mod, polarity);
                if slots.len() != tokens.len() {
                    continue;
                }
                let mut agent: Option<String> = None;
                let mut action: Option<String> = None;
                let mut theme: Option<String> = None;
                let mut modifier: Option<String> = None;
                let mut valid = true;

                for (&role, tok) in slots.iter().zip(tokens.iter()) {
                    let Some(concept) = self.tok_to_concept.get(tok) else {
                        valid = false;
                        break;
                    };
                    match (role, concept) {
                        (SlotRole::Agent, ConceptKey::Agent(a)) if ontology.agents.contains(a) => {
                            agent = Some(a.clone());
                        }
                        (SlotRole::Action, ConceptKey::Action(v))
                            if ontology.actions.contains(v) =>
                        {
                            action = Some(v.clone());
                        }
                        (SlotRole::Theme, ConceptKey::Theme(t)) if ontology.themes.contains(t) => {
                            theme = Some(t.clone());
                        }
                        (SlotRole::Modifier, ConceptKey::Modifier(m))
                            if ontology.modifiers.contains(m) =>
                        {
                            modifier = Some(m.clone());
                        }
                        (SlotRole::PolarityNeg, ConceptKey::PolarityNeg) => {}
                        _ => {
                            valid = false;
                            break;
                        }
                    }
                }
                if !valid {
                    continue;
                }
                if let (Some(a), Some(v), Some(t)) = (agent, action, theme) {
                    if has_mod && modifier.is_none() {
                        continue;
                    }
                    let prop = Proposition {
                        agent: a,
                        action: v,
                        theme: t,
                        modifier,
                        polarity,
                    };
                    if let Some(deriv) = self.grammar.build_ccg_derivation(tokens, &prop) {
                        return Some((prop, deriv));
                    }
                }
            }
        }
        None
    }

    /// Compose surface tokens under this particle if all required concepts are bound.
    pub fn compose_proposition(
        &self,
        prop: &Proposition,
    ) -> Option<(Vec<String>, CcgDerivationNode)> {
        let slots = self
            .grammar
            .slot_sequence(prop.modifier.is_some(), prop.polarity);
        let mut tokens = Vec::with_capacity(slots.len());
        for role in slots {
            let key = ConceptKey::for_slot(prop, role)?;
            let tok = self.concept_to_tok.get(&key)?.clone();
            tokens.push(tok);
        }
        let deriv = self.grammar.build_ccg_derivation(&tokens, prop)?;
        Some((tokens, deriv))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActiveQueryProposal {
    pub proposition: Proposition,
    pub expected_information_gain: f64,
    pub structural_eig_bits: f64,
    pub lexical_novelty_bonus: f64,
    pub rationale: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum CompositionalOutcome {
    ConfidentParse {
        proposition: Proposition,
        posterior: f64,
        derivation: CcgDerivationNode,
    },
    ConfidentCompose {
        tokens: Vec<String>,
        posterior: f64,
        derivation: CcgDerivationNode,
    },
    Abstain {
        equivalence_class: EquivalenceClass,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompositionalBeliefState {
    pub word_order_posteriors: BTreeMap<WordOrderTypology, f64>,
    pub modifier_pos_posteriors: BTreeMap<ModifierPosition, f64>,
    pub polarity_pos_posteriors: BTreeMap<PolarityPosition, f64>,
    pub equivalence_classes: Vec<EquivalenceClass>,
    pub top_grammars: Vec<(CompositionalGrammar, f64)>,
    pub particle_count: usize,
    pub belief_entropy_bits: f64,
}

#[derive(Debug, Clone)]
pub struct CompositionalConfig {
    pub beam_width: usize,
    pub slip_epsilon: f64,
    pub new_word_vocab_prior: f64,
    pub commit_threshold: f64,
}

impl Default for CompositionalConfig {
    fn default() -> Self {
        Self {
            beam_width: 256,
            slip_epsilon: 0.03,
            new_word_vocab_prior: 24.0,
            commit_threshold: 0.85,
        }
    }
}

/// Sequential Beam-Particle CCG Grammar & Lexicon Learner.
#[derive(Debug, Clone)]
pub struct CompositionalLearner {
    pub ontology: CompositionalOntology,
    pub config: CompositionalConfig,
    observations: Vec<CompositionalObservation>,
    superseded_ids: BTreeSet<u64>,
    particles: Vec<GrammarParticle>,
}

impl CompositionalLearner {
    pub fn new(ontology: CompositionalOntology, config: CompositionalConfig) -> Self {
        let mut particles: Vec<GrammarParticle> = CompositionalGrammar::all_structural_grammars()
            .into_iter()
            .map(GrammarParticle::new)
            .collect();
        normalize_particles(&mut particles);
        Self {
            ontology,
            config,
            observations: Vec::new(),
            superseded_ids: BTreeSet::new(),
            particles,
        }
    }

    pub fn particles(&self) -> &[GrammarParticle] {
        &self.particles
    }

    /// Incorporate an observation sequentially; if it corrects a prior event, selectively replay
    /// active non-superseded history so stale bindings disappear immediately with zero collateral damage.
    pub fn observe(&mut self, obs: CompositionalObservation) {
        let mut needs_replay = false;
        if let Some(old_id) = obs.replaces_event_id {
            self.superseded_ids.insert(old_id);
            needs_replay = true;
        }
        self.observations.push(obs);

        if needs_replay {
            self.rebuild_from_active_history();
        } else if let Some(last) = self.observations.last().cloned() {
            if last.accepted && !self.superseded_ids.contains(&last.event_id) {
                self.step_beam(&last);
            }
        }
    }

    fn rebuild_from_active_history(&mut self) {
        self.particles = CompositionalGrammar::all_structural_grammars()
            .into_iter()
            .map(GrammarParticle::new)
            .collect();
        normalize_particles(&mut self.particles);
        let active: Vec<CompositionalObservation> = self
            .observations
            .iter()
            .filter(|o| o.accepted && !self.superseded_ids.contains(&o.event_id))
            .cloned()
            .collect();
        for obs in &active {
            self.step_beam(obs);
        }
    }

    fn step_beam(&mut self, obs: &CompositionalObservation) {
        if obs.candidate_propositions.is_empty() {
            return;
        }
        let eps = self.config.slip_epsilon.clamp(1e-6, 0.45);
        let vocab_prior = self.config.new_word_vocab_prior.max(4.0);
        let log_cand_prior = -(obs.candidate_propositions.len() as f64).ln();
        let log_hit = (1.0 - eps).ln();
        let log_new_word = ((1.0 - eps) / vocab_prior).ln();
        let log_slip = (eps / vocab_prior).ln();
        let log_arity_miss = 1e-6_f64.ln();

        let mut next_candidates: Vec<GrammarParticle> =
            Vec::with_capacity(self.particles.len() * obs.candidate_propositions.len());

        for parent in &self.particles {
            for prop in &obs.candidate_propositions {
                let slots = parent
                    .grammar
                    .slot_sequence(prop.modifier.is_some(), prop.polarity);
                if slots.len() != obs.tokens.len() {
                    let mut p = parent.clone();
                    p.log_weight += log_cand_prior + log_arity_miss;
                    p.slip_count += 1;
                    next_candidates.push(p);
                    continue;
                }

                let mut p = parent.clone();
                let mut step_ll = log_cand_prior;
                for (&role, tok) in slots.iter().zip(obs.tokens.iter()) {
                    let Some(concept) = ConceptKey::for_slot(prop, role) else {
                        step_ll += log_arity_miss;
                        p.slip_count += 1;
                        continue;
                    };
                    match p.concept_to_tok.get(&concept) {
                        Some(bound_tok) if bound_tok == tok => {
                            step_ll += log_hit;
                            p.consistent_hits += 1;
                        }
                        Some(_) => {
                            step_ll += log_slip;
                            p.slip_count += 1;
                        }
                        None => {
                            if let Some(other_concept) = p.tok_to_concept.get(tok)
                                && *other_concept != concept
                            {
                                // Mutual exclusivity penalty when an existing token is claimed by a new concept
                                step_ll += log_slip;
                                p.slip_count += 1;
                            } else {
                                step_ll += log_new_word;
                                p.concept_to_tok.insert(concept.clone(), tok.clone());
                                p.tok_to_concept.insert(tok.clone(), concept);
                                p.consistent_hits += 1;
                            }
                        }
                    }
                }
                p.log_weight += step_ll;
                next_candidates.push(p);
            }
        }

        // Deduplicate structurally & lexically identical particles using exact logsumexp marginalization.
        let mut merged: BTreeMap<
            (CompositionalGrammar, BTreeMap<ConceptKey, String>),
            GrammarParticle,
        > = BTreeMap::new();
        for cand in next_candidates {
            let key = (cand.grammar, cand.concept_to_tok.clone());
            match merged.get_mut(&key) {
                Some(existing) => {
                    existing.log_weight = log_add_exp(existing.log_weight, cand.log_weight);
                }
                None => {
                    merged.insert(key, cand);
                }
            }
        }

        let mut list: Vec<GrammarParticle> = merged.into_values().collect();
        list.sort_by(|a, b| b.log_weight.total_cmp(&a.log_weight));

        // Equivalence-preserving beam truncation: never slice across ties at the beam boundary!
        let limit = self.config.beam_width.max(64);
        if list.len() > limit {
            let cutoff_lw = list[limit - 1].log_weight;
            let keep_len = list
                .iter()
                .position(|p| p.log_weight < cutoff_lw - 1e-6)
                .unwrap_or(list.len())
                .max(limit);
            list.truncate(keep_len);
        }

        normalize_particles(&mut list);
        self.particles = list;
    }

    pub fn belief_state(&self) -> CompositionalBeliefState {
        let mut wo_post: BTreeMap<WordOrderTypology, f64> = WordOrderTypology::ALL
            .into_iter()
            .map(|w| (w, 0.0))
            .collect();
        let mut mod_post: BTreeMap<ModifierPosition, f64> = ModifierPosition::ALL
            .into_iter()
            .map(|m| (m, 0.0))
            .collect();
        let mut pol_post: BTreeMap<PolarityPosition, f64> = PolarityPosition::ALL
            .into_iter()
            .map(|p| (p, 0.0))
            .collect();
        let mut grammar_mass: BTreeMap<CompositionalGrammar, f64> = BTreeMap::new();

        let mut entropy = 0.0;
        for p in &self.particles {
            if let Some(v) = wo_post.get_mut(&p.grammar.word_order) {
                *v += p.posterior_prob;
            }
            if let Some(v) = mod_post.get_mut(&p.grammar.modifier_pos) {
                *v += p.posterior_prob;
            }
            if let Some(v) = pol_post.get_mut(&p.grammar.polarity_pos) {
                *v += p.posterior_prob;
            }
            *grammar_mass.entry(p.grammar).or_insert(0.0) += p.posterior_prob;
            if p.posterior_prob > 1e-12 {
                entropy -= p.posterior_prob * p.posterior_prob.log2();
            }
        }

        let mut top_grammars: Vec<(CompositionalGrammar, f64)> = grammar_mass.into_iter().collect();
        top_grammars.sort_by(|a, b| b.1.total_cmp(&a.1));

        let mut eq_classes = Vec::new();
        if let Some((_, top_w)) = top_grammars.first() {
            let tied: Vec<(CompositionalGrammar, f64)> = top_grammars
                .iter()
                .filter(|(_, w)| (*top_w - *w).abs() < 1e-4 && *w > 1e-6)
                .copied()
                .collect();
            if tied.len() > 1 {
                let combined: f64 = tied.iter().map(|(_, w)| *w).sum();
                eq_classes.push(EquivalenceClass {
                    class_id: format!("grammar-isomorphism-{}", tied.len()),
                    competing_interpretations: tied.iter().map(|(g, _)| g.description()).collect(),
                    combined_posterior: combined,
                    reason: AbstentionReason::SymmetricUnobservedFactors,
                    distinguishing_experiment: None,
                });
            }
        }

        CompositionalBeliefState {
            word_order_posteriors: wo_post,
            modifier_pos_posteriors: mod_post,
            polarity_pos_posteriors: pol_post,
            equivalence_classes: eq_classes,
            top_grammars,
            particle_count: self.particles.len(),
            belief_entropy_bits: entropy,
        }
    }

    /// Interpret an observed token sequence via marginal CCG posterior with formal isomorphism abstention.
    pub fn interpret(&self, tokens: &[String]) -> CompositionalOutcome {
        let mut dist: BTreeMap<String, (f64, Option<(Proposition, CcgDerivationNode)>)> =
            BTreeMap::new();
        let mut unparsed_mass = 0.0;

        for p in &self.particles {
            if p.posterior_prob < 1e-9 {
                continue;
            }
            if let Some((prop, deriv)) = p.parse_tokens(tokens, &self.ontology) {
                let key = prop.canonical_label();
                let entry = dist.entry(key).or_insert((0.0, Some((prop, deriv))));
                entry.0 += p.posterior_prob;
            } else {
                unparsed_mass += p.posterior_prob;
            }
        }
        if unparsed_mass > 1e-9 {
            dist.insert("<unparseable>".into(), (unparsed_mass, None));
        }

        type RankedParse = (String, f64, Option<(Proposition, CcgDerivationNode)>);
        let mut ranked: Vec<RankedParse> = dist
            .into_iter()
            .map(|(k, (prob, payload))| (k, prob, payload))
            .collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1));

        let next_exp = self.default_distinguishing_experiment();
        let Some((top_label, top_prob, top_payload)) = ranked.first().cloned() else {
            return CompositionalOutcome::Abstain {
                equivalence_class: EquivalenceClass {
                    class_id: "empty-belief".into(),
                    competing_interpretations: vec![],
                    combined_posterior: 0.0,
                    reason: AbstentionReason::InsufficientContrast,
                    distinguishing_experiment: next_exp,
                },
            };
        };

        let tied: Vec<String> = ranked
            .iter()
            .filter(|(_, pr, _)| (top_prob - *pr).abs() < 1e-4 && *pr > 1e-6)
            .map(|(lbl, _, _)| lbl.clone())
            .collect();

        if tied.len() > 1 {
            let combined: f64 = ranked
                .iter()
                .filter(|(_, pr, _)| (top_prob - *pr).abs() < 1e-4)
                .map(|(_, pr, _)| *pr)
                .sum();
            return CompositionalOutcome::Abstain {
                equivalence_class: EquivalenceClass {
                    class_id: format!("parse-iso-{}", tied.len()),
                    competing_interpretations: tied,
                    combined_posterior: combined,
                    reason: AbstentionReason::SymmetricUnobservedFactors,
                    distinguishing_experiment: next_exp,
                },
            };
        }

        if top_prob < self.config.commit_threshold || top_label == "<unparseable>" {
            let rivals: Vec<String> = ranked
                .iter()
                .take(4)
                .filter(|(_, pr, _)| *pr > 0.05)
                .map(|(lbl, pr, _)| format!("{lbl} ({:.0}%)", pr * 100.0))
                .collect();
            return CompositionalOutcome::Abstain {
                equivalence_class: EquivalenceClass {
                    class_id: "low-confidence-parse".into(),
                    competing_interpretations: rivals,
                    combined_posterior: top_prob,
                    reason: if unparsed_mass > 0.5 {
                        AbstentionReason::InsufficientContrast
                    } else {
                        AbstentionReason::BelowConfidenceThreshold
                    },
                    distinguishing_experiment: next_exp,
                },
            };
        }

        if let Some((proposition, derivation)) = top_payload {
            CompositionalOutcome::ConfidentParse {
                proposition,
                posterior: top_prob,
                derivation,
            }
        } else {
            CompositionalOutcome::Abstain {
                equivalence_class: EquivalenceClass {
                    class_id: "unparseable".into(),
                    competing_interpretations: vec![],
                    combined_posterior: 0.0,
                    reason: AbstentionReason::InsufficientContrast,
                    distinguishing_experiment: next_exp,
                },
            }
        }
    }

    /// Compose an utterance for `prop` via marginal posterior over particles with formal abstention.
    pub fn compose(&self, prop: &Proposition) -> CompositionalOutcome {
        type ComposeMap = BTreeMap<String, (f64, Option<(Vec<String>, CcgDerivationNode)>)>;
        type RankedCompose = (String, f64, Option<(Vec<String>, CcgDerivationNode)>);
        let mut dist: ComposeMap = BTreeMap::new();
        let mut ungrounded_mass = 0.0;

        for p in &self.particles {
            if p.posterior_prob < 1e-9 {
                continue;
            }
            if let Some((tokens, deriv)) = p.compose_proposition(prop) {
                let key = tokens.join(" ");
                let entry = dist.entry(key).or_insert((0.0, Some((tokens, deriv))));
                entry.0 += p.posterior_prob;
            } else {
                ungrounded_mass += p.posterior_prob;
            }
        }
        if ungrounded_mass > 1e-9 {
            dist.insert("<ungrounded>".into(), (ungrounded_mass, None));
        }

        let mut ranked: Vec<RankedCompose> = dist
            .into_iter()
            .map(|(k, (prob, payload))| (k, prob, payload))
            .collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1));

        let next_exp = self.default_distinguishing_experiment();
        let Some((top_utt, top_prob, top_payload)) = ranked.first().cloned() else {
            return CompositionalOutcome::Abstain {
                equivalence_class: EquivalenceClass {
                    class_id: "empty-compose".into(),
                    competing_interpretations: vec![],
                    combined_posterior: 0.0,
                    reason: AbstentionReason::InsufficientContrast,
                    distinguishing_experiment: next_exp,
                },
            };
        };

        let tied: Vec<String> = ranked
            .iter()
            .filter(|(_, pr, _)| (top_prob - *pr).abs() < 1e-4 && *pr > 1e-6)
            .map(|(lbl, _, _)| lbl.clone())
            .collect();

        if tied.len() > 1 {
            let combined: f64 = ranked
                .iter()
                .filter(|(_, pr, _)| (top_prob - *pr).abs() < 1e-4)
                .map(|(_, pr, _)| *pr)
                .sum();
            return CompositionalOutcome::Abstain {
                equivalence_class: EquivalenceClass {
                    class_id: format!("compose-iso-{}", tied.len()),
                    competing_interpretations: tied,
                    combined_posterior: combined,
                    reason: AbstentionReason::SymmetricUnobservedFactors,
                    distinguishing_experiment: next_exp,
                },
            };
        }

        if top_prob < self.config.commit_threshold || top_utt == "<ungrounded>" {
            let rivals: Vec<String> = ranked
                .iter()
                .take(4)
                .filter(|(_, pr, _)| *pr > 0.05)
                .map(|(lbl, pr, _)| format!("{lbl} ({:.0}%)", pr * 100.0))
                .collect();
            return CompositionalOutcome::Abstain {
                equivalence_class: EquivalenceClass {
                    class_id: "low-confidence-compose".into(),
                    competing_interpretations: rivals,
                    combined_posterior: top_prob,
                    reason: if ungrounded_mass > 0.5 {
                        AbstentionReason::InsufficientContrast
                    } else {
                        AbstentionReason::BelowConfidenceThreshold
                    },
                    distinguishing_experiment: next_exp,
                },
            };
        }

        if let Some((tokens, derivation)) = top_payload {
            CompositionalOutcome::ConfidentCompose {
                tokens,
                posterior: top_prob,
                derivation,
            }
        } else {
            CompositionalOutcome::Abstain {
                equivalence_class: EquivalenceClass {
                    class_id: "ungrounded-compose".into(),
                    competing_interpretations: vec![],
                    combined_posterior: 0.0,
                    reason: AbstentionReason::InsufficientContrast,
                    distinguishing_experiment: next_exp,
                },
            }
        }
    }

    /// Rank candidate demonstrations by exact Bayesian Expected Information Gain (EIG) over the
    /// `(Grammar, Lexicon)` beam posterior, naturally discovering minimal-pair queries!
    pub fn propose_next_query(&self, candidates: &[Proposition]) -> Option<ActiveQueryProposal> {
        let mut seen_props: BTreeSet<Proposition> = BTreeSet::new();
        for o in &self.observations {
            if o.accepted
                && !self.superseded_ids.contains(&o.event_id)
                && o.candidate_propositions.len() == 1
            {
                seen_props.insert(o.candidate_propositions[0].clone());
            }
        }

        let mut best: Option<ActiveQueryProposal> = None;
        for prop in candidates {
            if seen_props.contains(prop) {
                continue;
            }
            // Compute predictive distribution over observable structural-lexical signatures Y(q):
            // Seen concepts emit their bound token; unseen concepts emit a uniform "_FRESH_" placeholder
            // (so introducing multiple ungrounded words simultaneously produces identical signatures
            // and yields zero structural disambiguation gain!).
            let mut obs_sig_probs: BTreeMap<Vec<String>, f64> = BTreeMap::new();
            let mut expected_new_concepts = 0.0;

            for p in &self.particles {
                if p.posterior_prob < 1e-9 {
                    continue;
                }
                let slots = p
                    .grammar
                    .slot_sequence(prop.modifier.is_some(), prop.polarity);
                let mut sig = Vec::with_capacity(slots.len());
                let mut unbound_here = 0usize;
                for role in slots {
                    if let Some(key) = ConceptKey::for_slot(prop, role) {
                        if let Some(tok) = p.concept_to_tok.get(&key) {
                            sig.push(tok.clone());
                        } else {
                            unbound_here += 1;
                            sig.push("_FRESH_".into());
                        }
                    }
                }
                *obs_sig_probs.entry(sig).or_insert(0.0) += p.posterior_prob;
                // A query with exactly 1 fresh concept cleanly grounds that concept;
                // 2+ fresh concepts in the same utterance confound which token is which!
                let grounding_value = match unbound_here {
                    0 => 0.0,
                    1 => 1.0,
                    k => 0.25 / (k as f64),
                };
                expected_new_concepts += p.posterior_prob * grounding_value;
            }

            // Mutual information I(Particle; Y(q) | D) = H[P(Y(q) | D)] (since Y(q) is deterministic
            // per particle modulo tiny slip noise).
            let mut structural_eig = 0.0;
            for &prob in obs_sig_probs.values() {
                if prob > 1e-12 {
                    structural_eig -= prob * prob.log2();
                }
            }
            let lexical_bonus = expected_new_concepts * 0.65;
            let total_eig = structural_eig + lexical_bonus;

            let rationale = if structural_eig > 0.25 {
                format!(
                    "Minimal-pair contrast on {}: splits competing CCG grammars ({structural_eig:.2} bits EIG)",
                    prop.canonical_label()
                )
            } else {
                format!(
                    "Grounded lexical probe on {} (novelty bonus {lexical_bonus:.2})",
                    prop.canonical_label()
                )
            };

            if best
                .as_ref()
                .is_none_or(|b| total_eig > b.expected_information_gain + 1e-9)
            {
                best = Some(ActiveQueryProposal {
                    proposition: prop.clone(),
                    expected_information_gain: total_eig,
                    structural_eig_bits: structural_eig,
                    lexical_novelty_bonus: lexical_bonus,
                    rationale,
                });
            }
        }
        best
    }

    /// Generate candidate propositions from the ontology for query selection.
    pub fn enumerate_candidate_propositions(&self) -> Vec<Proposition> {
        let mut out = Vec::new();
        for a in &self.ontology.agents {
            for v in &self.ontology.actions {
                for t in &self.ontology.themes {
                    for m in &self.ontology.modifiers {
                        for pol in [Polarity::Affirmative, Polarity::Negative] {
                            out.push(Proposition {
                                agent: a.clone(),
                                action: v.clone(),
                                theme: t.clone(),
                                modifier: Some(m.clone()),
                                polarity: pol,
                            });
                        }
                    }
                }
            }
        }
        out
    }

    fn default_distinguishing_experiment(&self) -> Option<ExperimentProposal> {
        let cands = self.enumerate_candidate_propositions();
        let best = self.propose_next_query(&cands)?;
        Some(ExperimentProposal {
            action: best.proposition.action.clone(),
            object: best.proposition.canonical_label(),
            expected_information_gain: best.expected_information_gain,
            rationale: best.rationale,
        })
    }
}

fn log_add_exp(a: f64, b: f64) -> f64 {
    let m = a.max(b);
    if !m.is_finite() {
        return m;
    }
    m + ((a - m).exp() + (b - m).exp()).ln()
}

fn normalize_particles(particles: &mut [GrammarParticle]) {
    if particles.is_empty() {
        return;
    }
    let max_lw = particles
        .iter()
        .map(|p| p.log_weight)
        .fold(f64::NEG_INFINITY, f64::max);
    let mut sum = 0.0;
    for p in particles.iter_mut() {
        let w = (p.log_weight - max_lw).exp();
        p.posterior_prob = w;
        sum += w;
    }
    if sum > 0.0 {
        for p in particles.iter_mut() {
            p.posterior_prob /= sum;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct SealedCompositionalLanguage {
        grammar: CompositionalGrammar,
        agent_lex: BTreeMap<String, String>,
        action_lex: BTreeMap<String, String>,
        theme_lex: BTreeMap<String, String>,
        mod_lex: BTreeMap<String, String>,
        neg_tok: String,
    }

    impl SealedCompositionalLanguage {
        fn new(grammar: CompositionalGrammar, ontology: &CompositionalOntology, seed: u64) -> Self {
            let mut pool: Vec<String> = (1..=40).map(|i| format!("TOK_{i:02}")).collect();
            let mut s = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            for i in (1..pool.len()).rev() {
                s = s.wrapping_mul(6364136223846793005).wrapping_add(1);
                let j = ((s >> 32) as usize) % (i + 1);
                pool.swap(i, j);
            }
            let mut it = pool.into_iter();
            let mut take_map = |keys: &[String]| -> BTreeMap<String, String> {
                keys.iter()
                    .map(|k| (k.clone(), it.next().unwrap_or_else(|| format!("FALL_{k}"))))
                    .collect()
            };
            Self {
                grammar,
                agent_lex: take_map(&ontology.agents),
                action_lex: take_map(&ontology.actions),
                theme_lex: take_map(&ontology.themes),
                mod_lex: take_map(&ontology.modifiers),
                neg_tok: it.next().unwrap_or_else(|| "NEG".into()),
            }
        }

        fn render(&self, prop: &Proposition) -> Vec<String> {
            self.grammar
                .slot_sequence(prop.modifier.is_some(), prop.polarity)
                .into_iter()
                .filter_map(|slot| match slot {
                    SlotRole::Agent => self.agent_lex.get(&prop.agent).cloned(),
                    SlotRole::Action => self.action_lex.get(&prop.action).cloned(),
                    SlotRole::Theme => self.theme_lex.get(&prop.theme).cloned(),
                    SlotRole::Modifier => prop
                        .modifier
                        .as_ref()
                        .and_then(|m| self.mod_lex.get(m).cloned()),
                    SlotRole::PolarityNeg => Some(self.neg_tok.clone()),
                })
                .collect()
        }
    }

    fn sample_ontology() -> CompositionalOntology {
        CompositionalOntology {
            agents: vec!["alice".into(), "bob".into(), "carol".into()],
            actions: vec!["give".into(), "take".into(), "push".into()],
            themes: vec!["cup".into(), "cube".into(), "key".into()],
            modifiers: vec!["red".into(), "big".into(), "cold".into()],
        }
    }

    #[test]
    fn ccg_derives_all_64_structural_typologies_to_s() {
        // Verify harmonic forward/backward composition combinators directly
        let x_over_y = CcgCategory::fwd(CcgCategory::S, CcgCategory::Np);
        let y_over_z = CcgCategory::fwd(CcgCategory::Np, CcgCategory::S);
        assert_eq!(
            x_over_y.compose_forward(&y_over_z),
            Some(CcgCategory::fwd(CcgCategory::S, CcgCategory::S))
        );
        let y_back_z = CcgCategory::bwd(CcgCategory::Np, CcgCategory::S);
        let x_back_y = CcgCategory::bwd(CcgCategory::S, CcgCategory::Np);
        assert_eq!(
            x_back_y.compose_backward(&y_back_z),
            Some(CcgCategory::bwd(CcgCategory::S, CcgCategory::S))
        );

        let prop_pos = Proposition {
            agent: "alice".into(),
            action: "give".into(),
            theme: "cup".into(),
            modifier: Some("red".into()),
            polarity: Polarity::Affirmative,
        };
        let prop_neg = Proposition {
            polarity: Polarity::Negative,
            ..prop_pos.clone()
        };
        let ont = sample_ontology();
        for grammar in CompositionalGrammar::all_structural_grammars() {
            let lang = SealedCompositionalLanguage::new(grammar, &ont, 77);
            for prop in [&prop_pos, &prop_neg] {
                let toks = lang.render(prop);
                let deriv = grammar
                    .build_ccg_derivation(&toks, prop)
                    .expect("CCG derivation to S");
                assert_eq!(deriv.category, CcgCategory::S);
                assert_eq!(deriv.span, (0, toks.len()));
            }
        }
    }

    #[test]
    fn learners_induce_svo_sov_vso_vos_and_generalize_heldout() {
        let ont = sample_ontology();
        let grammars = [
            CompositionalGrammar {
                word_order: WordOrderTypology::Svo,
                modifier_pos: ModifierPosition::PreTheme,
                polarity_pos: PolarityPosition::PreVerbal,
            },
            CompositionalGrammar {
                word_order: WordOrderTypology::Sov,
                modifier_pos: ModifierPosition::PostTheme,
                polarity_pos: PolarityPosition::ClauseInitial,
            },
            CompositionalGrammar {
                word_order: WordOrderTypology::Vso,
                modifier_pos: ModifierPosition::PostAction,
                polarity_pos: PolarityPosition::PostVerbal,
            },
            CompositionalGrammar {
                word_order: WordOrderTypology::Vos,
                modifier_pos: ModifierPosition::PreTheme,
                polarity_pos: PolarityPosition::ClauseFinal,
            },
        ];

        for (idx, &grammar) in grammars.iter().enumerate() {
            let lang = SealedCompositionalLanguage::new(grammar, &ont, 100 + idx as u64);
            let mut learner =
                CompositionalLearner::new(ont.clone(), CompositionalConfig::default());

            let held_out = Proposition {
                agent: "carol".into(),
                action: "push".into(),
                theme: "key".into(),
                modifier: Some("cold".into()),
                polarity: Polarity::Negative,
            };
            let all_cands: Vec<Proposition> = learner
                .enumerate_candidate_propositions()
                .into_iter()
                .filter(|p| *p != held_out)
                .collect();

            // Active learning budget: 14 turns covers all 3*4 + 1 concepts and breaks every structural tie!
            for turn in 0..14 {
                let prop = learner
                    .propose_next_query(&all_cands)
                    .expect("query proposal")
                    .proposition;
                let toks = lang.render(&prop);
                learner.observe(CompositionalObservation {
                    event_id: (turn + 1) as u64,
                    tokens: toks,
                    candidate_propositions: vec![prop],
                    accepted: true,
                    replaces_event_id: None,
                });
            }

            let state = learner.belief_state();
            let top_wo_prob = state
                .word_order_posteriors
                .get(&grammar.word_order)
                .copied()
                .unwrap_or(0.0);
            assert!(
                top_wo_prob > 0.90,
                "expected {:?} posterior > 0.90, got {top_wo_prob:.3}",
                grammar.word_order
            );

            // Held-out novel combination never seen during training!
            let held_toks = lang.render(&held_out);
            match learner.interpret(&held_toks) {
                CompositionalOutcome::ConfidentParse {
                    proposition,
                    posterior,
                    derivation,
                } => {
                    assert_eq!(proposition, held_out);
                    assert!(posterior > 0.85);
                    assert_eq!(derivation.category, CcgCategory::S);
                }
                other => panic!(
                    "expected ConfidentParse on {:?}, got {:?}",
                    grammar.word_order, other
                ),
            }
            match learner.compose(&held_out) {
                CompositionalOutcome::ConfidentCompose { tokens, .. } => {
                    assert_eq!(tokens, held_toks);
                }
                other => panic!(
                    "expected ConfidentCompose on {:?}, got {:?}",
                    grammar.word_order, other
                ),
            }
        }
    }

    #[test]
    fn active_eig_beats_passive_random_on_same_budget() {
        let ont = sample_ontology();
        let grammar = CompositionalGrammar {
            word_order: WordOrderTypology::Vso,
            modifier_pos: ModifierPosition::PreTheme,
            polarity_pos: PolarityPosition::PostVerbal,
        };
        let held_out = vec![
            Proposition {
                agent: "carol".into(),
                action: "push".into(),
                theme: "key".into(),
                modifier: Some("cold".into()),
                polarity: Polarity::Negative,
            },
            Proposition {
                agent: "bob".into(),
                action: "take".into(),
                theme: "cube".into(),
                modifier: Some("big".into()),
                polarity: Polarity::Affirmative,
            },
        ];

        let mut active_hits = 0usize;
        let mut passive_hits = 0usize;
        let budget = 9usize;

        for seed in 0..8u64 {
            let lang = SealedCompositionalLanguage::new(grammar, &ont, 500 + seed);
            let mut active = CompositionalLearner::new(ont.clone(), CompositionalConfig::default());
            let mut passive =
                CompositionalLearner::new(ont.clone(), CompositionalConfig::default());
            let pool: Vec<Proposition> = active
                .enumerate_candidate_propositions()
                .into_iter()
                .filter(|p| !held_out.contains(p))
                .collect();

            let mut rng = seed.wrapping_mul(6364136223846793005).wrapping_add(11);
            for turn in 0..budget {
                let ap = active
                    .propose_next_query(&pool)
                    .expect("active")
                    .proposition;
                active.observe(CompositionalObservation {
                    event_id: turn as u64 + 1,
                    tokens: lang.render(&ap),
                    candidate_propositions: vec![ap],
                    accepted: true,
                    replaces_event_id: None,
                });

                rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
                let pp = &pool[((rng >> 32) as usize) % pool.len()];
                passive.observe(CompositionalObservation {
                    event_id: turn as u64 + 1,
                    tokens: lang.render(pp),
                    candidate_propositions: vec![pp.clone()],
                    accepted: true,
                    replaces_event_id: None,
                });
            }

            for h in &held_out {
                let toks = lang.render(h);
                if matches!(
                    active.interpret(&toks),
                    CompositionalOutcome::ConfidentParse { ref proposition, .. } if proposition == h
                ) {
                    active_hits += 1;
                }
                if matches!(
                    passive.interpret(&toks),
                    CompositionalOutcome::ConfidentParse { ref proposition, .. } if proposition == h
                ) {
                    passive_hits += 1;
                }
            }
        }
        assert!(
            active_hits > passive_hits,
            "Active EIG ({active_hits}) must beat Passive random ({passive_hits}) on budget {budget}"
        );
    }

    #[test]
    fn formal_equivalence_class_abstains_when_grammars_are_indistinguishable() {
        let ont = sample_ontology();
        // 1. Single observation: all 4 word orders x modifier positions are 100% isomorphic!
        let mut learner = CompositionalLearner::new(ont.clone(), CompositionalConfig::default());
        let p1 = Proposition {
            agent: "alice".into(),
            action: "give".into(),
            theme: "cup".into(),
            modifier: Some("red".into()),
            polarity: Polarity::Affirmative,
        };
        learner.observe(CompositionalObservation {
            event_id: 1,
            tokens: vec!["T1".into(), "T2".into(), "T3".into(), "T4".into()],
            candidate_propositions: vec![p1.clone()],
            accepted: true,
            replaces_event_id: None,
        });
        let belief = learner.belief_state();
        assert!(
            !belief.equivalence_classes.is_empty(),
            "single observation must surface grammar isomorphism EquivalenceClass"
        );
        assert_eq!(
            belief.equivalence_classes[0].reason,
            AbstentionReason::SymmetricUnobservedFactors
        );

        // 2. Affirmative-only observations resolving SVO + PreTheme still keep all 4 PolarityPositions tied!
        let grammar = CompositionalGrammar {
            word_order: WordOrderTypology::Svo,
            modifier_pos: ModifierPosition::PreTheme,
            polarity_pos: PolarityPosition::PreVerbal,
        };
        let lang = SealedCompositionalLanguage::new(grammar, &ont, 321);
        let mut aff_learner =
            CompositionalLearner::new(ont.clone(), CompositionalConfig::default());
        for (eid, prop) in [
            Proposition {
                agent: "alice".into(),
                action: "give".into(),
                theme: "cup".into(),
                modifier: Some("red".into()),
                polarity: Polarity::Affirmative,
            },
            Proposition {
                agent: "bob".into(),
                action: "give".into(),
                theme: "cube".into(),
                modifier: Some("big".into()),
                polarity: Polarity::Affirmative,
            },
            Proposition {
                agent: "alice".into(),
                action: "take".into(),
                theme: "cup".into(),
                modifier: Some("big".into()),
                polarity: Polarity::Affirmative,
            },
            Proposition {
                agent: "bob".into(),
                action: "take".into(),
                theme: "cube".into(),
                modifier: Some("red".into()),
                polarity: Polarity::Affirmative,
            },
        ]
        .into_iter()
        .enumerate()
        {
            aff_learner.observe(CompositionalObservation {
                event_id: eid as u64 + 1,
                tokens: lang.render(&prop),
                candidate_propositions: vec![prop],
                accepted: true,
                replaces_event_id: None,
            });
        }

        // Affirmative held-out composition works, while negative composition MUST abstain via EquivalenceClass!
        // Also verify active EIG proposes a Negative probe to resolve PolarityPosition!
        let neg_cands: Vec<Proposition> = aff_learner.enumerate_candidate_propositions();
        let next_q = aff_learner
            .propose_next_query(&neg_cands)
            .expect("polarity probe");
        assert_eq!(
            next_q.proposition.polarity,
            Polarity::Negative,
            "EIG should propose a Negative query when only Affirmative examples were seen"
        );
        let aff_q = Proposition {
            agent: "bob".into(),
            action: "take".into(),
            theme: "cup".into(),
            modifier: Some("big".into()),
            polarity: Polarity::Affirmative,
        };
        assert!(matches!(
            aff_learner.compose(&aff_q),
            CompositionalOutcome::ConfidentCompose { .. }
        ));
        let neg_q = Proposition {
            polarity: Polarity::Negative,
            ..aff_q
        };
        match aff_learner.compose(&neg_q) {
            CompositionalOutcome::Abstain { equivalence_class } => {
                assert_eq!(
                    equivalence_class.reason,
                    AbstentionReason::InsufficientContrast
                );
            }
            other => panic!("expected Abstain on unseen polarity, got {other:?}"),
        }
        // Interpret on reversed tokens after 1 observation must abstain via EquivalenceClass
        assert!(matches!(
            learner.interpret(&["T2".into(), "T1".into(), "T3".into(), "T4".into()]),
            CompositionalOutcome::Abstain { .. }
        ));

        // 3. Observational isomorphism in SOV: PostTheme vs PreAction BOTH linearize as [S, O, M, V]!
        let sov_post_theme = CompositionalGrammar {
            word_order: WordOrderTypology::Sov,
            modifier_pos: ModifierPosition::PostTheme,
            polarity_pos: PolarityPosition::ClauseInitial,
        };
        let sov_pre_action = CompositionalGrammar {
            word_order: WordOrderTypology::Sov,
            modifier_pos: ModifierPosition::PreAction,
            polarity_pos: PolarityPosition::ClauseInitial,
        };
        let sov_lang = SealedCompositionalLanguage::new(sov_post_theme, &ont, 999);
        let mut sov_learner = CompositionalLearner::new(ont, CompositionalConfig::default());
        for (eid, prop) in [
            Proposition {
                agent: "alice".into(),
                action: "give".into(),
                theme: "cup".into(),
                modifier: Some("red".into()),
                polarity: Polarity::Affirmative,
            },
            Proposition {
                agent: "bob".into(),
                action: "take".into(),
                theme: "cube".into(),
                modifier: Some("big".into()),
                polarity: Polarity::Negative,
            },
            Proposition {
                agent: "alice".into(),
                action: "take".into(),
                theme: "cup".into(),
                modifier: Some("big".into()),
                polarity: Polarity::Negative,
            },
        ]
        .into_iter()
        .enumerate()
        {
            sov_learner.observe(CompositionalObservation {
                event_id: eid as u64 + 1,
                tokens: sov_lang.render(&prop),
                candidate_propositions: vec![prop],
                accepted: true,
                replaces_event_id: None,
            });
        }
        let sov_belief = sov_learner.belief_state();
        assert!(
            !sov_belief.equivalence_classes.is_empty(),
            "SOV PostTheme and PreAction must remain tied in an EquivalenceClass"
        );
        let tied_names = &sov_belief.equivalence_classes[0].competing_interpretations;
        assert!(tied_names.contains(&sov_post_theme.description()));
        assert!(tied_names.contains(&sov_pre_action.description()));
    }

    #[test]
    fn cross_situational_ambiguity_and_partner_correction_recover_cleanly() {
        let ont = sample_ontology();
        let grammar = CompositionalGrammar {
            word_order: WordOrderTypology::Svo,
            modifier_pos: ModifierPosition::PreTheme,
            polarity_pos: PolarityPosition::PreVerbal,
        };
        let lang = SealedCompositionalLanguage::new(grammar, &ont, 42);
        let mut learner = CompositionalLearner::new(ont, CompositionalConfig::default());

        let p_true = Proposition {
            agent: "alice".into(),
            action: "give".into(),
            theme: "cup".into(),
            modifier: Some("red".into()),
            polarity: Polarity::Affirmative,
        };
        let p_distractor = Proposition {
            agent: "bob".into(),
            action: "push".into(),
            theme: "key".into(),
            modifier: Some("cold".into()),
            polarity: Polarity::Affirmative,
        };
        // Ambiguous scene 1
        learner.observe(CompositionalObservation {
            event_id: 1,
            tokens: lang.render(&p_true),
            candidate_propositions: vec![p_true.clone(), p_distractor],
            accepted: true,
            replaces_event_id: None,
        });
        // Disambiguating scene 2 + erroneous event 3 corrected by event 4
        let p2 = Proposition {
            agent: "alice".into(),
            action: "take".into(),
            theme: "cup".into(),
            modifier: Some("big".into()),
            polarity: Polarity::Negative,
        };
        learner.observe(CompositionalObservation {
            event_id: 2,
            tokens: lang.render(&p2),
            candidate_propositions: vec![p2],
            accepted: true,
            replaces_event_id: None,
        });

        let p3_bad = Proposition {
            agent: "bob".into(),
            action: "give".into(),
            theme: "cube".into(),
            modifier: Some("red".into()),
            polarity: Polarity::Affirmative,
        };
        learner.observe(CompositionalObservation {
            event_id: 3,
            tokens: vec![
                "BOGUS_A".into(),
                "BOGUS_V".into(),
                "BOGUS_M".into(),
                "BOGUS_O".into(),
            ],
            candidate_propositions: vec![p3_bad.clone()],
            accepted: true,
            replaces_event_id: None,
        });
        learner.observe(CompositionalObservation {
            event_id: 4,
            tokens: lang.render(&p3_bad),
            candidate_propositions: vec![p3_bad.clone()],
            accepted: true,
            replaces_event_id: Some(3),
        });

        let res = learner.interpret(&lang.render(&p3_bad));
        assert!(
            matches!(res, CompositionalOutcome::ConfidentParse { ref proposition, .. } if *proposition == p3_bad),
            "expected recovery after correction, got {res:?}"
        );
    }
}
