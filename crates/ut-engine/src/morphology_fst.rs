//! Pure-Rust weighted finite-state and templatic morphology engine with
//! unsupervised Minimum Description Length (MDL) morpheme segmentation.
//!
//! Extends beyond simple prefix/suffix slicing to support:
//! - Weighted finite-state transducers (`MorphFst`) over the tropical semiring,
//!   including explicit union and epsilon-filtered transducer composition;
//! - Circumfixes (e.g. `ge-…-t`, `ke-…-an`);
//! - Infixes (e.g. Tagalog `-um-` / `-in-` after consonant onset);
//! - Full and partial CV/CVC reduplication;
//! - State-split vowel harmony and stem-edge consonant/vowel alternations;
//! - Non-concatenative Semitic root-and-pattern templates (`C1aC2aC3`, `maC1C2aC3`,
//!   `C1uC2iC3`, geminate `C1aC2C2aC3`, quadriliterals);
//! - Unsupervised MDL morpheme segmentation (`segment_mdl`) using Viterbi boundary
//!   optimization and discontinuous infix extraction with no gold boundaries.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use unicode_segmentation::UnicodeSegmentation;
use ut_core::{UtError, UtResult};

const MAX_SURFACE_GRAPHEMES: usize = 128;
const MAX_COMPOSE_STATES: usize = 8_192;
const MAX_ANALYSIS_RESULTS: usize = 64;
const MAX_MDL_WORDS: usize = 16_384;
const MAX_MDL_WORD_GRAPHEMES: usize = 48;

/// Tropical semiring weight (`-ln(p)` additive cost, `min` choice).
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Serialize, Deserialize)]
pub struct TropicalWeight(pub f64);

impl TropicalWeight {
    /// Multiplicative identity (`0.0` cost).
    pub const ONE: Self = Self(0.0);
    /// Additive identity (`+inf`, unreachable path).
    pub const ZERO: Self = Self(f64::INFINITY);

    pub fn new(cost: f64) -> Self {
        if cost.is_nan() || cost < 0.0 {
            Self(0.0)
        } else {
            Self(cost)
        }
    }

    pub fn from_prob(prob: f64) -> Self {
        let clamped = prob.clamp(1e-12, 1.0);
        Self(-clamped.ln())
    }

    pub fn is_zero(self) -> bool {
        !self.0.is_finite()
    }

    pub fn otimes(self, rhs: Self) -> Self {
        if self.is_zero() || rhs.is_zero() {
            Self::ZERO
        } else {
            Self(self.0 + rhs.0)
        }
    }

    pub fn oplus(self, rhs: Self) -> Self {
        if self.0 <= rhs.0 { self } else { rhs }
    }
}

impl Default for TropicalWeight {
    fn default() -> Self {
        Self::ONE
    }
}

/// Edge where an affix attaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AffixEdge {
    Prefix,
    Suffix,
}

/// Anchor strategy for infix placement inside a stem.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InfixAnchor {
    /// After the maximal initial consonant onset cluster (e.g. `sulat` -> `s-um-ulat`, `trabaho` -> `tr-um-abaho`).
    AfterInitialOnset,
    /// After the first consonant grapheme when present, else at start (`aral` -> `um-aral`).
    AfterFirstConsonant,
    /// After the first vowel grapheme.
    AfterFirstVowel,
    /// At an explicit zero-based grapheme offset.
    AtGraphemeOffset(usize),
}

/// Mode for morphological reduplication.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReduplicationMode {
    /// Full stem repetition (`buku` -> `buku-buku` / `bukubuku`).
    Full,
    /// Partial `(C)?V` onset+vowel prefix copy (`basa` -> `babasa`, `aral` -> `aaral`).
    PartialCv,
    /// Partial `(C)?VC` first closed syllable copy (`takbo` -> `taktakbo`).
    PartialCvc,
    /// Copy the first `N` graphemes of the stem.
    PrefixGraphemes(usize),
}

/// One harmonic vowel class and its corresponding affix surface form.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct HarmonyClass {
    pub label: String,
    pub triggers: Vec<String>,
    pub affix: String,
}

/// Stem-edge morphophonological alternation (e.g. final obstruent voicing/lenition `p -> b`, `k -> ğ`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct StemAlternation {
    pub edge: AffixEdge,
    pub base_form: String,
    pub surface_form: String,
    #[serde(default)]
    pub before_vowel_only: bool,
}

/// Specification of a concatenative or non-concatenative morphological rule.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MorphRuleKind {
    Prefix {
        prefix: String,
        #[serde(default)]
        condition_prefix: Option<String>,
        #[serde(default)]
        remove_prefix: String,
    },
    Suffix {
        suffix: String,
        #[serde(default)]
        condition_suffix: Option<String>,
        #[serde(default)]
        remove_suffix: String,
        #[serde(default)]
        stem_alternations: Vec<StemAlternation>,
    },
    Circumfix {
        prefix: String,
        suffix: String,
        #[serde(default)]
        stem_alternations: Vec<StemAlternation>,
    },
    Infix {
        infix: String,
        anchor: InfixAnchor,
    },
    Reduplication {
        mode: ReduplicationMode,
        #[serde(default)]
        separator: String,
    },
    VowelHarmony {
        edge: AffixEdge,
        classes: Vec<HarmonyClass>,
        #[serde(default)]
        stem_alternations: Vec<StemAlternation>,
    },
    Template {
        pattern: String,
        #[serde(default)]
        radical_count: Option<usize>,
    },
}

/// Named, weighted morphological rule that compiles into a `MorphFst`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MorphRule {
    pub id: String,
    pub gloss: String,
    #[serde(default)]
    pub paradigm_class: Option<String>,
    #[serde(default)]
    pub weight: f64,
    pub spec: MorphRuleKind,
}

impl MorphRule {
    pub fn prefix(
        id: impl Into<String>,
        prefix: impl Into<String>,
        gloss: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            gloss: gloss.into(),
            paradigm_class: None,
            weight: 0.0,
            spec: MorphRuleKind::Prefix {
                prefix: prefix.into(),
                condition_prefix: None,
                remove_prefix: String::new(),
            },
        }
    }

    pub fn suffix(
        id: impl Into<String>,
        suffix: impl Into<String>,
        gloss: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            gloss: gloss.into(),
            paradigm_class: None,
            weight: 0.0,
            spec: MorphRuleKind::Suffix {
                suffix: suffix.into(),
                condition_suffix: None,
                remove_suffix: String::new(),
                stem_alternations: Vec::new(),
            },
        }
    }

    pub fn circumfix(
        id: impl Into<String>,
        prefix: impl Into<String>,
        suffix: impl Into<String>,
        gloss: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            gloss: gloss.into(),
            paradigm_class: None,
            weight: 0.0,
            spec: MorphRuleKind::Circumfix {
                prefix: prefix.into(),
                suffix: suffix.into(),
                stem_alternations: Vec::new(),
            },
        }
    }

    pub fn infix(
        id: impl Into<String>,
        infix: impl Into<String>,
        anchor: InfixAnchor,
        gloss: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            gloss: gloss.into(),
            paradigm_class: None,
            weight: 0.0,
            spec: MorphRuleKind::Infix {
                infix: infix.into(),
                anchor,
            },
        }
    }

    pub fn reduplication(
        id: impl Into<String>,
        mode: ReduplicationMode,
        separator: impl Into<String>,
        gloss: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            gloss: gloss.into(),
            paradigm_class: None,
            weight: 0.0,
            spec: MorphRuleKind::Reduplication {
                mode,
                separator: separator.into(),
            },
        }
    }

    pub fn vowel_harmony(
        id: impl Into<String>,
        edge: AffixEdge,
        classes: Vec<HarmonyClass>,
        stem_alternations: Vec<StemAlternation>,
        gloss: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            gloss: gloss.into(),
            paradigm_class: None,
            weight: 0.0,
            spec: MorphRuleKind::VowelHarmony {
                edge,
                classes,
                stem_alternations,
            },
        }
    }

    pub fn template(
        id: impl Into<String>,
        pattern: impl Into<String>,
        gloss: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            gloss: gloss.into(),
            paradigm_class: None,
            weight: 0.0,
            spec: MorphRuleKind::Template {
                pattern: pattern.into(),
                radical_count: None,
            },
        }
    }
}

/// Tape symbol on a `MorphFst` arc.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "sym", rename_all = "snake_case")]
pub enum FstSymbol {
    Epsilon,
    Literal(String),
    StemIdentity,
    ConsonantIdentity,
    HarmonyPass {
        class_label: String,
        triggers: Vec<String>,
    },
    RadicalSlot(usize),
    RedupCopy {
        mode: ReduplicationMode,
        separator: String,
    },
    InfixInsert {
        infix: String,
        anchor: InfixAnchor,
    },
}

/// Directed weighted transition in a `MorphFst`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FstTransition {
    pub from: usize,
    pub to: usize,
    pub input: FstSymbol,
    pub output: FstSymbol,
    pub weight: TropicalWeight,
    pub rule_id: Option<String>,
    pub gloss: Option<String>,
}

/// Summary metrics for an explicit compiled `MorphFst`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FstStats {
    pub state_count: usize,
    pub transition_count: usize,
    pub accepting_state_count: usize,
    pub compiled_rule_count: usize,
}

/// Weighted morphological analysis result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MorphAnalysis {
    pub surface: String,
    pub stem_or_root: String,
    pub radicals: Vec<String>,
    pub applied_rules: Vec<String>,
    pub glosses: Vec<String>,
    pub weight: f64,
}

/// Weighted morphological synthesis result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MorphSurface {
    pub stem_or_root: String,
    pub surface: String,
    pub applied_rules: Vec<String>,
    pub glosses: Vec<String>,
    pub weight: f64,
}

/// Paradigm or morphophonological violation detected when verifying a surface form.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParadigmViolation {
    pub surface: String,
    pub candidate_stem: String,
    pub rule_id: String,
    pub reason: String,
}

/// Parsed template token: either a radical slot `C1..C4` or a literal grapheme.
#[derive(Debug, Clone, PartialEq, Eq)]
enum TemplateToken {
    Slot(usize),
    Literal(String),
}

fn graphemes(s: &str) -> Vec<&str> {
    s.graphemes(true).collect()
}

fn is_vowel_grapheme(g: &str) -> bool {
    let Some(first) = g.chars().next() else {
        return false;
    };
    let lower = first.to_ascii_lowercase();
    matches!(
        lower,
        'a' | 'e'
            | 'i'
            | 'o'
            | 'u'
            | 'y'
            | 'ä'
            | 'ö'
            | 'ü'
            | 'ı'
            | 'é'
            | 'è'
            | 'ê'
            | 'á'
            | 'à'
            | 'ó'
            | 'ú'
            | 'ā'
            | 'ē'
            | 'ī'
            | 'ō'
            | 'ū'
            | 'ə'
            | 'ɔ'
            | 'ɛ'
            | 'ɪ'
            | 'ʊ'
    )
}

fn is_consonant_grapheme(g: &str) -> bool {
    !g.is_empty() && g.chars().any(char::is_alphabetic) && !is_vowel_grapheme(g)
}

fn parse_template_tokens(pattern: &str) -> UtResult<(Vec<TemplateToken>, usize)> {
    let gs = graphemes(pattern);
    if gs.is_empty() || gs.len() > 64 {
        return Err(UtError::Usage(
            "Morphological template pattern must have 1 to 64 graphemes.".into(),
        ));
    }
    let mut tokens = Vec::new();
    let mut max_slot = 0usize;
    let mut i = 0usize;
    while i < gs.len() {
        if gs[i] == "C"
            && let Some(digit_g) = gs.get(i + 1)
            && let Ok(slot) = digit_g.parse::<usize>()
            && (1..=4).contains(&slot)
        {
            max_slot = max_slot.max(slot);
            tokens.push(TemplateToken::Slot(slot));
            i += 2;
            continue;
        }
        tokens.push(TemplateToken::Literal(gs[i].to_owned()));
        i += 1;
    }
    if max_slot == 0 {
        return Err(UtError::Usage(format!(
            "Template '{pattern}' must contain at least one radical slot (C1..C4)."
        )));
    }
    Ok((tokens, max_slot))
}

/// Parse a root such as `"k-t-b"`, `"k t b"`, or `"ktb"` into individual radical graphemes.
pub fn parse_root_radicals(root: &str) -> Vec<String> {
    let trimmed = root.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if trimmed.contains(['-', ' ']) {
        trimmed
            .split(['-', ' '])
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect()
    } else {
        graphemes(trimmed)
            .into_iter()
            .filter(|g| is_consonant_grapheme(g))
            .map(ToOwned::to_owned)
            .collect()
    }
}

fn format_root_radicals(radicals: &[String]) -> String {
    radicals.join("-")
}

/// Explicit Weighted Finite-State Transducer (WFST) over graphemes and morphological slots.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MorphFst {
    pub start: usize,
    pub finals: BTreeMap<usize, TropicalWeight>,
    pub transitions: Vec<Vec<FstTransition>>,
    pub rules: Vec<MorphRule>,
}

impl MorphFst {
    pub fn empty() -> Self {
        Self {
            start: 0,
            finals: BTreeMap::new(),
            transitions: vec![Vec::new()],
            rules: Vec::new(),
        }
    }

    fn new_state(&mut self) -> usize {
        let id = self.transitions.len();
        self.transitions.push(Vec::new());
        id
    }

    fn add_arc(&mut self, arc: FstTransition) {
        if arc.from < self.transitions.len() {
            self.transitions[arc.from].push(arc);
        }
    }

    pub fn stats(&self) -> FstStats {
        let transition_count: usize = self.transitions.iter().map(Vec::len).sum();
        FstStats {
            state_count: self.transitions.len(),
            transition_count,
            accepting_state_count: self.finals.len(),
            compiled_rule_count: self.rules.len(),
        }
    }

    /// Compile a single `MorphRule` into an explicit weighted finite-state transducer.
    pub fn compile_rule(rule: &MorphRule) -> UtResult<Self> {
        let base_weight = TropicalWeight::new(rule.weight);
        let mut fst = Self::empty();
        fst.rules.push(rule.clone());

        let emit_literal_chain = |fst: &mut Self,
                                  mut cur: usize,
                                  text: &str,
                                  input_side: bool,
                                  rule_id: Option<&str>,
                                  gloss: Option<&str>,
                                  weight: TropicalWeight|
         -> usize {
            let mut first = true;
            for g in graphemes(text) {
                let next = fst.new_state();
                let sym = FstSymbol::Literal(g.to_owned());
                let (input, output) = if input_side {
                    (sym, FstSymbol::Epsilon)
                } else {
                    (FstSymbol::Epsilon, sym)
                };
                fst.add_arc(FstTransition {
                    from: cur,
                    to: next,
                    input,
                    output,
                    weight: if first { weight } else { TropicalWeight::ONE },
                    rule_id: if first {
                        rule_id.map(ToOwned::to_owned)
                    } else {
                        None
                    },
                    gloss: if first {
                        gloss.map(ToOwned::to_owned)
                    } else {
                        None
                    },
                });
                cur = next;
                first = false;
            }
            cur
        };

        let emit_stem_loop = |fst: &mut Self, start: usize, min_len: usize| -> usize {
            let mut cur = start;
            for _ in 0..min_len {
                let next = fst.new_state();
                fst.add_arc(FstTransition {
                    from: cur,
                    to: next,
                    input: FstSymbol::StemIdentity,
                    output: FstSymbol::StemIdentity,
                    weight: TropicalWeight::ONE,
                    rule_id: None,
                    gloss: None,
                });
                cur = next;
            }
            fst.add_arc(FstTransition {
                from: cur,
                to: cur,
                input: FstSymbol::StemIdentity,
                output: FstSymbol::StemIdentity,
                weight: TropicalWeight::ONE,
                rule_id: None,
                gloss: None,
            });
            cur
        };

        match &rule.spec {
            MorphRuleKind::Prefix {
                prefix,
                condition_prefix,
                remove_prefix,
            } => {
                if prefix.is_empty() && remove_prefix.is_empty() {
                    return Err(UtError::Usage(
                        "Prefix rule must insert or remove at least one grapheme.".into(),
                    ));
                }
                let cond_rem_tail: Option<&str> = match condition_prefix {
                    None => Some(""),
                    Some(cond) => {
                        if cond.starts_with(remove_prefix.as_str()) {
                            Some(&cond[remove_prefix.len()..])
                        } else if remove_prefix.starts_with(cond.as_str()) {
                            Some("")
                        } else {
                            None
                        }
                    }
                };
                if let Some(cond_tail) = cond_rem_tail {
                    let after_ins = emit_literal_chain(
                        &mut fst,
                        0,
                        prefix,
                        false,
                        Some(&rule.id),
                        Some(&rule.gloss),
                        base_weight,
                    );
                    let after_rem = if remove_prefix.is_empty() {
                        after_ins
                    } else {
                        emit_literal_chain(
                            &mut fst,
                            after_ins,
                            remove_prefix,
                            true,
                            if prefix.is_empty() {
                                Some(&rule.id)
                            } else {
                                None
                            },
                            if prefix.is_empty() {
                                Some(&rule.gloss)
                            } else {
                                None
                            },
                            if prefix.is_empty() {
                                base_weight
                            } else {
                                TropicalWeight::ONE
                            },
                        )
                    };
                    let mut stem_start = after_rem;
                    for g in graphemes(cond_tail) {
                        let next = fst.new_state();
                        fst.add_arc(FstTransition {
                            from: stem_start,
                            to: next,
                            input: FstSymbol::Literal(g.to_owned()),
                            output: FstSymbol::Literal(g.to_owned()),
                            weight: TropicalWeight::ONE,
                            rule_id: None,
                            gloss: None,
                        });
                        stem_start = next;
                    }
                    let min_tail = usize::from(cond_tail.is_empty());
                    let fin = emit_stem_loop(&mut fst, stem_start, min_tail);
                    fst.finals.insert(fin, TropicalWeight::ONE);
                }
            }
            MorphRuleKind::Suffix {
                suffix,
                condition_suffix,
                remove_suffix,
                stem_alternations,
            } => {
                if suffix.is_empty() && remove_suffix.is_empty() {
                    return Err(UtError::Usage(
                        "Suffix rule must insert or remove at least one grapheme.".into(),
                    ));
                }
                let cond_head: Option<&str> = match condition_suffix {
                    None => Some(""),
                    Some(cond) => {
                        if cond.ends_with(remove_suffix.as_str()) {
                            Some(&cond[..cond.len() - remove_suffix.len()])
                        } else if remove_suffix.ends_with(cond.as_str()) {
                            Some("")
                        } else {
                            None
                        }
                    }
                };
                if let Some(cond_prefix) = cond_head {
                    let stem_loop =
                        emit_stem_loop(&mut fst, 0, usize::from(cond_prefix.is_empty()));
                    let mut after_cond = stem_loop;
                    for g in graphemes(cond_prefix) {
                        let next = fst.new_state();
                        fst.add_arc(FstTransition {
                            from: after_cond,
                            to: next,
                            input: FstSymbol::Literal(g.to_owned()),
                            output: FstSymbol::Literal(g.to_owned()),
                            weight: TropicalWeight::ONE,
                            rule_id: None,
                            gloss: None,
                        });
                        after_cond = next;
                    }

                    let suffix_starts_vowel = graphemes(suffix)
                        .first()
                        .is_some_and(|g| is_vowel_grapheme(g));
                    let mut pre_suffix_states = vec![after_cond];
                    for alt in stem_alternations {
                        if alt.edge == AffixEdge::Suffix
                            && (!alt.before_vowel_only || suffix_starts_vowel)
                        {
                            let alt_s = fst.new_state();
                            fst.add_arc(FstTransition {
                                from: after_cond,
                                to: alt_s,
                                input: FstSymbol::Literal(alt.base_form.clone()),
                                output: FstSymbol::Literal(alt.surface_form.clone()),
                                weight: TropicalWeight::ONE,
                                rule_id: None,
                                gloss: None,
                            });
                            pre_suffix_states.push(alt_s);
                        }
                    }

                    for pre in pre_suffix_states {
                        let after_rem = if remove_suffix.is_empty() {
                            pre
                        } else {
                            emit_literal_chain(
                                &mut fst,
                                pre,
                                remove_suffix,
                                true,
                                suffix.is_empty().then_some(rule.id.as_str()),
                                suffix.is_empty().then_some(rule.gloss.as_str()),
                                if suffix.is_empty() {
                                    base_weight
                                } else {
                                    TropicalWeight::ONE
                                },
                            )
                        };
                        let fin = if suffix.is_empty() {
                            after_rem
                        } else {
                            emit_literal_chain(
                                &mut fst,
                                after_rem,
                                suffix,
                                false,
                                Some(&rule.id),
                                Some(&rule.gloss),
                                base_weight,
                            )
                        };
                        fst.finals.insert(fin, TropicalWeight::ONE);
                    }
                }
            }
            MorphRuleKind::Circumfix {
                prefix,
                suffix,
                stem_alternations,
            } => {
                if prefix.is_empty() || suffix.is_empty() {
                    return Err(UtError::Usage(
                        "Circumfix rule requires non-empty prefix and suffix.".into(),
                    ));
                }
                let after_pref = emit_literal_chain(
                    &mut fst,
                    0,
                    prefix,
                    false,
                    Some(&rule.id),
                    Some(&rule.gloss),
                    base_weight,
                );
                let stem_loop = emit_stem_loop(&mut fst, after_pref, 1);
                let suffix_starts_vowel = graphemes(suffix)
                    .first()
                    .is_some_and(|g| is_vowel_grapheme(g));
                let mut pre_suf = vec![stem_loop];
                for alt in stem_alternations {
                    if alt.edge == AffixEdge::Suffix
                        && (!alt.before_vowel_only || suffix_starts_vowel)
                    {
                        let s = fst.new_state();
                        fst.add_arc(FstTransition {
                            from: stem_loop,
                            to: s,
                            input: FstSymbol::Literal(alt.base_form.clone()),
                            output: FstSymbol::Literal(alt.surface_form.clone()),
                            weight: TropicalWeight::ONE,
                            rule_id: None,
                            gloss: None,
                        });
                        pre_suf.push(s);
                    }
                }
                for pre in pre_suf {
                    let fin = emit_literal_chain(
                        &mut fst,
                        pre,
                        suffix,
                        false,
                        None,
                        None,
                        TropicalWeight::ONE,
                    );
                    fst.finals.insert(fin, TropicalWeight::ONE);
                }
            }
            MorphRuleKind::Infix { infix, anchor } => {
                if infix.is_empty() {
                    return Err(UtError::Usage("Infix cannot be empty.".into()));
                }
                let mid = fst.new_state();
                fst.add_arc(FstTransition {
                    from: 0,
                    to: mid,
                    input: FstSymbol::InfixInsert {
                        infix: infix.clone(),
                        anchor: *anchor,
                    },
                    output: FstSymbol::InfixInsert {
                        infix: infix.clone(),
                        anchor: *anchor,
                    },
                    weight: base_weight,
                    rule_id: Some(rule.id.clone()),
                    gloss: Some(rule.gloss.clone()),
                });
                fst.finals.insert(mid, TropicalWeight::ONE);
            }
            MorphRuleKind::Reduplication { mode, separator } => {
                let fin = fst.new_state();
                fst.add_arc(FstTransition {
                    from: 0,
                    to: fin,
                    input: FstSymbol::RedupCopy {
                        mode: *mode,
                        separator: separator.clone(),
                    },
                    output: FstSymbol::RedupCopy {
                        mode: *mode,
                        separator: separator.clone(),
                    },
                    weight: base_weight,
                    rule_id: Some(rule.id.clone()),
                    gloss: Some(rule.gloss.clone()),
                });
                fst.finals.insert(fin, TropicalWeight::ONE);
            }
            MorphRuleKind::VowelHarmony {
                edge,
                classes,
                stem_alternations,
            } => {
                if classes.is_empty() {
                    return Err(UtError::Usage(
                        "VowelHarmony rule requires at least one harmonic class.".into(),
                    ));
                }
                if *edge == AffixEdge::Suffix {
                    // Build explicit harmonic automaton states:
                    // state 0: no harmonic vowel seen yet; states 1..=K: last vowel belonged to class i-1.
                    let class_states: Vec<usize> =
                        (0..classes.len()).map(|_| fst.new_state()).collect();
                    let mut all_stem_states = vec![0usize];
                    all_stem_states.extend_from_slice(&class_states);

                    for &s in &all_stem_states {
                        fst.add_arc(FstTransition {
                            from: s,
                            to: s,
                            input: FstSymbol::ConsonantIdentity,
                            output: FstSymbol::ConsonantIdentity,
                            weight: TropicalWeight::ONE,
                            rule_id: None,
                            gloss: None,
                        });
                        for (ci, hc) in classes.iter().enumerate() {
                            fst.add_arc(FstTransition {
                                from: s,
                                to: class_states[ci],
                                input: FstSymbol::HarmonyPass {
                                    class_label: hc.label.clone(),
                                    triggers: hc.triggers.clone(),
                                },
                                output: FstSymbol::HarmonyPass {
                                    class_label: hc.label.clone(),
                                    triggers: hc.triggers.clone(),
                                },
                                weight: TropicalWeight::ONE,
                                rule_id: None,
                                gloss: None,
                            });
                        }
                    }
                    for (ci, hc) in classes.iter().enumerate() {
                        let h_state = class_states[ci];
                        let affix_starts_vowel = graphemes(&hc.affix)
                            .first()
                            .is_some_and(|g| is_vowel_grapheme(g));
                        let mut pre_affix = vec![h_state];
                        for alt in stem_alternations {
                            if alt.edge == AffixEdge::Suffix
                                && (!alt.before_vowel_only || affix_starts_vowel)
                            {
                                let alt_s = fst.new_state();
                                fst.add_arc(FstTransition {
                                    from: h_state,
                                    to: alt_s,
                                    input: FstSymbol::Literal(alt.base_form.clone()),
                                    output: FstSymbol::Literal(alt.surface_form.clone()),
                                    weight: TropicalWeight::ONE,
                                    rule_id: None,
                                    gloss: None,
                                });
                                pre_affix.push(alt_s);
                            }
                        }
                        for pre in pre_affix {
                            let fin = emit_literal_chain(
                                &mut fst,
                                pre,
                                &hc.affix,
                                false,
                                Some(&rule.id),
                                Some(&rule.gloss),
                                base_weight,
                            );
                            fst.finals.insert(fin, TropicalWeight::ONE);
                        }
                    }
                } else {
                    // Prefix harmony: emit prefix first, then require first stem harmonic vowel to match.
                    for hc in classes {
                        let after_pref = emit_literal_chain(
                            &mut fst,
                            0,
                            &hc.affix,
                            false,
                            Some(&rule.id),
                            Some(&rule.gloss),
                            base_weight,
                        );
                        fst.add_arc(FstTransition {
                            from: after_pref,
                            to: after_pref,
                            input: FstSymbol::ConsonantIdentity,
                            output: FstSymbol::ConsonantIdentity,
                            weight: TropicalWeight::ONE,
                            rule_id: None,
                            gloss: None,
                        });
                        let fin = fst.new_state();
                        let affix_ends_vowel = graphemes(&hc.affix)
                            .last()
                            .is_some_and(|g| is_vowel_grapheme(g));
                        let mut post_pref = vec![after_pref];
                        for alt in stem_alternations {
                            if alt.edge == AffixEdge::Prefix
                                && (!alt.before_vowel_only || affix_ends_vowel)
                            {
                                let alt_s = fst.new_state();
                                fst.add_arc(FstTransition {
                                    from: after_pref,
                                    to: alt_s,
                                    input: FstSymbol::Literal(alt.base_form.clone()),
                                    output: FstSymbol::Literal(alt.surface_form.clone()),
                                    weight: TropicalWeight::ONE,
                                    rule_id: None,
                                    gloss: None,
                                });
                                post_pref.push(alt_s);
                            }
                        }
                        for entry_s in post_pref {
                            fst.add_arc(FstTransition {
                                from: entry_s,
                                to: fin,
                                input: FstSymbol::HarmonyPass {
                                    class_label: hc.label.clone(),
                                    triggers: hc.triggers.clone(),
                                },
                                output: FstSymbol::HarmonyPass {
                                    class_label: hc.label.clone(),
                                    triggers: hc.triggers.clone(),
                                },
                                weight: TropicalWeight::ONE,
                                rule_id: None,
                                gloss: None,
                            });
                        }
                        fst.add_arc(FstTransition {
                            from: fin,
                            to: fin,
                            input: FstSymbol::StemIdentity,
                            output: FstSymbol::StemIdentity,
                            weight: TropicalWeight::ONE,
                            rule_id: None,
                            gloss: None,
                        });
                        fst.finals.insert(fin, TropicalWeight::ONE);
                    }
                }
            }
            MorphRuleKind::Template {
                pattern,
                radical_count,
            } => {
                let (tokens, max_slot) = parse_template_tokens(pattern)?;
                let expected = radical_count.unwrap_or(max_slot);
                if expected < max_slot || expected > 4 {
                    return Err(UtError::Usage(
                        "Template radical_count must be between max slot and 4.".into(),
                    ));
                }
                let mut cur = 0usize;
                for (idx, tok) in tokens.iter().enumerate() {
                    let next = fst.new_state();
                    let (input, output) = match tok {
                        TemplateToken::Slot(slot) => {
                            (FstSymbol::RadicalSlot(*slot), FstSymbol::RadicalSlot(*slot))
                        }
                        TemplateToken::Literal(lit) => {
                            (FstSymbol::Epsilon, FstSymbol::Literal(lit.clone()))
                        }
                    };
                    fst.add_arc(FstTransition {
                        from: cur,
                        to: next,
                        input,
                        output,
                        weight: if idx == 0 {
                            base_weight
                        } else {
                            TropicalWeight::ONE
                        },
                        rule_id: (idx == 0).then(|| rule.id.clone()),
                        gloss: (idx == 0).then(|| rule.gloss.clone()),
                    });
                    cur = next;
                }
                fst.finals.insert(cur, TropicalWeight::ONE);
            }
        }
        Ok(fst)
    }

    /// Build the weighted union of multiple `MorphFst` transducers under a single shared start state.
    pub fn union(fsts: &[MorphFst]) -> Self {
        let mut out = Self::empty();
        for f in fsts {
            let offset = out.transitions.len();
            for _ in 0..f.transitions.len() {
                out.new_state();
            }
            out.add_arc(FstTransition {
                from: 0,
                to: offset + f.start,
                input: FstSymbol::Epsilon,
                output: FstSymbol::Epsilon,
                weight: TropicalWeight::ONE,
                rule_id: None,
                gloss: None,
            });
            for arcs in &f.transitions {
                for arc in arcs {
                    let mut shifted = arc.clone();
                    shifted.from += offset;
                    shifted.to += offset;
                    out.add_arc(shifted);
                }
            }
            for (&fin_state, &w) in &f.finals {
                out.finals.insert(offset + fin_state, w);
            }
            out.rules.extend(f.rules.iter().cloned());
        }
        out
    }

    /// Compile a slice of `MorphRule`s into a single unified `MorphFst`.
    pub fn compile_grammar(rules: &[MorphRule]) -> UtResult<Self> {
        let mut compiled = Vec::with_capacity(rules.len());
        for r in rules {
            compiled.push(Self::compile_rule(r)?);
        }
        Ok(Self::union(&compiled))
    }

    /// Epsilon-filtered WFST composition `inner ∘ outer` over literal, identity, and epsilon arcs.
    ///
    /// Given `inner: stem -> intermediate` and `outer: intermediate -> surface`,
    /// produces a single transducer mapping `stem -> surface` in one pass.
    pub fn compose(inner: &MorphFst, outer: &MorphFst) -> UtResult<Self> {
        // 3-filter epsilon states: 0 = default, 1 = waiting after inner output ε, 2 = waiting after outer input ε
        let mut out = Self::empty();
        let mut pair_to_state: BTreeMap<(usize, usize, u8), usize> = BTreeMap::new();
        let start_key = (inner.start, outer.start, 0u8);
        pair_to_state.insert(start_key, 0);
        let mut queue = vec![start_key];
        let mut q_idx = 0usize;

        while q_idx < queue.len() {
            let (q1, q2, filt) = queue[q_idx];
            let cur_state = pair_to_state[&(q1, q2, filt)];
            q_idx += 1;

            if let (Some(&w1), Some(&w2)) = (inner.finals.get(&q1), outer.finals.get(&q2)) {
                out.finals.insert(cur_state, w1.otimes(w2));
            }

            let mut push_target =
                |out: &mut Self, next_key: (usize, usize, u8)| -> UtResult<usize> {
                    if let Some(&id) = pair_to_state.get(&next_key) {
                        return Ok(id);
                    }
                    if pair_to_state.len() >= MAX_COMPOSE_STATES {
                        return Err(UtError::Usage(
                            "WFST composition exceeded state bound.".into(),
                        ));
                    }
                    let id = out.new_state();
                    pair_to_state.insert(next_key, id);
                    queue.push(next_key);
                    Ok(id)
                };

            let arcs1 = &inner.transitions[q1];
            let arcs2 = &outer.transitions[q2];

            // 1. Inner produces Epsilon on output tape (filt == 0 or 1)
            if filt != 2 {
                for a1 in arcs1 {
                    if a1.output == FstSymbol::Epsilon {
                        let next_key = (a1.to, q2, 1);
                        let to_state = push_target(&mut out, next_key)?;
                        out.add_arc(FstTransition {
                            from: cur_state,
                            to: to_state,
                            input: a1.input.clone(),
                            output: FstSymbol::Epsilon,
                            weight: a1.weight,
                            rule_id: a1.rule_id.clone(),
                            gloss: a1.gloss.clone(),
                        });
                    }
                }
            }

            // 2. Outer consumes Epsilon on input tape (filt == 0 or 2)
            if filt != 1 {
                for a2 in arcs2 {
                    if a2.input == FstSymbol::Epsilon {
                        let next_key = (q1, a2.to, 2);
                        let to_state = push_target(&mut out, next_key)?;
                        out.add_arc(FstTransition {
                            from: cur_state,
                            to: to_state,
                            input: FstSymbol::Epsilon,
                            output: a2.output.clone(),
                            weight: a2.weight,
                            rule_id: a2.rule_id.clone(),
                            gloss: a2.gloss.clone(),
                        });
                    }
                }
            }

            // 3. Synchronous matching arcs (inner.output aligns with outer.input)
            for a1 in arcs1 {
                if a1.output == FstSymbol::Epsilon {
                    continue;
                }
                for a2 in arcs2 {
                    if a2.input == FstSymbol::Epsilon {
                        continue;
                    }
                    let aligned = match (&a1.output, &a2.input) {
                        (FstSymbol::Literal(l1), FstSymbol::Literal(l2)) if l1 == l2 => {
                            Some((a1.input.clone(), a2.output.clone()))
                        }
                        (FstSymbol::Literal(l1), FstSymbol::StemIdentity) => {
                            let out_sym = if a2.output == FstSymbol::StemIdentity {
                                FstSymbol::Literal(l1.clone())
                            } else {
                                a2.output.clone()
                            };
                            Some((a1.input.clone(), out_sym))
                        }
                        (FstSymbol::StemIdentity, FstSymbol::Literal(l2)) => {
                            let in_sym = if a1.input == FstSymbol::StemIdentity {
                                FstSymbol::Literal(l2.clone())
                            } else {
                                a1.input.clone()
                            };
                            Some((in_sym, a2.output.clone()))
                        }
                        (FstSymbol::StemIdentity, FstSymbol::StemIdentity) => {
                            Some((a1.input.clone(), a2.output.clone()))
                        }
                        (
                            FstSymbol::HarmonyPass {
                                class_label: c1,
                                triggers: t1,
                            },
                            FstSymbol::HarmonyPass {
                                class_label: c2, ..
                            },
                        ) if c1 == c2 => Some((
                            FstSymbol::HarmonyPass {
                                class_label: c1.clone(),
                                triggers: t1.clone(),
                            },
                            a2.output.clone(),
                        )),
                        (
                            FstSymbol::StemIdentity,
                            FstSymbol::HarmonyPass {
                                class_label,
                                triggers,
                            },
                        ) => Some((
                            FstSymbol::HarmonyPass {
                                class_label: class_label.clone(),
                                triggers: triggers.clone(),
                            },
                            a2.output.clone(),
                        )),
                        (FstSymbol::ConsonantIdentity, FstSymbol::StemIdentity)
                        | (FstSymbol::StemIdentity, FstSymbol::ConsonantIdentity) => {
                            Some((FstSymbol::ConsonantIdentity, FstSymbol::ConsonantIdentity))
                        }
                        _ => None,
                    };
                    if let Some((in_sym, out_sym)) = aligned {
                        let next_key = (a1.to, a2.to, 0);
                        let to_state = push_target(&mut out, next_key)?;
                        let combined_rule = match (&a1.rule_id, &a2.rule_id) {
                            (Some(r1), Some(r2)) => Some(format!("{r1}+{r2}")),
                            (Some(r1), None) => Some(r1.clone()),
                            (None, Some(r2)) => Some(r2.clone()),
                            (None, None) => None,
                        };
                        let combined_gloss = match (&a1.gloss, &a2.gloss) {
                            (Some(g1), Some(g2)) => Some(format!("{g1}.{g2}")),
                            (Some(g1), None) => Some(g1.clone()),
                            (None, Some(g2)) => Some(g2.clone()),
                            (None, None) => None,
                        };
                        out.add_arc(FstTransition {
                            from: cur_state,
                            to: to_state,
                            input: in_sym,
                            output: out_sym,
                            weight: a1.weight.otimes(a2.weight),
                            rule_id: combined_rule,
                            gloss: combined_gloss,
                        });
                    }
                }
            }
        }
        out.rules.extend(inner.rules.iter().cloned());
        out.rules.extend(outer.rules.iter().cloned());
        Ok(out)
    }

    /// Transduce a stem or root forward into weighted surface forms using the compiled FST.
    pub fn synthesize(&self, stem_or_root: &str) -> Vec<MorphSurface> {
        let mut results: BTreeMap<(String, Vec<String>), MorphSurface> = BTreeMap::new();
        let trimmed = stem_or_root.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        let stem_gs = graphemes(trimmed);
        if stem_gs.len() > MAX_SURFACE_GRAPHEMES {
            return Vec::new();
        }
        let radicals = parse_root_radicals(trimmed);

        #[derive(Clone)]
        struct Frame {
            state: usize,
            pos: usize,
            out: String,
            weight: TropicalWeight,
            rules: Vec<String>,
            glosses: Vec<String>,
            eps_steps: usize,
        }

        let mut stack = vec![Frame {
            state: self.start,
            pos: 0,
            out: String::new(),
            weight: TropicalWeight::ONE,
            rules: Vec::new(),
            glosses: Vec::new(),
            eps_steps: 0,
        }];
        let mut expansions = 0usize;

        while let Some(fr) = stack.pop() {
            expansions += 1;
            if expansions > 16_384 {
                break;
            }
            if fr.pos == stem_gs.len()
                && let Some(&fw) = self.finals.get(&fr.state)
            {
                let total = fr.weight.otimes(fw);
                if !total.is_zero() && !fr.out.is_empty() {
                    let key = (fr.out.clone(), fr.rules.clone());
                    let candidate = MorphSurface {
                        stem_or_root: trimmed.to_owned(),
                        surface: fr.out.clone(),
                        applied_rules: fr.rules.clone(),
                        glosses: fr.glosses.clone(),
                        weight: total.0,
                    };
                    results
                        .entry(key)
                        .and_modify(|e| {
                            if candidate.weight < e.weight {
                                *e = candidate.clone();
                            }
                        })
                        .or_insert(candidate);
                }
            }

            for arc in &self.transitions[fr.state] {
                let next_eps = if arc.input == FstSymbol::Epsilon {
                    fr.eps_steps + 1
                } else {
                    0
                };
                if next_eps > 32 {
                    continue;
                }
                let mut next_rules = fr.rules.clone();
                if let Some(r) = &arc.rule_id
                    && !next_rules.contains(r)
                {
                    next_rules.push(r.clone());
                }
                let mut next_glosses = fr.glosses.clone();
                if let Some(g) = &arc.gloss
                    && !next_glosses.contains(g)
                {
                    next_glosses.push(g.clone());
                }

                match (&arc.input, &arc.output) {
                    (FstSymbol::InfixInsert { infix, anchor }, _) => {
                        if fr.pos == 0 {
                            let surface = apply_infix(&stem_gs, infix, *anchor);
                            stack.push(Frame {
                                state: arc.to,
                                pos: stem_gs.len(),
                                out: surface,
                                weight: fr.weight.otimes(arc.weight),
                                rules: next_rules,
                                glosses: next_glosses,
                                eps_steps: 0,
                            });
                        }
                    }
                    (FstSymbol::RedupCopy { mode, separator }, _) => {
                        if fr.pos == 0
                            && let Some(surface) = apply_reduplication(&stem_gs, *mode, separator)
                        {
                            stack.push(Frame {
                                state: arc.to,
                                pos: stem_gs.len(),
                                out: surface,
                                weight: fr.weight.otimes(arc.weight),
                                rules: next_rules,
                                glosses: next_glosses,
                                eps_steps: 0,
                            });
                        }
                    }
                    (FstSymbol::RadicalSlot(_), FstSymbol::RadicalSlot(_)) => {
                        // Template synthesis runs via slot-aligned `synthesize_template` below.
                    }
                    (FstSymbol::Epsilon, FstSymbol::Literal(lit)) => {
                        let mut out = fr.out.clone();
                        out.push_str(lit);
                        stack.push(Frame {
                            state: arc.to,
                            pos: fr.pos,
                            out,
                            weight: fr.weight.otimes(arc.weight),
                            rules: next_rules,
                            glosses: next_glosses,
                            eps_steps: next_eps,
                        });
                    }
                    (FstSymbol::Epsilon, FstSymbol::Epsilon) => {
                        stack.push(Frame {
                            state: arc.to,
                            pos: fr.pos,
                            out: fr.out.clone(),
                            weight: fr.weight.otimes(arc.weight),
                            rules: next_rules,
                            glosses: next_glosses,
                            eps_steps: next_eps,
                        });
                    }
                    (FstSymbol::Literal(in_lit), FstSymbol::Literal(out_lit)) => {
                        if let Some(cur_g) = stem_gs.get(fr.pos)
                            && *cur_g == in_lit
                        {
                            let mut out = fr.out.clone();
                            out.push_str(out_lit);
                            stack.push(Frame {
                                state: arc.to,
                                pos: fr.pos + 1,
                                out,
                                weight: fr.weight.otimes(arc.weight),
                                rules: next_rules,
                                glosses: next_glosses,
                                eps_steps: 0,
                            });
                        }
                    }
                    (FstSymbol::Literal(in_lit), FstSymbol::Epsilon) => {
                        if let Some(cur_g) = stem_gs.get(fr.pos)
                            && *cur_g == in_lit
                        {
                            stack.push(Frame {
                                state: arc.to,
                                pos: fr.pos + 1,
                                out: fr.out.clone(),
                                weight: fr.weight.otimes(arc.weight),
                                rules: next_rules,
                                glosses: next_glosses,
                                eps_steps: 0,
                            });
                        }
                    }
                    (FstSymbol::StemIdentity, FstSymbol::StemIdentity) => {
                        if let Some(cur_g) = stem_gs.get(fr.pos) {
                            let mut out = fr.out.clone();
                            out.push_str(cur_g);
                            stack.push(Frame {
                                state: arc.to,
                                pos: fr.pos + 1,
                                out,
                                weight: fr.weight.otimes(arc.weight),
                                rules: next_rules,
                                glosses: next_glosses,
                                eps_steps: 0,
                            });
                        }
                    }
                    (FstSymbol::StemIdentity, FstSymbol::Literal(out_lit)) => {
                        if fr.pos < stem_gs.len() {
                            let mut out = fr.out.clone();
                            out.push_str(out_lit);
                            stack.push(Frame {
                                state: arc.to,
                                pos: fr.pos + 1,
                                out,
                                weight: fr.weight.otimes(arc.weight),
                                rules: next_rules,
                                glosses: next_glosses,
                                eps_steps: 0,
                            });
                        }
                    }
                    (FstSymbol::ConsonantIdentity, FstSymbol::ConsonantIdentity) => {
                        if let Some(cur_g) = stem_gs.get(fr.pos)
                            && !is_vowel_grapheme(cur_g)
                        {
                            let mut out = fr.out.clone();
                            out.push_str(cur_g);
                            stack.push(Frame {
                                state: arc.to,
                                pos: fr.pos + 1,
                                out,
                                weight: fr.weight.otimes(arc.weight),
                                rules: next_rules,
                                glosses: next_glosses,
                                eps_steps: 0,
                            });
                        }
                    }
                    (FstSymbol::HarmonyPass { triggers, .. }, FstSymbol::HarmonyPass { .. }) => {
                        if let Some(cur_g) = stem_gs.get(fr.pos)
                            && triggers.iter().any(|t| t == cur_g)
                        {
                            let mut out = fr.out.clone();
                            out.push_str(cur_g);
                            stack.push(Frame {
                                state: arc.to,
                                pos: fr.pos + 1,
                                out,
                                weight: fr.weight.otimes(arc.weight),
                                rules: next_rules,
                                glosses: next_glosses,
                                eps_steps: 0,
                            });
                        }
                    }
                    _ => {}
                }
            }
        }

        // Also run exact slot-aligned template synthesis for templatic rules in the FST.
        for rule in &self.rules {
            if let MorphRuleKind::Template {
                pattern,
                radical_count,
            } = &rule.spec
                && let Some(surface) = synthesize_template(&radicals, pattern, *radical_count)
            {
                let key = (surface.clone(), vec![rule.id.clone()]);
                let candidate = MorphSurface {
                    stem_or_root: format_root_radicals(&radicals),
                    surface,
                    applied_rules: vec![rule.id.clone()],
                    glosses: vec![rule.gloss.clone()],
                    weight: TropicalWeight::new(rule.weight).0,
                };
                results
                    .entry(key)
                    .and_modify(|e| {
                        if candidate.weight < e.weight {
                            *e = candidate.clone();
                        }
                    })
                    .or_insert(candidate);
            }
        }

        let mut out: Vec<MorphSurface> = results.into_values().collect();
        out.sort_by(|a, b| {
            a.weight
                .total_cmp(&b.weight)
                .then_with(|| a.surface.cmp(&b.surface))
                .then_with(|| a.applied_rules.cmp(&b.applied_rules))
        });
        out.truncate(MAX_ANALYSIS_RESULTS);
        out
    }

    /// Parse a surface form backwards through the compiled WFST to recover stems/roots & glosses.
    pub fn analyze(&self, surface: &str) -> Vec<MorphAnalysis> {
        let mut results: BTreeMap<(String, Vec<String>), MorphAnalysis> = BTreeMap::new();
        let trimmed = surface.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        let surf_gs = graphemes(trimmed);
        if surf_gs.len() > MAX_SURFACE_GRAPHEMES {
            return Vec::new();
        }

        #[derive(Clone)]
        struct Frame {
            state: usize,
            pos: usize,
            stem: String,
            weight: TropicalWeight,
            rules: Vec<String>,
            glosses: Vec<String>,
            eps_steps: usize,
        }

        let mut stack = vec![Frame {
            state: self.start,
            pos: 0,
            stem: String::new(),
            weight: TropicalWeight::ONE,
            rules: Vec::new(),
            glosses: Vec::new(),
            eps_steps: 0,
        }];
        let mut expansions = 0usize;

        while let Some(fr) = stack.pop() {
            expansions += 1;
            if expansions > 16_384 {
                break;
            }
            if fr.pos == surf_gs.len()
                && let Some(&fw) = self.finals.get(&fr.state)
            {
                let total = fr.weight.otimes(fw);
                if !total.is_zero() && !fr.stem.is_empty() {
                    let key = (fr.stem.clone(), fr.rules.clone());
                    let candidate = MorphAnalysis {
                        surface: trimmed.to_owned(),
                        stem_or_root: fr.stem.clone(),
                        radicals: Vec::new(),
                        applied_rules: fr.rules.clone(),
                        glosses: fr.glosses.clone(),
                        weight: total.0,
                    };
                    results
                        .entry(key)
                        .and_modify(|e| {
                            if candidate.weight < e.weight {
                                *e = candidate.clone();
                            }
                        })
                        .or_insert(candidate);
                }
            }

            for arc in &self.transitions[fr.state] {
                let next_eps = if arc.output == FstSymbol::Epsilon {
                    fr.eps_steps + 1
                } else {
                    0
                };
                if next_eps > 32 {
                    continue;
                }
                let mut next_rules = fr.rules.clone();
                if let Some(r) = &arc.rule_id
                    && !next_rules.contains(r)
                {
                    next_rules.push(r.clone());
                }
                let mut next_glosses = fr.glosses.clone();
                if let Some(g) = &arc.gloss
                    && !next_glosses.contains(g)
                {
                    next_glosses.push(g.clone());
                }

                match (&arc.input, &arc.output) {
                    (FstSymbol::InfixInsert { infix, anchor }, _) => {
                        if fr.pos == 0
                            && let Some(stem) = invert_infix(&surf_gs, infix, *anchor)
                        {
                            stack.push(Frame {
                                state: arc.to,
                                pos: surf_gs.len(),
                                stem,
                                weight: fr.weight.otimes(arc.weight),
                                rules: next_rules,
                                glosses: next_glosses,
                                eps_steps: 0,
                            });
                        }
                    }
                    (FstSymbol::RedupCopy { mode, separator }, _) => {
                        if fr.pos == 0
                            && let Some(stem) = invert_reduplication(&surf_gs, *mode, separator)
                        {
                            stack.push(Frame {
                                state: arc.to,
                                pos: surf_gs.len(),
                                stem,
                                weight: fr.weight.otimes(arc.weight),
                                rules: next_rules,
                                glosses: next_glosses,
                                eps_steps: 0,
                            });
                        }
                    }
                    (FstSymbol::Epsilon, FstSymbol::Literal(out_lit)) => {
                        if let Some(cur_g) = surf_gs.get(fr.pos)
                            && *cur_g == out_lit
                        {
                            stack.push(Frame {
                                state: arc.to,
                                pos: fr.pos + 1,
                                stem: fr.stem.clone(),
                                weight: fr.weight.otimes(arc.weight),
                                rules: next_rules,
                                glosses: next_glosses,
                                eps_steps: 0,
                            });
                        }
                    }
                    (FstSymbol::Literal(in_lit), FstSymbol::Epsilon) => {
                        let mut stem = fr.stem.clone();
                        stem.push_str(in_lit);
                        stack.push(Frame {
                            state: arc.to,
                            pos: fr.pos,
                            stem,
                            weight: fr.weight.otimes(arc.weight),
                            rules: next_rules,
                            glosses: next_glosses,
                            eps_steps: next_eps,
                        });
                    }
                    (FstSymbol::Epsilon, FstSymbol::Epsilon) => {
                        stack.push(Frame {
                            state: arc.to,
                            pos: fr.pos,
                            stem: fr.stem.clone(),
                            weight: fr.weight.otimes(arc.weight),
                            rules: next_rules,
                            glosses: next_glosses,
                            eps_steps: next_eps,
                        });
                    }
                    (FstSymbol::Literal(in_lit), FstSymbol::Literal(out_lit)) => {
                        if let Some(cur_g) = surf_gs.get(fr.pos)
                            && *cur_g == out_lit
                        {
                            let mut stem = fr.stem.clone();
                            stem.push_str(in_lit);
                            stack.push(Frame {
                                state: arc.to,
                                pos: fr.pos + 1,
                                stem,
                                weight: fr.weight.otimes(arc.weight),
                                rules: next_rules,
                                glosses: next_glosses,
                                eps_steps: 0,
                            });
                        }
                    }
                    (FstSymbol::StemIdentity, FstSymbol::StemIdentity) => {
                        if let Some(cur_g) = surf_gs.get(fr.pos) {
                            let mut stem = fr.stem.clone();
                            stem.push_str(cur_g);
                            stack.push(Frame {
                                state: arc.to,
                                pos: fr.pos + 1,
                                stem,
                                weight: fr.weight.otimes(arc.weight),
                                rules: next_rules,
                                glosses: next_glosses,
                                eps_steps: 0,
                            });
                        }
                    }
                    (FstSymbol::ConsonantIdentity, FstSymbol::ConsonantIdentity) => {
                        if let Some(cur_g) = surf_gs.get(fr.pos)
                            && !is_vowel_grapheme(cur_g)
                        {
                            let mut stem = fr.stem.clone();
                            stem.push_str(cur_g);
                            stack.push(Frame {
                                state: arc.to,
                                pos: fr.pos + 1,
                                stem,
                                weight: fr.weight.otimes(arc.weight),
                                rules: next_rules,
                                glosses: next_glosses,
                                eps_steps: 0,
                            });
                        }
                    }
                    (FstSymbol::HarmonyPass { triggers, .. }, FstSymbol::HarmonyPass { .. }) => {
                        if let Some(cur_g) = surf_gs.get(fr.pos)
                            && triggers.iter().any(|t| t == cur_g)
                        {
                            let mut stem = fr.stem.clone();
                            stem.push_str(cur_g);
                            stack.push(Frame {
                                state: arc.to,
                                pos: fr.pos + 1,
                                stem,
                                weight: fr.weight.otimes(arc.weight),
                                rules: next_rules,
                                glosses: next_glosses,
                                eps_steps: 0,
                            });
                        }
                    }
                    _ => {}
                }
            }
        }

        // Exact slot-aligned template analysis with radical unification check.
        for rule in &self.rules {
            if let MorphRuleKind::Template {
                pattern,
                radical_count,
            } = &rule.spec
                && let Some(radicals) = analyze_template(&surf_gs, pattern, *radical_count)
            {
                let root_str = format_root_radicals(&radicals);
                let key = (root_str.clone(), vec![rule.id.clone()]);
                let candidate = MorphAnalysis {
                    surface: trimmed.to_owned(),
                    stem_or_root: root_str,
                    radicals,
                    applied_rules: vec![rule.id.clone()],
                    glosses: vec![rule.gloss.clone()],
                    weight: TropicalWeight::new(rule.weight).0,
                };
                results
                    .entry(key)
                    .and_modify(|e| {
                        if candidate.weight < e.weight {
                            *e = candidate.clone();
                        }
                    })
                    .or_insert(candidate);
            }
        }

        let mut out: Vec<MorphAnalysis> = results.into_values().collect();
        out.sort_by(|a, b| {
            a.weight
                .total_cmp(&b.weight)
                .then_with(|| a.stem_or_root.len().cmp(&b.stem_or_root.len()))
                .then_with(|| a.stem_or_root.cmp(&b.stem_or_root))
                .then_with(|| a.applied_rules.cmp(&b.applied_rules))
        });
        out.truncate(MAX_ANALYSIS_RESULTS);
        out
    }
}

fn onset_end(gs: &[&str]) -> usize {
    let mut i = 0usize;
    while i < gs.len() && is_consonant_grapheme(gs[i]) {
        i += 1;
    }
    i
}

fn infix_offset_for_stem(stem_gs: &[&str], anchor: InfixAnchor) -> usize {
    match anchor {
        InfixAnchor::AfterInitialOnset => onset_end(stem_gs).min(stem_gs.len()),
        InfixAnchor::AfterFirstConsonant => {
            if stem_gs.first().is_some_and(|g| is_consonant_grapheme(g)) {
                1
            } else {
                0
            }
        }
        InfixAnchor::AfterFirstVowel => {
            let mut i = 0usize;
            while i < stem_gs.len() && !is_vowel_grapheme(stem_gs[i]) {
                i += 1;
            }
            if i < stem_gs.len() {
                i + 1
            } else {
                stem_gs.len()
            }
        }
        InfixAnchor::AtGraphemeOffset(k) => k.min(stem_gs.len()),
    }
}

fn apply_infix(stem_gs: &[&str], infix: &str, anchor: InfixAnchor) -> String {
    let pos = infix_offset_for_stem(stem_gs, anchor);
    let mut out = String::new();
    for g in &stem_gs[..pos] {
        out.push_str(g);
    }
    out.push_str(infix);
    for g in &stem_gs[pos..] {
        out.push_str(g);
    }
    out
}

fn invert_infix(surf_gs: &[&str], infix: &str, anchor: InfixAnchor) -> Option<String> {
    let infix_gs = graphemes(infix);
    if infix_gs.is_empty() || surf_gs.len() <= infix_gs.len() {
        return None;
    }
    for pos in 0..=(surf_gs.len() - infix_gs.len()) {
        if &surf_gs[pos..pos + infix_gs.len()] != infix_gs.as_slice() {
            continue;
        }
        let mut stem_parts: Vec<&str> = Vec::with_capacity(surf_gs.len() - infix_gs.len());
        stem_parts.extend_from_slice(&surf_gs[..pos]);
        stem_parts.extend_from_slice(&surf_gs[pos + infix_gs.len()..]);
        if stem_parts.is_empty() {
            continue;
        }
        // Verify exact forward-anchor consistency so spurious infix matches are rejected.
        if infix_offset_for_stem(&stem_parts, anchor) == pos {
            return Some(stem_parts.concat());
        }
    }
    None
}

fn cv_prefix_len(stem_gs: &[&str]) -> Option<usize> {
    if stem_gs.is_empty() {
        return None;
    }
    let onset = onset_end(stem_gs);
    if onset < stem_gs.len() && is_vowel_grapheme(stem_gs[onset]) {
        Some(onset + 1)
    } else if is_vowel_grapheme(stem_gs[0]) {
        Some(1)
    } else {
        None
    }
}

fn cvc_prefix_len(stem_gs: &[&str]) -> Option<usize> {
    let cv = cv_prefix_len(stem_gs)?;
    if cv < stem_gs.len() && is_consonant_grapheme(stem_gs[cv]) {
        Some(cv + 1)
    } else {
        Some(cv)
    }
}

fn apply_reduplication(
    stem_gs: &[&str],
    mode: ReduplicationMode,
    separator: &str,
) -> Option<String> {
    if stem_gs.is_empty() {
        return None;
    }
    let copy_len = match mode {
        ReduplicationMode::Full => stem_gs.len(),
        ReduplicationMode::PartialCv => cv_prefix_len(stem_gs)?,
        ReduplicationMode::PartialCvc => cvc_prefix_len(stem_gs)?,
        ReduplicationMode::PrefixGraphemes(n) => {
            if n == 0 || stem_gs.len() < n {
                return None;
            }
            n
        }
    };
    let mut out = String::new();
    for g in &stem_gs[..copy_len] {
        out.push_str(g);
    }
    out.push_str(separator);
    for g in stem_gs {
        out.push_str(g);
    }
    Some(out)
}

fn invert_reduplication(
    surf_gs: &[&str],
    mode: ReduplicationMode,
    separator: &str,
) -> Option<String> {
    let sep_gs = graphemes(separator);
    match mode {
        ReduplicationMode::Full => {
            let rem = surf_gs.len().checked_sub(sep_gs.len())?;
            if rem == 0 || !rem.is_multiple_of(2) {
                return None;
            }
            let half = rem / 2;
            let left = &surf_gs[..half];
            let sep = &surf_gs[half..half + sep_gs.len()];
            let right = &surf_gs[half + sep_gs.len()..];
            if sep == sep_gs.as_slice() && left == right {
                Some(right.concat())
            } else {
                None
            }
        }
        ReduplicationMode::PartialCv
        | ReduplicationMode::PartialCvc
        | ReduplicationMode::PrefixGraphemes(_) => {
            for copy_len in 1..surf_gs.len() {
                if copy_len + sep_gs.len() >= surf_gs.len() {
                    break;
                }
                let copy = &surf_gs[..copy_len];
                let sep = &surf_gs[copy_len..copy_len + sep_gs.len()];
                let stem = &surf_gs[copy_len + sep_gs.len()..];
                if sep != sep_gs.as_slice() {
                    continue;
                }
                let expected_len = match mode {
                    ReduplicationMode::PartialCv => cv_prefix_len(stem),
                    ReduplicationMode::PartialCvc => cvc_prefix_len(stem),
                    ReduplicationMode::PrefixGraphemes(n) => (stem.len() >= n).then_some(n),
                    ReduplicationMode::Full => None,
                };
                if expected_len == Some(copy_len) && stem.starts_with(copy) {
                    return Some(stem.concat());
                }
            }
            None
        }
    }
}

fn synthesize_template(
    radicals: &[String],
    pattern: &str,
    radical_count: Option<usize>,
) -> Option<String> {
    let (tokens, max_slot) = parse_template_tokens(pattern).ok()?;
    let expected = radical_count.unwrap_or(max_slot);
    if radicals.len() != expected || radicals.iter().any(|r| r.is_empty()) {
        return None;
    }
    let mut out = String::new();
    for tok in tokens {
        match tok {
            TemplateToken::Slot(slot) => out.push_str(&radicals[slot - 1]),
            TemplateToken::Literal(lit) => out.push_str(&lit),
        }
    }
    Some(out)
}

fn analyze_template(
    surf_gs: &[&str],
    pattern: &str,
    radical_count: Option<usize>,
) -> Option<Vec<String>> {
    let (tokens, max_slot) = parse_template_tokens(pattern).ok()?;
    let expected = radical_count.unwrap_or(max_slot);
    if surf_gs.len() != tokens.len() {
        return None;
    }
    let mut slots: Vec<Option<String>> = vec![None; expected];
    for (tok, &sg) in tokens.iter().zip(surf_gs.iter()) {
        match tok {
            TemplateToken::Literal(lit) => {
                if sg != lit {
                    return None;
                }
            }
            TemplateToken::Slot(slot) => {
                if !is_consonant_grapheme(sg) {
                    return None;
                }
                let entry = &mut slots[slot - 1];
                match entry {
                    Some(prev) if prev != sg => return None, // Enforce geminate / repeated-slot unification!
                    Some(_) => {}
                    None => *entry = Some(sg.to_owned()),
                }
            }
        }
    }
    slots.into_iter().collect()
}

/// Multi-rule morphological analyzer & synthesizer supporting cascaded agglutination
/// and paradigm-violation diagnostics (e.g. vowel-harmony mismatches).
#[derive(Debug, Clone)]
pub struct MorphAnalyzer {
    pub rules: Vec<MorphRule>,
    pub compiled_fst: MorphFst,
    rule_fsts: Vec<MorphFst>,
}

impl MorphAnalyzer {
    pub fn compile(rules: &[MorphRule]) -> UtResult<Self> {
        let mut rule_fsts = Vec::with_capacity(rules.len());
        for r in rules {
            rule_fsts.push(MorphFst::compile_rule(r)?);
        }
        let compiled_fst = MorphFst::union(&rule_fsts);
        Ok(Self {
            rules: rules.to_vec(),
            compiled_fst,
            rule_fsts,
        })
    }

    pub fn synthesize(&self, stem_or_root: &str) -> Vec<MorphSurface> {
        self.compiled_fst.synthesize(stem_or_root)
    }

    pub fn analyze(&self, surface: &str) -> Vec<MorphAnalysis> {
        self.compiled_fst.analyze(surface)
    }

    /// Analyze stacked/agglutinative forms up to `max_depth` morphological layers.
    pub fn analyze_cascade(&self, surface: &str, max_depth: usize) -> Vec<MorphAnalysis> {
        let depth_cap = max_depth.clamp(1, 6);
        let mut out: BTreeMap<(String, Vec<String>), MorphAnalysis> = BTreeMap::new();
        let trimmed = surface.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }

        #[derive(Clone)]
        struct Node {
            current: String,
            rules: Vec<String>,
            glosses: Vec<String>,
            radicals: Vec<String>,
            weight: f64,
            depth: usize,
        }

        let mut stack = vec![Node {
            current: trimmed.to_owned(),
            rules: Vec::new(),
            glosses: Vec::new(),
            radicals: Vec::new(),
            weight: 0.0,
            depth: 0,
        }];
        let mut visited: BTreeSet<(String, usize)> = BTreeSet::new();

        while let Some(node) = stack.pop() {
            if node.depth >= depth_cap {
                continue;
            }
            for step in self.compiled_fst.analyze(&node.current) {
                if step.stem_or_root == node.current {
                    continue;
                }
                let mut next_rules = node.rules.clone();
                next_rules.extend(step.applied_rules.iter().cloned());
                let mut next_glosses = node.glosses.clone();
                next_glosses.extend(step.glosses.iter().cloned());
                let next_weight = node.weight + step.weight;
                let candidate = MorphAnalysis {
                    surface: trimmed.to_owned(),
                    stem_or_root: step.stem_or_root.clone(),
                    radicals: if step.radicals.is_empty() {
                        node.radicals.clone()
                    } else {
                        step.radicals.clone()
                    },
                    applied_rules: next_rules.clone(),
                    glosses: next_glosses.clone(),
                    weight: next_weight,
                };
                let key = (
                    candidate.stem_or_root.clone(),
                    candidate.applied_rules.clone(),
                );
                out.entry(key)
                    .and_modify(|e| {
                        if candidate.weight < e.weight {
                            *e = candidate.clone();
                        }
                    })
                    .or_insert(candidate);

                if step.radicals.is_empty()
                    && visited.insert((step.stem_or_root.clone(), node.depth + 1))
                {
                    stack.push(Node {
                        current: step.stem_or_root,
                        rules: next_rules,
                        glosses: next_glosses,
                        radicals: step.radicals,
                        weight: next_weight,
                        depth: node.depth + 1,
                    });
                }
            }
        }

        let mut list: Vec<MorphAnalysis> = out.into_values().collect();
        list.sort_by(|a, b| {
            a.weight
                .total_cmp(&b.weight)
                .then_with(|| a.stem_or_root.len().cmp(&b.stem_or_root.len()))
                .then_with(|| a.stem_or_root.cmp(&b.stem_or_root))
        });
        list.truncate(MAX_ANALYSIS_RESULTS);
        list
    }

    /// Detect explicit morphophonological mismatches against known lexicon stems
    /// (e.g. a front-vowel stem paired with a back-vowel harmony suffix like Turkish `*evlar`).
    pub fn diagnose_paradigm_violations(
        &self,
        surface: &str,
        known_stems: &BTreeSet<String>,
    ) -> Vec<ParadigmViolation> {
        let mut violations = Vec::new();
        let trimmed = surface.trim();
        if trimmed.is_empty() || !self.analyze(trimmed).is_empty() {
            return violations;
        }
        let surf_gs = graphemes(trimmed);
        for rule in &self.rules {
            if let MorphRuleKind::VowelHarmony {
                edge,
                classes,
                stem_alternations,
            } = &rule.spec
            {
                for hc in classes {
                    let aff_gs = graphemes(&hc.affix);
                    if aff_gs.is_empty() || surf_gs.len() <= aff_gs.len() {
                        continue;
                    }
                    let candidate_stem = match edge {
                        AffixEdge::Suffix if surf_gs.ends_with(&aff_gs) => {
                            surf_gs[..surf_gs.len() - aff_gs.len()].concat()
                        }
                        AffixEdge::Prefix if surf_gs.starts_with(&aff_gs) => {
                            surf_gs[aff_gs.len()..].concat()
                        }
                        _ => continue,
                    };
                    let mut stem_candidates = vec![candidate_stem.clone()];
                    for alt in stem_alternations {
                        if alt.edge == AffixEdge::Suffix
                            && let Some(stripped) = candidate_stem.strip_suffix(&alt.surface_form)
                        {
                            stem_candidates.push(format!("{stripped}{}", alt.base_form));
                        }
                    }
                    for stem in stem_candidates {
                        if !known_stems.contains(&stem) {
                            continue;
                        }
                        let trig_opt: Option<String> = match edge {
                            AffixEdge::Suffix => graphemes(&stem)
                                .into_iter()
                                .rev()
                                .find(|g| classes.iter().any(|c| c.triggers.iter().any(|t| t == g)))
                                .map(str::to_owned),
                            AffixEdge::Prefix => graphemes(&stem)
                                .into_iter()
                                .find(|g| classes.iter().any(|c| c.triggers.iter().any(|t| t == g)))
                                .map(str::to_owned),
                        };
                        if let Some(trig) = trig_opt
                            && !hc.triggers.iter().any(|t| t == &trig)
                        {
                            let expected = classes
                                .iter()
                                .find(|c| c.triggers.iter().any(|t| t == &trig))
                                .map(|c| c.affix.as_str())
                                .unwrap_or("?");
                            violations.push(ParadigmViolation {
                                surface: trimmed.to_owned(),
                                candidate_stem: stem,
                                rule_id: rule.id.clone(),
                                reason: format!(
                                    "vowel harmony mismatch: stem vowel '{trig}' requires '{expected}', found '{}'",
                                    hc.affix
                                ),
                            });
                        }
                    }
                }
            }
        }
        violations
    }

    pub fn stats(&self) -> FstStats {
        let mut stats = self.compiled_fst.stats();
        stats.compiled_rule_count = self.rule_fsts.len();
        stats
    }
}

// ============================================================================
// Pure-Rust Unsupervised Minimum Description Length (MDL) Morpheme Segmenter
// ============================================================================

/// Kind of unsupervised morpheme segmentation discovered for a word.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WordMorphPlan {
    /// Contiguous sequence of morphemes whose concatenation equals the surface word.
    Contiguous { morphemes: Vec<String> },
    /// Discontinuous stem + internal infix discovered via cross-word MDL compression.
    Infix {
        stem: String,
        infix: String,
        grapheme_offset: usize,
    },
}

/// Unsupervised per-word MDL segmentation output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MdlWordSegmentation {
    pub word: String,
    pub count: usize,
    pub morphemes: Vec<String>,
    pub plan: WordMorphPlan,
}

/// Kind of discovered recurring affix in unsupervised MDL segmentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscoveredAffixKind {
    Prefix,
    Suffix,
    Infix,
}

/// Recurring affix induced without gold boundaries by the MDL objective.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredAffix {
    pub morph: String,
    pub kind: DiscoveredAffixKind,
    pub support_types: usize,
    pub total_occurrences: usize,
}

/// Result of `segment_mdl(corpus, iterations)`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MdlSegmentation {
    pub words: BTreeMap<String, MdlWordSegmentation>,
    pub lexicon: BTreeMap<String, usize>,
    pub discovered_affixes: Vec<DiscoveredAffix>,
    pub baseline_dl_bits: f64,
    pub segmented_dl_bits: f64,
    pub compression_ratio: f64,
    pub dl_history: Vec<f64>,
    pub iterations_run: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct MorphKey {
    text: String,
    is_infix: bool,
}

#[derive(Debug, Clone)]
enum MdlPlanInternal {
    Contiguous(Vec<String>),
    Infix {
        stem: String,
        infix: String,
        offset: usize,
    },
}

struct MdlState {
    word_counts: BTreeMap<String, usize>,
    word_graphemes: BTreeMap<String, Vec<String>>,
    plans: BTreeMap<String, MdlPlanInternal>,
    char_bits: f64,
    total_words: usize,
}

impl MdlState {
    fn new(corpus: &[&str]) -> Self {
        let mut word_counts = BTreeMap::<String, usize>::new();
        let mut alphabet = BTreeSet::<String>::new();
        let mut total_words = 0usize;

        for &entry in corpus {
            for raw_tok in entry.split_whitespace() {
                if raw_tok.is_empty()
                    || word_counts.len() >= MAX_MDL_WORDS && !word_counts.contains_key(raw_tok)
                {
                    continue;
                }
                let gs: Vec<String> = graphemes(raw_tok)
                    .into_iter()
                    .map(ToOwned::to_owned)
                    .collect();
                if gs.is_empty() || gs.len() > MAX_MDL_WORD_GRAPHEMES {
                    continue;
                }
                for g in &gs {
                    alphabet.insert(g.clone());
                }
                *word_counts.entry(raw_tok.to_owned()).or_insert(0) += 1;
                total_words += 1;
            }
        }

        let char_bits = ((alphabet.len().max(1) as f64) + 1.0).log2();
        let mut word_graphemes = BTreeMap::new();
        let mut plans = BTreeMap::new();
        for w in word_counts.keys() {
            let gs: Vec<String> = graphemes(w).into_iter().map(ToOwned::to_owned).collect();
            word_graphemes.insert(w.clone(), gs);
            plans.insert(w.clone(), MdlPlanInternal::Contiguous(vec![w.clone()]));
        }

        Self {
            word_counts,
            word_graphemes,
            plans,
            char_bits,
            total_words,
        }
    }

    fn morph_frequencies(&self) -> (BTreeMap<MorphKey, usize>, usize, usize) {
        let mut freqs = BTreeMap::<MorphKey, usize>::new();
        let mut total_morph_tokens = 0usize;
        let mut infix_pointer_count = 0usize;

        for (w, &wc) in &self.word_counts {
            if let Some(plan) = self.plans.get(w) {
                match plan {
                    MdlPlanInternal::Contiguous(parts) => {
                        for p in parts {
                            *freqs
                                .entry(MorphKey {
                                    text: p.clone(),
                                    is_infix: false,
                                })
                                .or_insert(0) += wc;
                            total_morph_tokens += wc;
                        }
                    }
                    MdlPlanInternal::Infix { stem, infix, .. } => {
                        *freqs
                            .entry(MorphKey {
                                text: stem.clone(),
                                is_infix: false,
                            })
                            .or_insert(0) += wc;
                        *freqs
                            .entry(MorphKey {
                                text: infix.clone(),
                                is_infix: true,
                            })
                            .or_insert(0) += wc;
                        total_morph_tokens += 2 * wc;
                        infix_pointer_count += wc;
                    }
                }
            }
        }
        (freqs, total_morph_tokens, infix_pointer_count)
    }

    /// Exact lossless two-part MDL objective: `L(Lexicon) + L(Corpus | Lexicon)` in bits.
    fn compute_dl_bits(&self) -> f64 {
        if self.total_words == 0 {
            return 0.0;
        }
        let (freqs, total_morph_tokens, _) = self.morph_frequencies();
        let total_stream = (total_morph_tokens + self.total_words) as f64;

        let mut lexicon_bits = 0.0f64;
        let mut pointer_bits = 0.0f64;
        for (key, &freq) in &freqs {
            let g_len = graphemes(&key.text).len() as f64;
            lexicon_bits += (g_len + 1.0) * self.char_bits + 1.0;
            if freq > 0 {
                let p = (freq as f64) / total_stream;
                pointer_bits += (freq as f64) * (-p.log2());
            }
        }

        let p_eow = (self.total_words as f64) / total_stream;
        pointer_bits += (self.total_words as f64) * (-p_eow.log2());

        let mut infix_anchor_bits = 0.0f64;
        for (w, &wc) in &self.word_counts {
            if let Some(MdlPlanInternal::Infix { stem, .. }) = self.plans.get(w) {
                let stem_len = graphemes(stem).len().max(2) as f64;
                infix_anchor_bits += (wc as f64) * stem_len.log2();
            }
        }

        lexicon_bits + pointer_bits + infix_anchor_bits
    }

    /// Viterbi dynamic programming over grapheme boundaries of a single word.
    fn viterbi_word(
        &self,
        gs: &[String],
        freqs: &BTreeMap<MorphKey, usize>,
        total_stream: f64,
    ) -> Vec<String> {
        let n = gs.len();
        if n == 0 {
            return Vec::new();
        }
        let mut dp = vec![f64::INFINITY; n + 1];
        let mut back = vec![0usize; n + 1];
        dp[0] = 0.0;

        for j in 1..=n {
            for i in 0..j {
                if !dp[i].is_finite() {
                    continue;
                }
                let sub: String = gs[i..j].concat();
                let key = MorphKey {
                    text: sub,
                    is_infix: false,
                };
                let seg_cost = if let Some(&c) = freqs.get(&key)
                    && c > 0
                {
                    -((c as f64) / total_stream).log2()
                } else {
                    let g_len = (j - i) as f64;
                    (g_len + 1.0) * self.char_bits + 1.0 - (1.0 / (total_stream + 1.0)).log2()
                };
                let cand = dp[i] + seg_cost;
                if cand + 1e-12 < dp[j] {
                    dp[j] = cand;
                    back[j] = i;
                }
            }
        }

        let mut parts = Vec::new();
        let mut cur = n;
        while cur > 0 {
            let prev = back[cur];
            parts.push(gs[prev..cur].concat());
            cur = prev;
        }
        parts.reverse();
        parts
    }

    fn try_batch_affix_splits(&mut self, current_dl: &mut f64) {
        // Propose shared prefixes & suffixes across distinct currently-unsplit morphs/words.
        let mut prefix_hits = BTreeMap::<String, BTreeSet<String>>::new();
        let mut suffix_hits = BTreeMap::<String, BTreeSet<String>>::new();

        for (w, plan) in &self.plans {
            let targets: Vec<String> = match plan {
                MdlPlanInternal::Contiguous(parts) => parts.clone(),
                MdlPlanInternal::Infix { .. } => continue,
            };
            for part in targets {
                let gs: Vec<&str> = graphemes(&part);
                if gs.len() < 3 {
                    continue;
                }
                let max_aff = (gs.len() - 1).min(6);
                for k in 1..=max_aff {
                    prefix_hits
                        .entry(gs[..k].concat())
                        .or_default()
                        .insert(w.clone());
                    suffix_hits
                        .entry(gs[gs.len() - k..].concat())
                        .or_default()
                        .insert(w.clone());
                }
            }
        }

        let mut candidates: Vec<(AffixEdge, String, usize)> = Vec::new();
        for (aff, words) in prefix_hits {
            if words.len() >= 2 {
                let score = words.len() * graphemes(&aff).len();
                candidates.push((AffixEdge::Prefix, aff, score));
            }
        }
        for (aff, words) in suffix_hits {
            if words.len() >= 2 {
                let score = words.len() * graphemes(&aff).len();
                candidates.push((AffixEdge::Suffix, aff, score));
            }
        }
        candidates.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(&b.1)));
        candidates.truncate(128);

        for (edge, aff, _) in candidates {
            let aff_gs = graphemes(&aff);
            let aff_len = aff_gs.len();
            let backup = self.plans.clone();
            let mut changed = false;

            for (w, plan) in &mut self.plans {
                if let MdlPlanInternal::Contiguous(parts) = plan {
                    let mut new_parts = Vec::with_capacity(parts.len() + 1);
                    let mut part_changed = false;
                    for p in parts.iter() {
                        let pgs = graphemes(p);
                        if pgs.len() > aff_len {
                            match edge {
                                AffixEdge::Prefix if pgs.starts_with(&aff_gs) => {
                                    let stem = pgs[aff_len..].concat();
                                    if !stem.is_empty() {
                                        new_parts.push(aff.clone());
                                        new_parts.push(stem);
                                        part_changed = true;
                                        continue;
                                    }
                                }
                                AffixEdge::Suffix if pgs.ends_with(&aff_gs) => {
                                    let stem = pgs[..pgs.len() - aff_len].concat();
                                    if !stem.is_empty() {
                                        new_parts.push(stem);
                                        new_parts.push(aff.clone());
                                        part_changed = true;
                                        continue;
                                    }
                                }
                                _ => {}
                            }
                        }
                        new_parts.push(p.clone());
                    }
                    if part_changed && new_parts.concat() == *w {
                        *parts = new_parts;
                        changed = true;
                    }
                }
            }

            if changed {
                let cand_dl = self.compute_dl_bits();
                if cand_dl + 1e-9 < *current_dl {
                    *current_dl = cand_dl;
                } else {
                    self.plans = backup;
                }
            }
        }
    }

    fn try_batch_infix_splits(&mut self, current_dl: &mut f64) {
        // Index internal substrings `(infix, offset) -> matching words` and check shared residuals.
        let mut residual_to_words = BTreeMap::<String, BTreeSet<String>>::new();
        for w in self.word_counts.keys() {
            residual_to_words
                .entry(w.clone())
                .or_default()
                .insert(w.clone());
        }

        let mut infix_candidates = BTreeMap::<(String, usize), Vec<(String, String)>>::new();
        for (w, gs) in &self.word_graphemes {
            if gs.len() < 4 {
                continue;
            }
            let max_pos = 3.min(gs.len() - 2);
            for pos in 1..=max_pos {
                let max_len = 3.min(gs.len() - pos - 1);
                for len in 1..=max_len {
                    let infix: String = gs[pos..pos + len].concat();
                    let mut residual = String::new();
                    for g in &gs[..pos] {
                        residual.push_str(g);
                    }
                    for g in &gs[pos + len..] {
                        residual.push_str(g);
                    }
                    residual_to_words
                        .entry(residual.clone())
                        .or_default()
                        .insert(w.clone());
                    infix_candidates
                        .entry((infix, pos))
                        .or_default()
                        .push((w.clone(), residual));
                }
            }
        }

        struct InfixCandidate {
            infix: String,
            offset: usize,
            pairs: Vec<(String, String)>,
            score: usize,
        }

        let mut ranked: Vec<InfixCandidate> = infix_candidates
            .into_iter()
            .filter_map(|((infix, offset), pairs)| {
                let corroborated: Vec<(String, String)> = pairs
                    .into_iter()
                    .filter(|(w, res)| {
                        self.word_counts.contains_key(res)
                            || residual_to_words
                                .get(res)
                                .is_some_and(|set| set.iter().any(|other| other != w))
                    })
                    .collect();
                let in_corpus = corroborated
                    .iter()
                    .filter(|(_, res)| self.word_counts.contains_key(res))
                    .count();
                let score = (corroborated.len() + 2 * in_corpus) * graphemes(&infix).len();
                (corroborated.len() >= 2).then_some(InfixCandidate {
                    infix,
                    offset,
                    pairs: corroborated,
                    score,
                })
            })
            .collect();

        ranked.sort_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then_with(|| a.infix.cmp(&b.infix))
                .then_with(|| a.offset.cmp(&b.offset))
        });
        ranked.truncate(24);

        let apply_infix_batch = |plans: &mut BTreeMap<String, MdlPlanInternal>,
                                 infix: &str,
                                 offset: usize,
                                 pairs: &[(String, String)]|
         -> bool {
            let mut changed = false;
            for (word, residual) in pairs {
                if matches!(plans.get(word), Some(MdlPlanInternal::Contiguous(_))) {
                    plans.insert(
                        word.clone(),
                        MdlPlanInternal::Infix {
                            stem: residual.clone(),
                            infix: infix.to_owned(),
                            offset,
                        },
                    );
                    if self.word_counts.contains_key(residual)
                        && matches!(
                            plans.get(residual),
                            Some(MdlPlanInternal::Contiguous(p)) if p.len() > 1
                        )
                    {
                        plans.insert(
                            residual.clone(),
                            MdlPlanInternal::Contiguous(vec![residual.clone()]),
                        );
                    }
                    changed = true;
                }
            }
            changed
        };

        // Try pairing infix candidates that share residuals (handles paired infixes like -um-/-in-
        // with or without bare stems in the corpus).
        let top_k = ranked.len().min(8);
        if top_k >= 2 {
            let mut best_joint: Option<(f64, BTreeMap<String, MdlPlanInternal>)> = None;
            for i in 0..top_k {
                let res_i: BTreeSet<&str> =
                    ranked[i].pairs.iter().map(|(_, r)| r.as_str()).collect();
                for j in (i + 1)..top_k {
                    let shares_residual = ranked[j]
                        .pairs
                        .iter()
                        .any(|(_, r)| res_i.contains(r.as_str()));
                    if !shares_residual {
                        continue;
                    }
                    let mut trial = self.plans.clone();
                    let mut touched = BTreeSet::<String>::new();
                    let mut changed = false;
                    for c in [&ranked[i], &ranked[j]] {
                        let disjoint: Vec<(String, String)> = c
                            .pairs
                            .iter()
                            .filter(|(w, _)| !touched.contains(w))
                            .cloned()
                            .collect();
                        if disjoint.len() >= 2
                            && apply_infix_batch(&mut trial, &c.infix, c.offset, &disjoint)
                        {
                            for (w, _) in &disjoint {
                                touched.insert(w.clone());
                            }
                            changed = true;
                        }
                    }
                    if changed {
                        let saved = std::mem::replace(&mut self.plans, trial);
                        let cand_dl = self.compute_dl_bits();
                        let updated = std::mem::replace(&mut self.plans, saved);
                        if cand_dl + 1e-9 < *current_dl
                            && best_joint
                                .as_ref()
                                .is_none_or(|(best_dl, _)| cand_dl < *best_dl)
                        {
                            best_joint = Some((cand_dl, updated));
                        }
                    }
                }
            }
            if let Some((best_dl, best_plans)) = best_joint {
                self.plans = best_plans;
                *current_dl = best_dl;
            }
        }

        for cand in ranked {
            let InfixCandidate {
                infix,
                offset,
                pairs,
                ..
            } = cand;
            let backup = self.plans.clone();
            if apply_infix_batch(&mut self.plans, &infix, offset, &pairs) {
                let cand_dl = self.compute_dl_bits();
                if cand_dl + 1e-9 < *current_dl {
                    *current_dl = cand_dl;
                } else {
                    self.plans = backup;
                }
            }
        }
    }

    fn viterbi_resegment_pass(&mut self, current_dl: &mut f64) {
        let (freqs, total_morph_tokens, _) = self.morph_frequencies();
        let total_stream = (total_morph_tokens + self.total_words).max(1) as f64;
        let words: Vec<String> = self.word_counts.keys().cloned().collect();

        for w in words {
            if matches!(self.plans.get(&w), Some(MdlPlanInternal::Infix { .. })) {
                continue;
            }
            let Some(gs) = self.word_graphemes.get(&w) else {
                continue;
            };
            let candidate_parts = self.viterbi_word(gs, &freqs, total_stream);
            if candidate_parts.is_empty() || candidate_parts.concat() != w {
                continue;
            }
            let Some(prev_plan) = self.plans.get(&w).cloned() else {
                continue;
            };
            self.plans
                .insert(w.clone(), MdlPlanInternal::Contiguous(candidate_parts));
            let cand_dl = self.compute_dl_bits();
            if cand_dl + 1e-9 < *current_dl {
                *current_dl = cand_dl;
            } else {
                self.plans.insert(w, prev_plan);
            }
        }
    }

    fn prune_and_merge_pass(&mut self, current_dl: &mut f64) {
        // 1. Try merging adjacent morph pairs `(a, b)` inside contiguous plans when merging improves MDL.
        let mut bigrams = BTreeMap::<(String, String), usize>::new();
        for plan in self.plans.values() {
            if let MdlPlanInternal::Contiguous(parts) = plan {
                for pair in parts.windows(2) {
                    *bigrams
                        .entry((pair[0].clone(), pair[1].clone()))
                        .or_insert(0) += 1;
                }
            }
        }
        let mut ranked_pairs: Vec<((String, String), usize)> = bigrams.into_iter().collect();
        ranked_pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        ranked_pairs.truncate(32);

        for ((a, b), _) in ranked_pairs {
            let backup = self.plans.clone();
            let mut changed = false;
            for plan in self.plans.values_mut() {
                if let MdlPlanInternal::Contiguous(parts) = plan
                    && parts.len() >= 2
                {
                    let mut merged = Vec::with_capacity(parts.len());
                    let mut i = 0usize;
                    while i < parts.len() {
                        if i + 1 < parts.len() && parts[i] == a && parts[i + 1] == b {
                            merged.push(format!("{a}{b}"));
                            i += 2;
                            changed = true;
                        } else {
                            merged.push(parts[i].clone());
                            i += 1;
                        }
                    }
                    *parts = merged;
                }
            }
            if changed {
                let cand_dl = self.compute_dl_bits();
                if cand_dl + 1e-9 < *current_dl {
                    *current_dl = cand_dl;
                } else {
                    self.plans = backup;
                }
            }
        }

        // 2. Try reverting segmented words back to whole words if reverting reduces MDL.
        let words: Vec<String> = self.word_counts.keys().cloned().collect();
        for w in words {
            let Some(prev) = self.plans.get(&w).cloned() else {
                continue;
            };
            let is_split = match &prev {
                MdlPlanInternal::Contiguous(p) => p.len() > 1,
                MdlPlanInternal::Infix { .. } => true,
            };
            if !is_split {
                continue;
            }
            self.plans
                .insert(w.clone(), MdlPlanInternal::Contiguous(vec![w.clone()]));
            let cand_dl = self.compute_dl_bits();
            if cand_dl + 1e-9 < *current_dl {
                *current_dl = cand_dl;
            } else {
                self.plans.insert(w, prev);
            }
        }
    }
}

/// Pure-Rust Unsupervised Minimum Description Length (MDL) morpheme segmenter.
///
/// Uses Viterbi boundary optimization, shared affix/stem discovery, discontinuous
/// infix extraction, and greedy bigram merging under an exact lossless two-part
/// `L(Lexicon) + L(Corpus | Lexicon)` objective. Requires zero gold boundaries.
pub fn segment_mdl(corpus: &[&str], iterations: usize) -> MdlSegmentation {
    let mut state = MdlState::new(corpus);
    let baseline_dl_bits = state.compute_dl_bits();
    let mut current_dl = baseline_dl_bits;
    let mut dl_history = Vec::with_capacity(iterations);
    let max_iters = iterations.min(64);
    let mut iterations_run = 0usize;

    if state.total_words > 0 {
        for _ in 0..max_iters {
            let start_dl = current_dl;
            state.try_batch_affix_splits(&mut current_dl);
            state.viterbi_resegment_pass(&mut current_dl);
            state.try_batch_infix_splits(&mut current_dl);
            state.prune_and_merge_pass(&mut current_dl);
            iterations_run += 1;
            dl_history.push(current_dl);
            if start_dl - current_dl < 1e-6 && iterations_run >= 2 {
                break;
            }
        }
    }

    let mut lexicon = BTreeMap::<String, usize>::new();
    let mut words = BTreeMap::<String, MdlWordSegmentation>::new();
    let mut affix_support = BTreeMap::<(String, DiscoveredAffixKind), (usize, usize)>::new();

    for (w, &wc) in &state.word_counts {
        let Some(plan) = state.plans.get(w) else {
            continue;
        };
        let (morphemes, public_plan) = match plan {
            MdlPlanInternal::Contiguous(parts) => {
                for p in parts {
                    *lexicon.entry(p.clone()).or_insert(0) += wc;
                }
                if parts.len() >= 2 {
                    if let Some(first) = parts.first() {
                        let e = affix_support
                            .entry((first.clone(), DiscoveredAffixKind::Prefix))
                            .or_insert((0, 0));
                        e.0 += 1;
                        e.1 += wc;
                    }
                    for suf in &parts[1..] {
                        let e = affix_support
                            .entry((suf.clone(), DiscoveredAffixKind::Suffix))
                            .or_insert((0, 0));
                        e.0 += 1;
                        e.1 += wc;
                    }
                }
                (
                    parts.clone(),
                    WordMorphPlan::Contiguous {
                        morphemes: parts.clone(),
                    },
                )
            }
            MdlPlanInternal::Infix {
                stem,
                infix,
                offset,
            } => {
                *lexicon.entry(stem.clone()).or_insert(0) += wc;
                let infix_tok = format!("<{infix}>");
                *lexicon.entry(infix_tok.clone()).or_insert(0) += wc;
                let e = affix_support
                    .entry((infix.clone(), DiscoveredAffixKind::Infix))
                    .or_insert((0, 0));
                e.0 += 1;
                e.1 += wc;
                (
                    vec![stem.clone(), infix_tok],
                    WordMorphPlan::Infix {
                        stem: stem.clone(),
                        infix: infix.clone(),
                        grapheme_offset: *offset,
                    },
                )
            }
        };
        words.insert(
            w.clone(),
            MdlWordSegmentation {
                word: w.clone(),
                count: wc,
                morphemes,
                plan: public_plan,
            },
        );
    }

    let mut discovered_affixes: Vec<DiscoveredAffix> = affix_support
        .into_iter()
        .filter(|(_, (types, _))| *types >= 2)
        .map(
            |((morph, kind), (support_types, total_occurrences))| DiscoveredAffix {
                morph,
                kind,
                support_types,
                total_occurrences,
            },
        )
        .collect();
    discovered_affixes.sort_by(|a, b| {
        b.support_types
            .cmp(&a.support_types)
            .then_with(|| b.total_occurrences.cmp(&a.total_occurrences))
            .then_with(|| a.morph.cmp(&b.morph))
    });

    let compression_ratio = if baseline_dl_bits > 0.0 {
        current_dl / baseline_dl_bits
    } else {
        1.0
    };

    MdlSegmentation {
        words,
        lexicon,
        discovered_affixes,
        baseline_dl_bits,
        segmented_dl_bits: current_dl,
        compression_ratio,
        dl_history,
        iterations_run,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn circumfix_and_infix_synthesize_and_analyze_bidirectionally() {
        let rules = vec![
            MorphRule::circumfix("de-ptcp", "ge", "t", "PTCP"),
            MorphRule::circumfix("id-nmlz", "ke", "an", "NMLZ"),
            MorphRule::infix("tl-av", "um", InfixAnchor::AfterInitialOnset, "AV.PRF"),
            MorphRule::infix("tl-pv", "in", InfixAnchor::AfterInitialOnset, "PV.PRF"),
        ];
        let analyzer = MorphAnalyzer::compile(&rules).expect("compile grammar");
        assert!(analyzer.stats().state_count >= 12);

        let gemacht = analyzer.synthesize("mach");
        assert!(gemacht.iter().any(|s| s.surface == "gemacht"));
        let kebesaran = analyzer.synthesize("besar");
        assert!(kebesaran.iter().any(|s| s.surface == "kebesaran"));
        let sumulat = analyzer.synthesize("sulat");
        assert!(sumulat.iter().any(|s| s.surface == "sumulat"));
        assert!(sumulat.iter().any(|s| s.surface == "sinulat"));
        let umaral = analyzer.synthesize("aral");
        assert!(umaral.iter().any(|s| s.surface == "umaral"));
        let trumabaho = analyzer.synthesize("trabaho");
        assert!(trumabaho.iter().any(|s| s.surface == "trumabaho"));

        let parsed_de = analyzer.analyze("gemacht");
        assert_eq!(parsed_de[0].stem_or_root, "mach");
        assert_eq!(parsed_de[0].glosses, ["PTCP"]);

        let parsed_id = analyzer.analyze("kebesaran");
        assert_eq!(parsed_id[0].stem_or_root, "besar");
        assert_eq!(parsed_id[0].glosses, ["NMLZ"]);

        let parsed_tl = analyzer.analyze("sumulat");
        assert!(
            parsed_tl
                .iter()
                .any(|a| a.stem_or_root == "sulat" && a.glosses == ["AV.PRF"])
        );
        let parsed_tl_cluster = analyzer.analyze("trumabaho");
        assert!(
            parsed_tl_cluster
                .iter()
                .any(|a| a.stem_or_root == "trabaho" && a.glosses == ["AV.PRF"])
        );
    }

    #[test]
    fn reduplication_full_and_partial_cv_with_negative_control() {
        let rules = vec![
            MorphRule::reduplication("id-pl-hyphen", ReduplicationMode::Full, "-", "PL"),
            MorphRule::reduplication("id-pl-solid", ReduplicationMode::Full, "", "PL"),
            MorphRule::reduplication("tl-fut-cv", ReduplicationMode::PartialCv, "", "CONT/FUT"),
            MorphRule::reduplication("cvc-intens", ReduplicationMode::PartialCvc, "", "INTENS"),
        ];
        let analyzer = MorphAnalyzer::compile(&rules).expect("compile redup");

        let buku = analyzer.synthesize("buku");
        assert!(buku.iter().any(|s| s.surface == "buku-buku"));
        assert!(buku.iter().any(|s| s.surface == "bukubuku"));
        let basa = analyzer.synthesize("basa");
        assert!(basa.iter().any(|s| s.surface == "babasa"));
        let takbo = analyzer.synthesize("takbo");
        assert!(takbo.iter().any(|s| s.surface == "taktakbo"));

        let parsed_full = analyzer.analyze("buku-buku");
        assert!(parsed_full.iter().any(|a| a.stem_or_root == "buku"));
        let parsed_cv = analyzer.analyze("babasa");
        assert!(
            parsed_cv
                .iter()
                .any(|a| a.stem_or_root == "basa" && a.glosses == ["CONT/FUT"])
        );
        let parsed_cvc = analyzer.analyze("taktakbo");
        assert!(
            parsed_cvc
                .iter()
                .any(|a| a.stem_or_root == "takbo" && a.glosses == ["INTENS"])
        );

        // Negative control: non-reduplicated form must not falsely analyze as reduplication
        let bogus = analyzer.analyze("banana");
        assert!(bogus.is_empty());
    }

    #[test]
    fn vowel_harmony_and_stem_alternation_fst_rejects_disharmony() {
        let pl_rule = MorphRule::vowel_harmony(
            "tr-pl",
            AffixEdge::Suffix,
            vec![
                HarmonyClass {
                    label: "back".into(),
                    triggers: vec!["a", "ı", "o", "u"]
                        .into_iter()
                        .map(str::to_owned)
                        .collect(),
                    affix: "lar".into(),
                },
                HarmonyClass {
                    label: "front".into(),
                    triggers: vec!["e", "i", "ö", "ü"]
                        .into_iter()
                        .map(str::to_owned)
                        .collect(),
                    affix: "ler".into(),
                },
            ],
            vec![],
            "PL",
        );
        let acc_rule = MorphRule::vowel_harmony(
            "tr-acc",
            AffixEdge::Suffix,
            vec![
                HarmonyClass {
                    label: "back-unrounded".into(),
                    triggers: vec!["a", "ı"].into_iter().map(str::to_owned).collect(),
                    affix: "ı".into(),
                },
                HarmonyClass {
                    label: "front-unrounded".into(),
                    triggers: vec!["e", "i"].into_iter().map(str::to_owned).collect(),
                    affix: "i".into(),
                },
                HarmonyClass {
                    label: "back-rounded".into(),
                    triggers: vec!["o", "u"].into_iter().map(str::to_owned).collect(),
                    affix: "u".into(),
                },
                HarmonyClass {
                    label: "front-rounded".into(),
                    triggers: vec!["ö", "ü"].into_iter().map(str::to_owned).collect(),
                    affix: "ü".into(),
                },
            ],
            vec![
                StemAlternation {
                    edge: AffixEdge::Suffix,
                    base_form: "p".into(),
                    surface_form: "b".into(),
                    before_vowel_only: true,
                },
                StemAlternation {
                    edge: AffixEdge::Suffix,
                    base_form: "k".into(),
                    surface_form: "ğ".into(),
                    before_vowel_only: true,
                },
            ],
            "ACC",
        );

        let analyzer = MorphAnalyzer::compile(&[pl_rule, acc_rule]).expect("harmony fst");
        assert!(
            analyzer
                .synthesize("ev")
                .iter()
                .any(|s| s.surface == "evler")
        );
        assert!(
            analyzer
                .synthesize("kitap")
                .iter()
                .any(|s| s.surface == "kitaplar")
        );
        assert!(
            analyzer
                .synthesize("kitap")
                .iter()
                .any(|s| s.surface == "kitabı")
        );
        assert!(
            analyzer
                .synthesize("sokak")
                .iter()
                .any(|s| s.surface == "sokağı")
        );
        assert!(
            analyzer
                .synthesize("göz")
                .iter()
                .any(|s| s.surface == "gözü")
        );

        assert!(
            analyzer
                .analyze("evler")
                .iter()
                .any(|a| a.stem_or_root == "ev")
        );
        assert!(
            analyzer
                .analyze("kitabı")
                .iter()
                .any(|a| a.stem_or_root == "kitap" && a.glosses == ["ACC"])
        );
        assert!(
            analyzer
                .analyze("sokağı")
                .iter()
                .any(|a| a.stem_or_root == "sokak")
        );

        // Disharmonic form *evlar must NOT parse and MUST yield a harmony violation diagnostic
        assert!(analyzer.analyze("evlar").is_empty());
        let known: BTreeSet<String> = ["ev", "kitap", "sokak"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        let diags = analyzer.diagnose_paradigm_violations("evlar", &known);
        assert_eq!(diags.len(), 1);
        assert!(diags[0].reason.contains("requires 'ler'"));

        // Prefix vowel harmony (first stem vowel controls prefix harmonic class)
        let pref_harm = MorphRule::vowel_harmony(
            "pref-harm",
            AffixEdge::Prefix,
            vec![
                HarmonyClass {
                    label: "back".into(),
                    triggers: vec!["a", "o", "u"].into_iter().map(str::to_owned).collect(),
                    affix: "ka".into(),
                },
                HarmonyClass {
                    label: "front".into(),
                    triggers: vec!["e", "i"].into_iter().map(str::to_owned).collect(),
                    affix: "ke".into(),
                },
            ],
            vec![],
            "CL",
        );
        let pref_ana = MorphAnalyzer::compile(&[pref_harm]).expect("prefix harmony");
        assert!(
            pref_ana
                .synthesize("bata")
                .iter()
                .any(|s| s.surface == "kabata")
        );
        assert!(
            pref_ana
                .synthesize("bebe")
                .iter()
                .any(|s| s.surface == "kebebe")
        );
        assert!(
            pref_ana
                .analyze("kebebe")
                .iter()
                .any(|a| a.stem_or_root == "bebe")
        );
        assert!(pref_ana.analyze("kabebe").is_empty());
        let p_known: BTreeSet<String> = ["bata", "bebe"].into_iter().map(str::to_owned).collect();
        assert_eq!(
            pref_ana
                .diagnose_paradigm_violations("kabebe", &p_known)
                .len(),
            1
        );
    }

    #[test]
    fn semitic_root_and_pattern_templates_enforce_radical_unification() {
        let rules = vec![
            MorphRule::template("ar-prf-act", "C1aC2aC3a", "3SG.M.PRF"),
            MorphRule::template("ar-loc", "maC1C2aC3", "LOC/INST"),
            MorphRule::template("ar-prf-pass", "C1uC2iC3", "PASS.PRF"),
            MorphRule::template("ar-form-ii", "C1aC2C2aC3", "CAUS.PRF"),
        ];
        let analyzer = MorphAnalyzer::compile(&rules).expect("semitic fst");

        let syn = analyzer.synthesize("k-t-b");
        assert!(syn.iter().any(|s| s.surface == "kataba"));
        assert!(syn.iter().any(|s| s.surface == "maktab"));
        assert!(syn.iter().any(|s| s.surface == "kutib"));
        assert!(syn.iter().any(|s| s.surface == "kattab"));

        let parsed = analyzer.analyze("maktab");
        assert_eq!(parsed[0].stem_or_root, "k-t-b");
        assert_eq!(parsed[0].radicals, ["k", "t", "b"]);
        assert_eq!(parsed[0].glosses, ["LOC/INST"]);

        let geminate = analyzer.analyze("kattab");
        assert_eq!(geminate[0].stem_or_root, "k-t-b");
        assert_eq!(geminate[0].glosses, ["CAUS.PRF"]);

        // Non-geminate form "katbab" must NOT match C1aC2C2aC3 because C2 != b
        assert!(
            analyzer
                .analyze("katbab")
                .iter()
                .all(|a| a.applied_rules != ["ar-form-ii"])
        );
    }

    #[test]
    fn explicit_wfst_composition_and_cascade_agglutination_work() {
        let pref = MorphFst::compile_rule(&MorphRule::prefix("p-re", "re", "AGAIN")).expect("p");
        let suf = MorphFst::compile_rule(&MorphRule::suffix("s-ed", "ed", "PST")).expect("s");
        let composed = MorphFst::compose(&suf, &pref).expect("compose");
        assert!(composed.stats().state_count >= 4);

        let syn = composed.synthesize("paint");
        assert!(syn.iter().any(|s| s.surface == "repainted"));
        let parsed = composed.analyze("repainted");
        assert!(parsed.iter().any(|a| a.stem_or_root == "paint"));

        // Cascaded agglutinative analysis: ev -> evler -> evleri
        let analyzer = MorphAnalyzer::compile(&[
            MorphRule::suffix("tr-pl", "ler", "PL"),
            MorphRule::suffix("tr-acc", "i", "ACC"),
        ])
        .expect("cascade");
        let cascade = analyzer.analyze_cascade("evleri", 3);
        assert!(
            cascade
                .iter()
                .any(|a| a.stem_or_root == "ev" && a.glosses == ["ACC", "PL"])
        );
    }

    #[test]
    fn unsupervised_mdl_beats_baseline_on_concatenative_agglutinative_and_infixal_corpora() {
        // 1. Concatenative corpus (stems x {un-, re-} x {-ed, -ing})
        let stems_concat = [
            "walk", "talk", "jump", "play", "pack", "lock", "mark", "fold", "load", "turn",
        ];
        let mut concat_words = Vec::new();
        for s in stems_concat {
            concat_words.push(s.to_owned());
            concat_words.push(format!("{s}ed"));
            concat_words.push(format!("{s}ing"));
            concat_words.push(format!("re{s}"));
            concat_words.push(format!("un{s}"));
        }
        let concat_refs: Vec<&str> = concat_words.iter().map(String::as_str).collect();
        let mdl_concat = segment_mdl(&concat_refs, 8);
        assert!(
            mdl_concat.segmented_dl_bits < mdl_concat.baseline_dl_bits * 0.75,
            "expected >25% MDL reduction on concatenative corpus: seg={} base={}",
            mdl_concat.segmented_dl_bits,
            mdl_concat.baseline_dl_bits
        );
        assert!(mdl_concat.words["walked"].morphemes.len() >= 2);
        assert!(
            mdl_concat
                .discovered_affixes
                .iter()
                .any(|a| a.morph == "ing" && a.kind == DiscoveredAffixKind::Suffix)
        );

        // 2. Agglutinative corpus (stem + -ler + -im + -de)
        let stems_agg = [
            "ev", "el", "dil", "ses", "yer", "den", "kal", "bil", "gel", "ver",
        ];
        let mut agg_words = Vec::new();
        for s in stems_agg {
            agg_words.push(s.to_owned());
            agg_words.push(format!("{s}ler"));
            agg_words.push(format!("{s}im"));
            agg_words.push(format!("{s}de"));
            agg_words.push(format!("{s}lerim"));
            agg_words.push(format!("{s}lerde"));
            agg_words.push(format!("{s}lerimde"));
        }
        let agg_refs: Vec<&str> = agg_words.iter().map(String::as_str).collect();
        let mdl_agg = segment_mdl(&agg_refs, 10);
        assert!(
            mdl_agg.segmented_dl_bits < mdl_agg.baseline_dl_bits * 0.65,
            "expected >35% MDL reduction on agglutinative corpus: seg={} base={}",
            mdl_agg.segmented_dl_bits,
            mdl_agg.baseline_dl_bits
        );
        assert!(
            mdl_agg.words["evlerimde"].morphemes.len() >= 3,
            "expected multi-morpheme split on evlerimde, got {:?}",
            mdl_agg.words["evlerimde"].morphemes
        );

        // 3. Infixal corpus (discontinuous stems with -um- and -in-)
        let stems_inf = [
            "sulat", "basa", "lakad", "takbo", "gawa", "bili", "kain", "tulog", "tawag", "hanap",
        ];
        let mut inf_words = Vec::new();
        for s in stems_inf {
            let mut chars = s.chars();
            let c1 = chars.next().expect("c1");
            let rest: String = chars.collect();
            inf_words.push(s.to_owned());
            inf_words.push(format!("{c1}um{rest}"));
            inf_words.push(format!("{c1}in{rest}"));
        }
        let inf_refs: Vec<&str> = inf_words.iter().map(String::as_str).collect();
        let mdl_inf = segment_mdl(&inf_refs, 8);
        assert!(
            mdl_inf.segmented_dl_bits < mdl_inf.baseline_dl_bits * 0.80,
            "expected >20% MDL reduction on infixal corpus: seg={} base={}",
            mdl_inf.segmented_dl_bits,
            mdl_inf.baseline_dl_bits
        );
        assert!(
            mdl_inf
                .discovered_affixes
                .iter()
                .any(|a| a.morph == "um" && a.kind == DiscoveredAffixKind::Infix),
            "expected MDL to induce infix 'um', got {:?}",
            mdl_inf.discovered_affixes
        );
        assert!(matches!(
            mdl_inf.words["sumulat"].plan,
            WordMorphPlan::Infix { ref stem, ref infix, grapheme_offset: 1 }
                if stem == "sulat" && infix == "um"
        ));

        // 3b. Infixal corpus WITHOUT bare stems (only -um- and -in- infixed forms)
        let bare_free_inf: Vec<String> = inf_words
            .iter()
            .filter(|w| w.contains("um") || w.contains("in"))
            .cloned()
            .collect();
        let bare_free_refs: Vec<&str> = bare_free_inf.iter().map(String::as_str).collect();
        let mdl_inf_nobare = segment_mdl(&bare_free_refs, 8);
        assert!(mdl_inf_nobare.segmented_dl_bits < mdl_inf_nobare.baseline_dl_bits * 0.85);
        assert!(
            mdl_inf_nobare
                .discovered_affixes
                .iter()
                .any(|a| a.morph == "um" && a.kind == DiscoveredAffixKind::Infix)
        );

        // 4. Negative control: opaque random-looking distinct words must not over-segment
        let noise = [
            "qzxp", "mlvt", "kbrw", "ndfj", "ghsc", "yptz", "wvxk", "jmnq", "rblc", "fhdz",
        ];
        let mdl_noise = segment_mdl(&noise, 6);
        assert!(mdl_noise.segmented_dl_bits <= mdl_noise.baseline_dl_bits + 1e-9);
        assert!(mdl_noise.discovered_affixes.is_empty());

        // 5. NFD combining diacritics safety: never split base letter from combining mark
        let nfd_stems = [
            "te\u{0301}st",
            "ba\u{0301}se",
            "lo\u{0301}ad",
            "pa\u{0301}ck",
            "ma\u{0301}rk",
            "fo\u{0301}ld",
            "tu\u{0301}rn",
            "wa\u{0301}lk",
        ];
        let mut nfd_words = Vec::new();
        for s in nfd_stems {
            nfd_words.push(s.to_owned());
            nfd_words.push(format!("{s}ra\u{0301}"));
            nfd_words.push(format!("ka\u{0301}{s}"));
            nfd_words.push(format!("ka{s}"));
        }
        let nfd_refs: Vec<&str> = nfd_words.iter().map(String::as_str).collect();
        let mdl_nfd = segment_mdl(&nfd_refs, 8);
        assert!(mdl_nfd.segmented_dl_bits < mdl_nfd.baseline_dl_bits);
        for seg in mdl_nfd.words.values() {
            for morph in &seg.morphemes {
                assert!(
                    !morph.starts_with('\u{0301}'),
                    "combining mark orphaned at start of morph '{morph}' in {:?}",
                    seg.morphemes
                );
            }
        }
    }

    #[test]
    fn weighted_suffix_replacement_subtractive_alternation_and_before_vowel_only_work() {
        // 1. Non-zero weight Suffix with both remove_suffix and suffix must NOT double-count weight
        let repl_rule = MorphRule {
            id: "es-masc-to-fem".into(),
            gloss: "FEM".into(),
            paradigm_class: None,
            weight: 2.5,
            spec: MorphRuleKind::Suffix {
                suffix: "a".into(),
                condition_suffix: None,
                remove_suffix: "o".into(),
                stem_alternations: Vec::new(),
            },
        };
        let fst_repl = MorphFst::compile_rule(&repl_rule).expect("compile repl");
        let syn = fst_repl.synthesize("niño");
        assert_eq!(syn.len(), 1);
        assert_eq!(syn[0].surface, "niña");
        assert!(
            (syn[0].weight - 2.5).abs() < 1e-9,
            "weight={}",
            syn[0].weight
        );

        let ana = fst_repl.analyze("niña");
        assert_eq!(ana.len(), 1);
        assert_eq!(ana[0].stem_or_root, "niño");
        assert!(
            (ana[0].weight - 2.5).abs() < 1e-9,
            "weight={}",
            ana[0].weight
        );
        assert_eq!(ana[0].applied_rules, ["es-masc-to-fem"]);
        assert_eq!(ana[0].glosses, ["FEM"]);

        // 2. Pure subtractive suffix with stem_alternations must retain rule_id and gloss on alternation branch
        let subtractive = MorphRule {
            id: "sub-sg".into(),
            gloss: "SG".into(),
            paradigm_class: None,
            weight: 1.25,
            spec: MorphRuleKind::Suffix {
                suffix: String::new(),
                condition_suffix: None,
                remove_suffix: "e".into(),
                stem_alternations: vec![StemAlternation {
                    edge: AffixEdge::Suffix,
                    base_form: "b".into(),
                    surface_form: "p".into(),
                    before_vowel_only: false,
                }],
            },
        };
        let sub_fst = MorphFst::compile_rule(&subtractive).expect("subtractive");
        let sub_syn = sub_fst.synthesize("stabe");
        let alt_hit = sub_syn
            .iter()
            .find(|s| s.surface == "stap")
            .expect("alternation surface");
        assert_eq!(alt_hit.applied_rules, ["sub-sg"]);
        assert_eq!(alt_hit.glosses, ["SG"]);
        assert!((alt_hit.weight - 1.25).abs() < 1e-9);

        let sub_ana = sub_fst.analyze("stap");
        let alt_ana = sub_ana
            .iter()
            .find(|a| a.stem_or_root == "stabe")
            .expect("alternation analysis");
        assert_eq!(alt_ana.applied_rules, ["sub-sg"]);
        assert_eq!(alt_ana.glosses, ["SG"]);
        assert!((alt_ana.weight - 1.25).abs() < 1e-9);

        // 3. before_vowel_only gating on Suffix and Circumfix
        let vo_alt = vec![StemAlternation {
            edge: AffixEdge::Suffix,
            base_form: "k".into(),
            surface_form: "ğ".into(),
            before_vowel_only: true,
        }];
        let suf_cons = MorphRule {
            id: "suf-cons".into(),
            gloss: "ABL".into(),
            paradigm_class: None,
            weight: 0.0,
            spec: MorphRuleKind::Suffix {
                suffix: "tan".into(),
                condition_suffix: None,
                remove_suffix: String::new(),
                stem_alternations: vo_alt.clone(),
            },
        };
        let suf_vowel = MorphRule {
            id: "suf-vowel".into(),
            gloss: "DAT".into(),
            paradigm_class: None,
            weight: 0.0,
            spec: MorphRuleKind::Suffix {
                suffix: "a".into(),
                condition_suffix: None,
                remove_suffix: String::new(),
                stem_alternations: vo_alt.clone(),
            },
        };
        let circ_cons = MorphRule {
            id: "circ-cons".into(),
            gloss: "PTCP".into(),
            paradigm_class: None,
            weight: 0.0,
            spec: MorphRuleKind::Circumfix {
                prefix: "ge".into(),
                suffix: "t".into(),
                stem_alternations: vo_alt.clone(),
            },
        };
        let circ_vowel = MorphRule {
            id: "circ-vowel".into(),
            gloss: "NMLZ".into(),
            paradigm_class: None,
            weight: 0.0,
            spec: MorphRuleKind::Circumfix {
                prefix: "ke".into(),
                suffix: "an".into(),
                stem_alternations: vo_alt,
            },
        };

        let gating_ana =
            MorphAnalyzer::compile(&[suf_cons, suf_vowel, circ_cons, circ_vowel]).expect("gate");
        let sokak_syn = gating_ana.synthesize("sokak");
        assert!(sokak_syn.iter().any(|s| s.surface == "sokaktan"));
        assert!(!sokak_syn.iter().any(|s| s.surface == "sokağtan"));
        assert!(sokak_syn.iter().any(|s| s.surface == "sokağa"));
        assert!(!sokak_syn.iter().any(|s| s.surface == "gesokağt"));
        assert!(sokak_syn.iter().any(|s| s.surface == "gesokakt"));
        assert!(sokak_syn.iter().any(|s| s.surface == "kesokağan"));
    }
}
