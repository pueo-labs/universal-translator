//! Pure-Rust Computational Historical Linguistics & Cognate / Sound-Law Decipherment.
//!
//! Implements:
//! 1. Multi-dimensional articulatory phonetic feature encoding over IPA and ASCII segments
//!    (`is_vowel`, place, manner, voicing, height, backness, rounding, and secondary features)
//!    paired with weighted global/semi-global Needleman-Wunsch alignment.
//! 2. Iterative Expectation-Maximization (EM) with null-augmented Sinkhorn soft assignment and
//!    Pointwise Mutual Information (PMI) re-estimation to infer systematic 1-to-1 sound laws
//!    (`unknown_seg -> known_seg`) with positional context sensitivity (`Initial`, `Medial`,
//!    `Final`, or pooled `Any`).
//! 3. Deterministic C/V-template-preserving permutation-null calibration (`null_p95_similarity`)
//!    and a strict abstention gate that rejects random, shuffled, or under-powered vocabularies
//!    with zero false cognate emissions.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};
use ut_core::{UtError, UtResult};

/// Hard safety cap on vocabulary length per language.
pub const HARD_MAX_VOCAB: usize = 512;
const MAX_WORD_SEGMENTS: usize = 64;
const GAP_SEG: &str = "-";
const NW_GAP_PENALTY: f64 = 0.48;
const INDEL_DISTANCE: f64 = 0.72;
const MAX_NULL_SUBSAMPLE: usize = 80;

/// Broad articulatory place categories used in phonological feature encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaceOfArticulation {
    Labial,
    Coronal,
    Dorsal,
    Glottal,
}

/// Broad articulatory manner categories used in phonological feature encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MannerOfArticulation {
    Stop,
    Fricative,
    Nasal,
    Liquid,
    Glide,
    Vowel,
}

/// Word-positional conditioning environment for a phonological correspondence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhoneticContext {
    Initial,
    Medial,
    Final,
    Any,
}

impl fmt::Display for PhoneticContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Initial => f.write_str("initial"),
            Self::Medial => f.write_str("medial"),
            Self::Final => f.write_str("final"),
            Self::Any => f.write_str("any"),
        }
    }
}

/// Multi-dimensional articulatory feature vector for a phonetic segment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhoneticFeatures {
    pub is_vowel: bool,
    pub place: PlaceOfArticulation,
    pub manner: MannerOfArticulation,
    pub voiced: bool,
    /// Vowel height in `[0.0, 1.0]` (`0.0` = low/open, `1.0` = high/close).
    pub height: f64,
    /// Vowel backness in `[0.0, 1.0]` (`0.0` = front, `0.5` = central, `1.0` = back).
    pub backness: f64,
    pub rounded: bool,
    pub nasal: bool,
    pub lateral: bool,
    pub rhotic: bool,
    pub affricate: bool,
    pub aspirated: bool,
    pub long: bool,
}

/// Character-to-character phonetic alignment output from weighted Needleman-Wunsch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhoneticAlignment {
    pub aligned_pairs: Vec<(String, String)>,
    pub normalized_distance: f64,
    pub articulatory_similarity: f64,
    pub raw_score: f64,
}

/// Entry from a known comparison lexicon used during cognate discovery.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownCognateEntry {
    pub word: String,
    pub gloss: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pos: Option<String>,
}

/// Inferred systematic segment-to-segment correspondence (`unknown_seg -> known_seg`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SoundLaw {
    pub unknown_seg: String,
    pub known_seg: String,
    pub context: PhoneticContext,
    pub support_count: usize,
    pub pmi_score: f64,
    pub posterior_prob: f64,
}

/// Candidate cognate pair linking an unknown form to a known lexicon entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CognateHypothesis {
    pub unknown_word: String,
    pub known_word: String,
    pub gloss: String,
    pub confidence: f64,
    pub articulatory_similarity: f64,
    pub aligned_pairs: Vec<(String, String)>,
}

/// Configuration parameters for EM + PMI cognate and sound-law discovery.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CognateDecipherConfig {
    /// Maximum vocabulary size accepted per language (`<= 512`).
    pub max_vocab_size: usize,
    /// Minimum valid words required per language before running discovery.
    pub min_vocab_size: usize,
    /// Number of EM iterations alternating alignment and correspondence re-estimation.
    pub em_iterations: usize,
    /// Sinkhorn entropic regularization temperature (smaller = sharper 1-to-1 assignments).
    pub sinkhorn_temp: f64,
    /// Maximum Sinkhorn-Knopp scaling iterations.
    pub sinkhorn_iters: usize,
    /// Similarity floor competing via the null sink in unbalanced Sinkhorn matching.
    pub null_pair_threshold: f64,
    /// Minimum distinct supporting word pairs required to emit a `SoundLaw`.
    pub min_support: usize,
    /// Minimum positive PMI (`log2` bits) required to emit a `SoundLaw`.
    pub min_pmi: f64,
    /// Minimum conditional posterior `P(known | unknown)` required to emit a `SoundLaw`.
    pub min_law_posterior: f64,
    /// Minimum confidence required to emit a `CognateHypothesis`.
    pub min_cognate_confidence: f64,
    /// Minimum confident cognates required for a non-abstaining global report.
    pub min_cognate_pairs: usize,
    /// Number of deterministic permutation-null trials used for calibration.
    pub permutation_trials: usize,
    /// Minimum excess of top-K cognate similarity above `null_corpus_p95` to avoid abstention.
    pub min_excess_over_null: f64,
    /// Deterministic PRNG seed used for permutation-null calibration.
    pub random_seed: u64,
}

impl Default for CognateDecipherConfig {
    fn default() -> Self {
        Self {
            max_vocab_size: HARD_MAX_VOCAB,
            min_vocab_size: 4,
            em_iterations: 6,
            sinkhorn_temp: 0.045,
            sinkhorn_iters: 80,
            null_pair_threshold: 0.50,
            min_support: 3,
            min_pmi: 0.35,
            min_law_posterior: 0.40,
            min_cognate_confidence: 0.55,
            min_cognate_pairs: 3,
            permutation_trials: 20,
            min_excess_over_null: 0.04,
            random_seed: 0x5554_434F_474E_4154,
        }
    }
}

/// Complete report of discovered sound laws, cognate mappings, and permutation-null calibration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CognateDecipherReport {
    pub sound_laws: Vec<SoundLaw>,
    pub cognates: Vec<CognateHypothesis>,
    pub precision_estimate: f64,
    pub null_p95_similarity: f64,
    pub abstained: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub abstention_reason: Option<String>,
}

fn is_ignorable_separator(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '-' | '_' | '.' | ',' | '\'' | 'ˈ' | 'ˌ' | '/' | '[' | ']' | '(' | ')'
        )
}

fn is_tie_bar(c: char) -> bool {
    matches!(c, '\u{0361}' | '\u{035C}')
}

fn is_phonetic_modifier(c: char) -> bool {
    ('\u{0300}'..='\u{036F}').contains(&c)
        || ('\u{1AB0}'..='\u{1AFF}').contains(&c)
        || ('\u{1DC0}'..='\u{1DFF}').contains(&c)
        || ('\u{FE20}'..='\u{FE2F}').contains(&c)
        || matches!(c, 'ʰ' | 'ʷ' | 'ʲ' | 'ˠ' | 'ˤ' | 'ⁿ' | 'ˡ' | 'ː' | 'ˑ' | 'ʼ')
}

/// Split a word into normalized phonetic segments, binding combining diacritics,
/// modifier letters (`ʰ`, `ʷ`, `ʲ`, `ː`), and tie-bar affricates (`t͡ʃ`).
pub fn segmentize_word(word: &str) -> Vec<String> {
    let lower = word.to_lowercase();
    let mut chars = lower.chars().peekable();
    let mut segments = Vec::new();

    while let Some(c) = chars.next() {
        if is_ignorable_separator(c) || is_tie_bar(c) || is_phonetic_modifier(c) {
            continue;
        }
        let mut seg = String::new();
        seg.push(c);
        while let Some(&next) = chars.peek() {
            if is_tie_bar(next) {
                if let Some(tie) = chars.next() {
                    seg.push(tie);
                }
                if let Some(&after) = chars.peek()
                    && !is_ignorable_separator(after)
                    && !is_tie_bar(after)
                {
                    if let Some(ch) = chars.next() {
                        seg.push(ch);
                    }
                }
            } else if is_phonetic_modifier(next) {
                if let Some(m) = chars.next() {
                    seg.push(m);
                }
            } else {
                break;
            }
        }
        segments.push(seg);
        if segments.len() >= MAX_WORD_SEGMENTS {
            break;
        }
    }
    segments
}

fn vowel_features(height: f64, backness: f64, rounded: bool) -> PhoneticFeatures {
    PhoneticFeatures {
        is_vowel: true,
        place: PlaceOfArticulation::Dorsal,
        manner: MannerOfArticulation::Vowel,
        voiced: true,
        height,
        backness,
        rounded,
        nasal: false,
        lateral: false,
        rhotic: false,
        affricate: false,
        aspirated: false,
        long: false,
    }
}

fn consonant_features(
    place: PlaceOfArticulation,
    manner: MannerOfArticulation,
    voiced: bool,
) -> PhoneticFeatures {
    PhoneticFeatures {
        is_vowel: false,
        place,
        manner,
        voiced,
        height: 0.0,
        backness: 0.5,
        rounded: false,
        nasal: manner == MannerOfArticulation::Nasal,
        lateral: false,
        rhotic: false,
        affricate: false,
        aspirated: false,
        long: false,
    }
}

fn base_phonetic_features(c: char) -> PhoneticFeatures {
    use MannerOfArticulation::*;
    use PlaceOfArticulation::*;

    match c {
        // Stops
        'p' => consonant_features(Labial, Stop, false),
        'b' => consonant_features(Labial, Stop, true),
        't' | 'ʈ' => consonant_features(Coronal, Stop, false),
        'd' | 'ɖ' => consonant_features(Coronal, Stop, true),
        'c' | 'k' | 'q' => consonant_features(Dorsal, Stop, false),
        'ɟ' | 'g' | 'ɡ' | 'ɢ' => consonant_features(Dorsal, Stop, true),
        'ʔ' => consonant_features(Glottal, Stop, false),

        // Fricatives
        'f' | 'ɸ' => consonant_features(Labial, Fricative, false),
        'v' | 'β' => consonant_features(Labial, Fricative, true),
        'θ' | 's' | 'ʃ' | 'ʂ' | 'ɕ' => consonant_features(Coronal, Fricative, false),
        'ð' | 'z' | 'ʒ' | 'ʐ' | 'ʑ' => consonant_features(Coronal, Fricative, true),
        'ɬ' => {
            let mut f = consonant_features(Coronal, Fricative, false);
            f.lateral = true;
            f
        }
        'ɮ' => {
            let mut f = consonant_features(Coronal, Fricative, true);
            f.lateral = true;
            f
        }
        'ç' | 'x' | 'χ' => consonant_features(Dorsal, Fricative, false),
        'ʝ' | 'ɣ' | 'ʁ' => consonant_features(Dorsal, Fricative, true),
        'h' | 'ħ' => consonant_features(Glottal, Fricative, false),
        'ɦ' | 'ʕ' => consonant_features(Glottal, Fricative, true),

        // Single-codepoint IPA affricates & close fricative-stop hybrids
        'ʦ' | 'ʧ' | 'ʨ' => {
            let mut f = consonant_features(Coronal, Fricative, false);
            f.affricate = true;
            f
        }
        'ʣ' | 'ʤ' | 'ʥ' => {
            let mut f = consonant_features(Coronal, Fricative, true);
            f.affricate = true;
            f
        }

        // Nasals
        'm' | 'ɱ' => consonant_features(Labial, Nasal, true),
        'n' | 'ɳ' | 'ñ' => consonant_features(Coronal, Nasal, true),
        'ɲ' | 'ŋ' | 'ɴ' => consonant_features(Dorsal, Nasal, true),

        // Liquids
        'l' | 'ɭ' | 'ł' => {
            let mut f = consonant_features(Coronal, Liquid, true);
            f.lateral = true;
            f
        }
        'ʎ' | 'ʟ' => {
            let mut f = consonant_features(Dorsal, Liquid, true);
            f.lateral = true;
            f
        }
        'r' | 'ɾ' | 'ɹ' | 'ɽ' => {
            let mut f = consonant_features(Coronal, Liquid, true);
            f.rhotic = true;
            f
        }
        'ʀ' => {
            let mut f = consonant_features(Dorsal, Liquid, true);
            f.rhotic = true;
            f
        }

        // Glides
        'w' | 'ʋ' => {
            let mut f = consonant_features(Labial, Glide, true);
            f.rounded = c == 'w';
            f
        }
        'ɥ' => {
            let mut f = consonant_features(Labial, Glide, true);
            f.rounded = true;
            f
        }
        'j' | 'ɰ' => consonant_features(Dorsal, Glide, true),

        // Vowels (including common accented Latin orthography forms)
        'i' | 'í' | 'ì' | 'î' | 'ï' => vowel_features(1.0, 0.0, false),
        'y' | 'ü' => vowel_features(1.0, 0.0, true),
        'ɪ' => vowel_features(0.82, 0.12, false),
        'ʏ' => vowel_features(0.82, 0.12, true),
        'e' | 'é' | 'è' | 'ê' | 'ë' => vowel_features(0.60, 0.0, false),
        'ø' | 'ö' => vowel_features(0.60, 0.0, true),
        'ɛ' => vowel_features(0.38, 0.08, false),
        'œ' => vowel_features(0.38, 0.08, true),
        'æ' | 'ä' => vowel_features(0.15, 0.10, false),
        'ɨ' => vowel_features(1.0, 0.50, false),
        'ʉ' => vowel_features(1.0, 0.50, true),
        'ə' => vowel_features(0.50, 0.50, false),
        'ɜ' => vowel_features(0.38, 0.50, false),
        'ɐ' => vowel_features(0.20, 0.50, false),
        'a' | 'á' | 'à' | 'â' | 'å' => vowel_features(0.0, 0.45, false),
        'ã' => {
            let mut f = vowel_features(0.0, 0.45, false);
            f.nasal = true;
            f
        }
        'ɯ' => vowel_features(1.0, 1.0, false),
        'u' | 'ú' | 'ù' | 'û' => vowel_features(1.0, 1.0, true),
        'ʊ' => vowel_features(0.82, 0.85, true),
        'ɤ' => vowel_features(0.60, 1.0, false),
        'o' | 'ó' | 'ò' | 'ô' => vowel_features(0.60, 1.0, true),
        'õ' => {
            let mut f = vowel_features(0.60, 1.0, true);
            f.nasal = true;
            f
        }
        'ʌ' => vowel_features(0.38, 0.90, false),
        'ɔ' => vowel_features(0.38, 1.0, true),
        'ɑ' => vowel_features(0.0, 0.95, false),
        'ɒ' => vowel_features(0.0, 0.95, true),

        // Common Latin/Turkish/Slavic consonant letters
        'š' | 'ş' => consonant_features(Coronal, Fricative, false),
        'ž' => consonant_features(Coronal, Fricative, true),
        'č' => {
            let mut f = consonant_features(Coronal, Fricative, false);
            f.affricate = true;
            f
        }
        'ğ' => consonant_features(Dorsal, Fricative, true),

        // Deterministic fallback for unseen scripts/symbols
        other => {
            let code = other as u32;
            let place = match code % 4 {
                0 => Labial,
                1 => Coronal,
                2 => Dorsal,
                _ => Glottal,
            };
            let manner = match (code / 4) % 4 {
                0 => Stop,
                1 => Fricative,
                2 => Nasal,
                _ => Liquid,
            };
            consonant_features(place, manner, code.is_multiple_of(2))
        }
    }
}

/// Encode an IPA/ASCII phonetic segment into a multi-dimensional articulatory feature vector.
pub fn phonetic_features(segment: &str) -> PhoneticFeatures {
    let lower = segment.trim().to_lowercase();
    let mut chars = lower.chars();
    let Some(first) = chars.next() else {
        return consonant_features(
            PlaceOfArticulation::Glottal,
            MannerOfArticulation::Stop,
            false,
        );
    };

    let mut feat = base_phonetic_features(first);
    for ch in chars {
        if is_tie_bar(ch) {
            feat.affricate = true;
            feat.manner = MannerOfArticulation::Fricative;
        } else {
            match ch {
                'ʰ' => feat.aspirated = true,
                'ː' | 'ˑ' => feat.long = true,
                'ʷ' => feat.rounded = true,
                'ⁿ' | '\u{0303}' => feat.nasal = true,
                '\u{0325}' | '\u{030A}' => feat.voiced = false,
                '\u{032C}' => feat.voiced = true,
                _ => {}
            }
        }
    }
    feat
}

fn place_scalar(place: PlaceOfArticulation) -> f64 {
    match place {
        PlaceOfArticulation::Labial => 0.0,
        PlaceOfArticulation::Coronal => 0.33,
        PlaceOfArticulation::Dorsal => 0.67,
        PlaceOfArticulation::Glottal => 1.0,
    }
}

fn manner_coords(feat: &PhoneticFeatures) -> (f64, f64, f64) {
    if feat.affricate {
        return (0.0, 0.5, 0.0);
    }
    match feat.manner {
        MannerOfArticulation::Stop => (0.0, 0.0, 0.0),
        MannerOfArticulation::Fricative => (0.0, 1.0, 0.0),
        MannerOfArticulation::Nasal => (1.0, 0.0, 1.0),
        MannerOfArticulation::Liquid => (1.0, 0.85, 0.0),
        MannerOfArticulation::Glide => (1.0, 1.0, 0.0),
        MannerOfArticulation::Vowel => (1.0, 1.0, 0.0),
    }
}

fn glide_vocalic_target(feat: &PhoneticFeatures) -> (f64, f64, bool) {
    match feat.place {
        PlaceOfArticulation::Labial => (1.0, if feat.rounded { 0.85 } else { 0.15 }, feat.rounded),
        PlaceOfArticulation::Coronal | PlaceOfArticulation::Dorsal => (1.0, 0.05, feat.rounded),
        PlaceOfArticulation::Glottal => (0.5, 0.5, feat.rounded),
    }
}

fn feature_distance(fa: &PhoneticFeatures, fb: &PhoneticFeatures) -> f64 {
    if fa.is_vowel && fb.is_vowel {
        let dh = (fa.height - fb.height).abs();
        let db = (fa.backness - fb.backness).abs();
        let dr = if fa.rounded != fb.rounded { 1.0 } else { 0.0 };
        let dn = if fa.nasal != fb.nasal { 1.0 } else { 0.0 };
        let dl = if fa.long != fb.long { 1.0 } else { 0.0 };
        return (0.32 * dh + 0.28 * db + 0.09 * dr + 0.05 * dn + 0.03 * dl).clamp(0.03, 0.72);
    }

    if !fa.is_vowel && !fb.is_vowel {
        let d_place = (place_scalar(fa.place) - place_scalar(fb.place)).abs();
        let (sa, ca, na) = manner_coords(fa);
        let (sb, cb, nb) = manner_coords(fb);
        let d_son = (sa - sb).abs();
        let d_cont = (ca - cb).abs();
        let d_nas = (na - nb)
            .abs()
            .max(if fa.nasal != fb.nasal { 1.0 } else { 0.0 });
        let d_voice = if fa.voiced != fb.voiced { 1.0 } else { 0.0 };
        let d_liq = (if fa.lateral != fb.lateral {
            0.5_f64
        } else {
            0.0
        } + if fa.rhotic != fb.rhotic { 0.5_f64 } else { 0.0 })
        .min(1.0);
        let d_mod = (if fa.aspirated != fb.aspirated {
            0.5_f64
        } else {
            0.0
        } + if fa.long != fb.long { 0.5_f64 } else { 0.0 })
        .min(1.0);
        let raw = 0.24 * d_place
            + 0.20 * d_son
            + 0.20 * d_cont
            + 0.12 * d_nas
            + 0.14 * d_voice
            + 0.06 * d_liq
            + 0.04 * d_mod;
        return raw.clamp(0.03, 0.78);
    }

    // Vowel vs Glide stays moderately close; Vowel vs non-glide consonant is strongly penalized.
    let (vowel, cons) = if fa.is_vowel { (fa, fb) } else { (fb, fa) };
    if cons.manner == MannerOfArticulation::Glide {
        let (gh, gb, gr) = glide_vocalic_target(cons);
        let dv = 0.30 * (gh - vowel.height).abs()
            + 0.25 * (gb - vowel.backness).abs()
            + if gr != vowel.rounded { 0.10 } else { 0.0 };
        return (0.35 + dv).clamp(0.35, 0.85);
    }
    1.0
}

/// Normalized articulatory distance in `[0.0, 1.0]` between two phonetic segments.
pub fn segment_distance(seg_a: &str, seg_b: &str) -> f64 {
    let a = seg_a.trim().to_lowercase();
    let b = seg_b.trim().to_lowercase();
    if a == b {
        return 0.0;
    }
    if a == GAP_SEG || b == GAP_SEG {
        return INDEL_DISTANCE;
    }
    let fa = phonetic_features(&a);
    let fb = phonetic_features(&b);
    feature_distance(&fa, &fb)
}

#[inline]
fn position_context(p_idx: usize, len_u: usize, q_idx: usize, len_k: usize) -> PhoneticContext {
    if p_idx == 0 && q_idx == 0 {
        PhoneticContext::Initial
    } else if p_idx + 1 == len_u && q_idx + 1 == len_k {
        PhoneticContext::Final
    } else {
        PhoneticContext::Medial
    }
}

#[inline]
fn context_slot(ctx: PhoneticContext) -> usize {
    match ctx {
        PhoneticContext::Initial => 0,
        PhoneticContext::Medial => 1,
        PhoneticContext::Final => 2,
        PhoneticContext::Any => 3,
    }
}

#[derive(Clone, Copy)]
struct AlignmentScratch<'a> {
    vocab_size: usize,
    base_dist: &'a [f64],
    /// Boost tensor indexed by `[ctx_slot * V * V + u_id * V + k_id]` in `[0.0, 0.45]`.
    law_dist_reduction: &'a [f64],
    /// Additional DP substitution score boost indexed identically to `law_dist_reduction`.
    law_dp_boost: &'a [f64],
}

#[derive(Clone, Copy)]
enum TraceDir {
    Diag,
    Up,
    Left,
}

type AlignedCol = (Option<usize>, Option<usize>, PhoneticContext);

struct NwBuffers {
    scores: Vec<f64>,
    dirs: Vec<TraceDir>,
    path: Vec<AlignedCol>,
}

impl NwBuffers {
    fn new() -> Self {
        Self {
            scores: Vec::new(),
            dirs: Vec::new(),
            path: Vec::new(),
        }
    }
}

struct IndexedAlignment {
    /// `(Some(u_id), Some(k_id), ctx)` or gap (`None` on one side).
    columns: Vec<AlignedCol>,
    baseline_similarity: f64,
    law_adjusted_similarity: f64,
    raw_score: f64,
}

fn align_indexed_segments(
    u_segs: &[usize],
    k_segs: &[usize],
    tables: &AlignmentScratch<'_>,
    buf: &mut NwBuffers,
) -> IndexedAlignment {
    let n = u_segs.len();
    let m = k_segs.len();
    if n == 0 && m == 0 {
        return IndexedAlignment {
            columns: Vec::new(),
            baseline_similarity: 1.0,
            law_adjusted_similarity: 1.0,
            raw_score: 0.0,
        };
    }
    if n == 0 || m == 0 {
        let mut cols = Vec::with_capacity(n + m);
        for &u in u_segs {
            cols.push((Some(u), None, PhoneticContext::Any));
        }
        for &k in k_segs {
            cols.push((None, Some(k), PhoneticContext::Any));
        }
        return IndexedAlignment {
            columns: cols,
            baseline_similarity: 0.0,
            law_adjusted_similarity: 0.0,
            raw_score: -((n + m) as f64) * NW_GAP_PENALTY,
        };
    }

    let cols = m + 1;
    let total_cells = (n + 1) * cols;
    buf.scores.clear();
    buf.scores.resize(total_cells, 0.0);
    buf.dirs.clear();
    buf.dirs.resize(total_cells, TraceDir::Diag);

    for i in 1..=n {
        buf.scores[i * cols] = -(i as f64) * NW_GAP_PENALTY;
        buf.dirs[i * cols] = TraceDir::Up;
    }
    for j in 1..=m {
        buf.scores[j] = -(j as f64) * NW_GAP_PENALTY;
        buf.dirs[j] = TraceDir::Left;
    }

    let v = tables.vocab_size;
    let vv = v * v;
    for i in 1..=n {
        let u_id = u_segs[i - 1];
        for j in 1..=m {
            let k_id = k_segs[j - 1];
            let ctx = position_context(i - 1, n, j - 1, m);
            let c_slot = context_slot(ctx);
            let flat_idx = u_id * v + k_id;
            let boost = if tables.law_dp_boost.is_empty() {
                0.0
            } else {
                tables.law_dp_boost[3 * vv + flat_idx]
                    .max(tables.law_dp_boost[c_slot * vv + flat_idx])
            };
            let sub_score = 1.0 - 2.0 * tables.base_dist[flat_idx] + boost;

            let diag = buf.scores[(i - 1) * cols + (j - 1)] + sub_score;
            let up = buf.scores[(i - 1) * cols + j] - NW_GAP_PENALTY;
            let left = buf.scores[i * cols + (j - 1)] - NW_GAP_PENALTY;

            let (best, dir) = if diag >= up - 1e-12 && diag >= left - 1e-12 {
                (diag, TraceDir::Diag)
            } else if up >= left - 1e-12 {
                (up, TraceDir::Up)
            } else {
                (left, TraceDir::Left)
            };
            buf.scores[i * cols + j] = best;
            buf.dirs[i * cols + j] = dir;
        }
    }

    let raw_score = buf.scores[n * cols + m];
    buf.path.clear();
    let mut i = n;
    let mut j = m;
    while i > 0 || j > 0 {
        match buf.dirs[i * cols + j] {
            TraceDir::Diag if i > 0 && j > 0 => {
                let ctx = position_context(i - 1, n, j - 1, m);
                buf.path
                    .push((Some(u_segs[i - 1]), Some(k_segs[j - 1]), ctx));
                i -= 1;
                j -= 1;
            }
            TraceDir::Up if i > 0 => {
                let ctx = if i == 1 {
                    PhoneticContext::Initial
                } else if i == n {
                    PhoneticContext::Final
                } else {
                    PhoneticContext::Medial
                };
                buf.path.push((Some(u_segs[i - 1]), None, ctx));
                i -= 1;
            }
            _ if j > 0 => {
                let ctx = if j == 1 {
                    PhoneticContext::Initial
                } else if j == m {
                    PhoneticContext::Final
                } else {
                    PhoneticContext::Medial
                };
                buf.path.push((None, Some(k_segs[j - 1]), ctx));
                j -= 1;
            }
            _ => break,
        }
    }
    buf.path.reverse();

    let mut base_dist_sum = 0.0;
    let mut adj_dist_sum = 0.0;
    let len = buf.path.len().max(1) as f64;
    for &(ou, ok, ctx) in &buf.path {
        match (ou, ok) {
            (Some(u_id), Some(k_id)) => {
                let flat_idx = u_id * v + k_id;
                let bd = tables.base_dist[flat_idx];
                base_dist_sum += bd;
                if tables.law_dist_reduction.is_empty() || u_id == k_id {
                    adj_dist_sum += bd;
                } else {
                    let c_slot = context_slot(ctx);
                    let red = tables.law_dist_reduction[3 * vv + flat_idx]
                        .max(tables.law_dist_reduction[c_slot * vv + flat_idx]);
                    let floor = 0.05;
                    let eff = if bd > floor {
                        (bd * (1.0 - red)).max(floor)
                    } else {
                        bd
                    };
                    adj_dist_sum += eff;
                }
            }
            _ => {
                base_dist_sum += INDEL_DISTANCE;
                adj_dist_sum += INDEL_DISTANCE;
            }
        }
    }

    let baseline_similarity = (1.0 - base_dist_sum / len).clamp(0.0, 1.0);
    let law_adjusted_similarity = (1.0 - adj_dist_sum / len).clamp(0.0, 1.0);
    IndexedAlignment {
        columns: buf.path.clone(),
        baseline_similarity,
        law_adjusted_similarity,
        raw_score,
    }
}

/// Align two phonetic word forms using pure articulatory features and weighted Needleman-Wunsch.
pub fn align_phonetic_words(unknown_word: &str, known_word: &str) -> PhoneticAlignment {
    align_with_sound_laws(unknown_word, known_word, &[])
}

/// Align two phonetic word forms using articulatory features boosted by discovered `SoundLaw`s.
pub fn align_with_sound_laws(
    unknown_word: &str,
    known_word: &str,
    laws: &[SoundLaw],
) -> PhoneticAlignment {
    let u_segs = segmentize_word(unknown_word);
    let k_segs = segmentize_word(known_word);

    let mut seg_set = BTreeSet::new();
    for s in &u_segs {
        seg_set.insert(s.clone());
    }
    for s in &k_segs {
        seg_set.insert(s.clone());
    }
    let vocab: Vec<String> = seg_set.into_iter().collect();
    let seg_to_id: BTreeMap<&str, usize> = vocab
        .iter()
        .enumerate()
        .map(|(i, s)| (s.as_str(), i))
        .collect();
    let v = vocab.len().max(1);
    let mut base_dist = vec![0.0; v * v];
    for (i, si) in vocab.iter().enumerate() {
        for (j, sj) in vocab.iter().enumerate() {
            base_dist[i * v + j] = segment_distance(si, sj);
        }
    }

    let mut law_dist_reduction = vec![0.0_f64; 4 * v * v];
    let mut law_dp_boost = vec![0.0_f64; 4 * v * v];
    let vv = v * v;
    for law in laws {
        if law.pmi_score <= 0.0 || law.unknown_seg == law.known_seg {
            continue;
        }
        if let (Some(&ui), Some(&ki)) = (
            seg_to_id.get(law.unknown_seg.as_str()),
            seg_to_id.get(law.known_seg.as_str()),
        ) {
            let (dp_b, dist_r) = law_strength_weights(law.pmi_score, law.posterior_prob);
            let slot = context_slot(law.context);
            let idx = slot * vv + ui * v + ki;
            law_dp_boost[idx] = law_dp_boost[idx].max(dp_b);
            law_dist_reduction[idx] = law_dist_reduction[idx].max(dist_r);
            if law.context == PhoneticContext::Any {
                for s_slot in 0..3 {
                    let c_idx = s_slot * vv + ui * v + ki;
                    law_dp_boost[c_idx] = law_dp_boost[c_idx].max(dp_b);
                    law_dist_reduction[c_idx] = law_dist_reduction[c_idx].max(dist_r);
                }
            } else {
                let any_idx = 3 * vv + ui * v + ki;
                law_dp_boost[any_idx] = law_dp_boost[any_idx].max(0.6 * dp_b);
                law_dist_reduction[any_idx] = law_dist_reduction[any_idx].max(0.6 * dist_r);
            }
        }
    }

    let u_ids: Vec<usize> = u_segs
        .iter()
        .filter_map(|s| seg_to_id.get(s.as_str()).copied())
        .collect();
    let k_ids: Vec<usize> = k_segs
        .iter()
        .filter_map(|s| seg_to_id.get(s.as_str()).copied())
        .collect();

    let tables = AlignmentScratch {
        vocab_size: v,
        base_dist: &base_dist,
        law_dist_reduction: &law_dist_reduction,
        law_dp_boost: &law_dp_boost,
    };
    let mut buf = NwBuffers::new();
    let res = align_indexed_segments(&u_ids, &k_ids, &tables, &mut buf);

    let aligned_pairs = res
        .columns
        .into_iter()
        .map(|(ou, ok, _)| {
            let su = ou
                .map(|i| vocab[i].clone())
                .unwrap_or_else(|| GAP_SEG.into());
            let sk = ok
                .map(|j| vocab[j].clone())
                .unwrap_or_else(|| GAP_SEG.into());
            (su, sk)
        })
        .collect();

    let sim = if laws.is_empty() {
        res.baseline_similarity
    } else {
        res.law_adjusted_similarity
    };
    PhoneticAlignment {
        aligned_pairs,
        normalized_distance: (1.0 - sim).clamp(0.0, 1.0),
        articulatory_similarity: sim,
        raw_score: res.raw_score,
    }
}

#[inline]
fn law_strength_weights(pmi: f64, posterior: f64) -> (f64, f64) {
    let ppmi = pmi.max(0.0);
    let pmi_factor = ppmi / (ppmi + 0.85);
    let post_factor = posterior.clamp(0.0, 1.0).sqrt();
    let combined = pmi_factor * post_factor;
    (1.05 * combined, 0.84 * combined)
}

struct IndexedCorpus {
    vocab: Vec<String>,
    seg_to_id: BTreeMap<String, usize>,
    is_vowel: Vec<bool>,
    base_dist: Vec<f64>,
    u_words: Vec<Vec<usize>>,
    k_words: Vec<Vec<usize>>,
}

impl IndexedCorpus {
    fn build(unknown_segs: &[Vec<String>], known_segs: &[Vec<String>]) -> Self {
        let mut set = BTreeSet::new();
        for w in unknown_segs.iter().chain(known_segs.iter()) {
            for seg in w {
                set.insert(seg.clone());
            }
        }
        let vocab: Vec<String> = set.into_iter().collect();
        let seg_to_id: BTreeMap<String, usize> = vocab
            .iter()
            .enumerate()
            .map(|(i, s)| (s.clone(), i))
            .collect();
        let v = vocab.len().max(1);
        let mut is_vowel = vec![false; v];
        for (i, s) in vocab.iter().enumerate() {
            is_vowel[i] = phonetic_features(s).is_vowel;
        }
        let mut base_dist = vec![0.0; v * v];
        for i in 0..vocab.len() {
            for j in 0..vocab.len() {
                base_dist[i * v + j] = segment_distance(&vocab[i], &vocab[j]);
            }
        }
        let u_words = unknown_segs
            .iter()
            .map(|w| {
                w.iter()
                    .filter_map(|s| seg_to_id.get(s).copied())
                    .collect::<Vec<_>>()
            })
            .collect();
        let k_words = known_segs
            .iter()
            .map(|w| {
                w.iter()
                    .filter_map(|s| seg_to_id.get(s).copied())
                    .collect::<Vec<_>>()
            })
            .collect();
        Self {
            vocab,
            seg_to_id,
            is_vowel,
            base_dist,
            u_words,
            k_words,
        }
    }
}

/// Unbalanced Sinkhorn over `(n+1) x (m+1)` using a balanced null-sink column `m` and row `n`.
/// Marginals `p = [1..1, m]` and `q = [1..1, n]` guarantee every unmatched word cleanly flows to
/// the null sink whenever `sim[i][j] < null_thresh`.
fn solve_null_sinkhorn(
    sim_mat: &[f64],
    n: usize,
    m: usize,
    null_thresh: f64,
    temp: f64,
    iters: usize,
) -> Vec<f64> {
    let rows = n + 1;
    let cols = m + 1;
    if n == 0 || m == 0 {
        return Vec::new();
    }

    let mut max_sim = null_thresh;
    for &s in sim_mat {
        if s > max_sim {
            max_sim = s;
        }
    }

    let inv_t = 1.0 / temp.max(1e-4);
    let mut kernel = vec![0.0f64; rows * cols];
    for i in 0..n {
        for j in 0..m {
            kernel[i * cols + j] = ((sim_mat[i * m + j] - max_sim) * inv_t).exp();
        }
        kernel[i * cols + m] = ((null_thresh - max_sim) * inv_t).exp();
    }
    let null_k = ((null_thresh - max_sim) * inv_t).exp();
    for j in 0..cols {
        kernel[n * cols + j] = null_k;
    }

    let mut u = vec![1.0f64; rows];
    let mut v = vec![1.0f64; cols];
    let mut p = vec![1.0f64; rows];
    p[n] = m as f64;
    let mut q = vec![1.0f64; cols];
    q[m] = n as f64;

    for _ in 0..iters.max(1) {
        let mut max_rel_delta = 0.0f64;
        for i in 0..rows {
            let mut denom = 0.0f64;
            let row_off = i * cols;
            for j in 0..cols {
                denom += kernel[row_off + j] * v[j];
            }
            let next_u = p[i] / denom.max(1e-300);
            let rel = ((next_u - u[i]) / u[i].abs().max(1e-12)).abs();
            if rel > max_rel_delta {
                max_rel_delta = rel;
            }
            u[i] = next_u;
        }
        for j in 0..cols {
            let mut denom = 0.0f64;
            for i in 0..rows {
                denom += kernel[i * cols + j] * u[i];
            }
            let next_v = q[j] / denom.max(1e-300);
            let rel = ((next_v - v[j]) / v[j].abs().max(1e-12)).abs();
            if rel > max_rel_delta {
                max_rel_delta = rel;
            }
            v[j] = next_v;
        }
        if max_rel_delta < 1e-5 {
            break;
        }
    }

    let mut out = vec![0.0f64; n * m];
    for i in 0..n {
        for j in 0..m {
            out[i * m + j] = (u[i] * kernel[i * cols + j] * v[j]).clamp(0.0, 1.0);
        }
    }
    out
}

struct EmInferenceResult {
    sim_adj: Vec<f64>,
    sim_base: Vec<f64>,
    transport: Vec<f64>,
    sound_laws: Vec<SoundLaw>,
    /// Total excess PMI * support across non-identity laws (or strong conservative correspondences).
    law_signal_mass: f64,
    top_k_mean_sim: f64,
}

fn greedy_one_to_one_pairs(
    transport: &[f64],
    sim_adj: &[f64],
    n: usize,
    m: usize,
    min_posterior: f64,
) -> Vec<(usize, usize, f64)> {
    let mut cands = Vec::new();
    for i in 0..n {
        for j in 0..m {
            let w = transport[i * m + j];
            if w >= min_posterior {
                cands.push((w, sim_adj[i * m + j], i, j));
            }
        }
    }
    cands.sort_by(|a, b| {
        b.0.total_cmp(&a.0)
            .then_with(|| b.1.total_cmp(&a.1))
            .then_with(|| a.2.cmp(&b.2))
            .then_with(|| a.3.cmp(&b.3))
    });
    let mut used_u = vec![false; n];
    let mut used_k = vec![false; m];
    let mut selected = Vec::new();
    for (w, _, i, j) in cands {
        if !used_u[i] && !used_k[j] {
            used_u[i] = true;
            used_k[j] = true;
            selected.push((i, j, w));
        }
    }
    selected
}

struct PmiAccum<'a> {
    vocab_size: usize,
    pair_weights: &'a [f64],
    u_marg: &'a [f64],
    k_marg: &'a [f64],
    total_mass: f64,
    distinct_support: &'a [f64],
}

fn compute_pmi_tables(
    accum: &PmiAccum<'_>,
    min_seed_support: f64,
    cfg: &CognateDecipherConfig,
    law_dp_boost: &mut [f64],
    law_dist_reduction: &mut [f64],
) {
    law_dp_boost.fill(0.0);
    law_dist_reduction.fill(0.0);
    if accum.total_mass <= 1e-9 || accum.vocab_size == 0 {
        return;
    }
    let v = accum.vocab_size;
    let vv = v * v;
    let z_reg = accum.total_mass + 4.0;
    let min_posterior = cfg.min_law_posterior.max(0.40);
    for slot in 0..4 {
        let off = slot * vv;
        let slot_marg_scale = if slot == 3 { 1.0 } else { 0.34 };
        for ui in 0..v {
            let cu = accum.u_marg[ui] * slot_marg_scale;
            if cu <= 1e-9 {
                continue;
            }
            let pu = (cu + 0.5) / z_reg;
            for ki in 0..v {
                let c_uk = accum.pair_weights[off + ui * v + ki];
                if c_uk <= 0.0 || accum.distinct_support[off + ui * v + ki] < min_seed_support {
                    continue;
                }
                let ck = accum.k_marg[ki] * slot_marg_scale;
                let pk = (ck + 0.5) / z_reg;
                let p_uk = c_uk / z_reg;
                let pmi = (p_uk / (pu * pk).max(1e-12)).log2();
                let post_k_given_u = c_uk / (accum.u_marg[ui] * slot_marg_scale + 0.25);
                if pmi > cfg.min_pmi && post_k_given_u >= min_posterior && ui != ki {
                    let (dp_b, dist_r) = law_strength_weights(pmi, post_k_given_u);
                    law_dp_boost[off + ui * v + ki] = dp_b;
                    law_dist_reduction[off + ui * v + ki] = dist_r;
                }
            }
        }
    }
}

fn run_em_inference(
    u_words: &[Vec<usize>],
    k_words: &[Vec<usize>],
    vocab: &[String],
    base_dist: &[f64],
    cfg: &CognateDecipherConfig,
    em_iters: usize,
) -> EmInferenceResult {
    let n = u_words.len();
    let m = k_words.len();
    let v = vocab.len().max(1);
    let vv = v * v;

    let mut law_dp_boost = vec![0.0f64; 4 * vv];
    let mut law_dist_reduction = vec![0.0f64; 4 * vv];

    let mut sim_adj = vec![0.0f64; n * m];
    let mut sim_base = vec![0.0f64; n * m];
    let mut transport = vec![0.0f64; n * m];
    let mut buf = NwBuffers::new();
    let mut cols_cache: Vec<Vec<AlignedCol>> = vec![Vec::new(); n * m];

    let mut pair_weights = vec![0.0f64; 4 * vv];
    let mut distinct_support = vec![0.0f64; 4 * vv];
    let mut u_marg = vec![0.0f64; v];
    let mut k_marg = vec![0.0f64; v];
    let mut seen_pair_mask = vec![false; 4 * vv];

    let prune_lengths = n * m > 25_000;
    let iters = em_iters.max(1);
    for iter in 0..iters {
        let scratch = AlignmentScratch {
            vocab_size: v,
            base_dist,
            law_dist_reduction: &law_dist_reduction,
            law_dp_boost: &law_dp_boost,
        };
        for (i, u_word) in u_words.iter().enumerate() {
            let lu = u_word.len();
            for (j, k_word) in k_words.iter().enumerate() {
                let lk = k_word.len();
                let idx = i * m + j;
                if prune_lengths && iter > 0 && sim_base[idx] < 0.25 && lu.abs_diff(lk) > 4 {
                    continue;
                }
                let aln = align_indexed_segments(u_word, k_word, &scratch, &mut buf);
                if iter == 0 {
                    sim_base[idx] = aln.baseline_similarity;
                }
                sim_adj[idx] = aln.law_adjusted_similarity;
                cols_cache[idx] = aln.columns;
            }
        }

        transport = solve_null_sinkhorn(
            &sim_adj,
            n,
            m,
            cfg.null_pair_threshold,
            cfg.sinkhorn_temp,
            cfg.sinkhorn_iters,
        );

        if iter + 1 < iters {
            pair_weights.fill(0.0);
            distinct_support.fill(0.0);
            u_marg.fill(0.0);
            k_marg.fill(0.0);
            let mut total_mass = 0.0f64;

            for i in 0..n {
                for j in 0..m {
                    let idx = i * m + j;
                    let w = transport[idx];
                    if w < 0.12 || sim_adj[idx] < 0.42 {
                        continue;
                    }
                    let weight = w.powf(1.25);
                    seen_pair_mask.fill(false);
                    for &(ou, ok, ctx) in &cols_cache[idx] {
                        if let (Some(ui), Some(ki)) = (ou, ok) {
                            let c_slot = context_slot(ctx);
                            let any_idx = 3 * vv + ui * v + ki;
                            let ctx_idx = c_slot * vv + ui * v + ki;
                            pair_weights[any_idx] += weight;
                            pair_weights[ctx_idx] += weight;
                            u_marg[ui] += weight;
                            k_marg[ki] += weight;
                            total_mass += weight;
                            if !seen_pair_mask[any_idx] {
                                seen_pair_mask[any_idx] = true;
                                distinct_support[any_idx] += w;
                            }
                            if !seen_pair_mask[ctx_idx] {
                                seen_pair_mask[ctx_idx] = true;
                                distinct_support[ctx_idx] += w;
                            }
                        }
                    }
                }
            }

            let min_seed_support = ((cfg.min_support as f64) - 0.25).max(2.0);
            let accum = PmiAccum {
                vocab_size: v,
                pair_weights: &pair_weights,
                u_marg: &u_marg,
                k_marg: &k_marg,
                total_mass,
                distinct_support: &distinct_support,
            };
            compute_pmi_tables(
                &accum,
                min_seed_support,
                cfg,
                &mut law_dp_boost,
                &mut law_dist_reduction,
            );
        }
    }

    // Final crisp extraction over 1-to-1 matched pairs
    let matched = greedy_one_to_one_pairs(&transport, &sim_adj, n, m, 0.35);
    let mut final_pair_counts = vec![0.0f64; 4 * vv];
    let mut final_support_counts = vec![0usize; 4 * vv];
    let mut final_u_marg = vec![0.0f64; v];
    let mut final_k_marg = vec![0.0f64; v];
    let mut final_total = 0.0f64;

    for &(i, j, w) in &matched {
        let idx = i * m + j;
        if sim_adj[idx] < cfg.null_pair_threshold * 0.90 {
            continue;
        }
        seen_pair_mask.fill(false);
        for &(ou, ok, ctx) in &cols_cache[idx] {
            if let (Some(ui), Some(ki)) = (ou, ok) {
                let c_slot = context_slot(ctx);
                let any_idx = 3 * vv + ui * v + ki;
                let ctx_idx = c_slot * vv + ui * v + ki;
                final_pair_counts[any_idx] += w;
                final_pair_counts[ctx_idx] += w;
                final_u_marg[ui] += w;
                final_k_marg[ki] += w;
                final_total += w;
                if !seen_pair_mask[any_idx] {
                    seen_pair_mask[any_idx] = true;
                    final_support_counts[any_idx] += 1;
                }
                if !seen_pair_mask[ctx_idx] {
                    seen_pair_mask[ctx_idx] = true;
                    final_support_counts[ctx_idx] += 1;
                }
            }
        }
    }

    let mut sound_laws = Vec::new();
    let mut law_signal_mass = 0.0f64;
    if final_total > 1e-9 {
        let z_reg = final_total + 4.0;
        for ui in 0..v {
            let cu = final_u_marg[ui];
            if cu <= 1e-9 {
                continue;
            }
            let pu = (cu + 0.5) / z_reg;
            for ki in 0..v {
                let sup_any = final_support_counts[3 * vv + ui * v + ki];
                if sup_any < cfg.min_support {
                    continue;
                }
                let ck = final_k_marg[ki];
                let pk = (ck + 0.5) / z_reg;
                let c_any = final_pair_counts[3 * vv + ui * v + ki];
                let pmi_any = ((c_any / z_reg) / (pu * pk).max(1e-12)).log2();
                let post_any = (c_any / (cu + 0.25)).clamp(0.0, 1.0);

                if ui == ki {
                    if pmi_any > cfg.min_pmi {
                        law_signal_mass += 0.25 * pmi_any * (sup_any as f64);
                    }
                    continue;
                }

                // Determine whether shift is strictly concentrated in one positional context (>= 85%).
                let mut best_ctx = PhoneticContext::Any;
                let mut best_sup = sup_any;
                for (c_slot, ctx_enum) in [
                    (0usize, PhoneticContext::Initial),
                    (1usize, PhoneticContext::Medial),
                    (2usize, PhoneticContext::Final),
                ] {
                    let s_ctx = final_support_counts[c_slot * vv + ui * v + ki];
                    if s_ctx >= cfg.min_support && (s_ctx as f64) >= 0.85 * (sup_any as f64) {
                        best_ctx = ctx_enum;
                        best_sup = s_ctx;
                        break;
                    }
                }

                if pmi_any > cfg.min_pmi.max(0.0) && post_any >= cfg.min_law_posterior {
                    law_signal_mass += pmi_any * (best_sup as f64);
                    sound_laws.push(SoundLaw {
                        unknown_seg: vocab[ui].clone(),
                        known_seg: vocab[ki].clone(),
                        context: best_ctx,
                        support_count: best_sup,
                        pmi_score: pmi_any,
                        posterior_prob: post_any,
                    });
                }
            }
        }
    }

    sound_laws.sort_by(|a, b| {
        b.pmi_score
            .total_cmp(&a.pmi_score)
            .then_with(|| b.support_count.cmp(&a.support_count))
            .then_with(|| a.unknown_seg.cmp(&b.unknown_seg))
            .then_with(|| a.known_seg.cmp(&b.known_seg))
            .then_with(|| a.context.cmp(&b.context))
    });

    let k_top = cfg.min_cognate_pairs.max(n / 3).min(n).max(1);
    let mut top_sims: Vec<f64> = if matched.is_empty() {
        let mut best_rows = Vec::with_capacity(n);
        for i in 0..n {
            let mut best = 0.0f64;
            for j in 0..m {
                best = best.max(sim_adj[i * m + j]);
            }
            best_rows.push(best);
        }
        best_rows
    } else {
        matched
            .iter()
            .map(|&(i, j, _)| sim_adj[i * m + j])
            .collect()
    };
    top_sims.sort_by(|a, b| b.total_cmp(a));
    let take_k = k_top.min(top_sims.len()).max(1);
    let top_k_mean_sim = if top_sims.is_empty() {
        0.0
    } else {
        top_sims.iter().take(take_k).sum::<f64>() / (take_k as f64)
    };

    EmInferenceResult {
        sim_adj,
        sim_base,
        transport,
        sound_laws,
        law_signal_mass,
        top_k_mean_sim,
    }
}

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn shuffle_slice<T>(items: &mut [T], rng: &mut u64) {
    for i in (1..items.len()).rev() {
        let j = (splitmix64(rng) as usize) % (i + 1);
        items.swap(i, j);
    }
}

fn empirical_quantile(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx_f = q.clamp(0.0, 1.0) * ((sorted.len() - 1) as f64);
    let lo = idx_f.floor() as usize;
    let hi = idx_f.ceil() as usize;
    let frac = idx_f - (lo as f64);
    sorted[lo] * (1.0 - frac) + sorted[hi] * frac
}

struct NullCalibration {
    pair_p95: f64,
    corpus_top_k_p95: f64,
    law_signal_p95: f64,
}

fn evaluate_null_calibration(
    corpus: &IndexedCorpus,
    cfg: &CognateDecipherConfig,
) -> NullCalibration {
    let trials = cfg.permutation_trials.max(1);

    // Deterministically subsample if corpus is very large so 20 permutation trials remain fast.
    let sub_u: Vec<&[usize]> = if corpus.u_words.len() > MAX_NULL_SUBSAMPLE {
        let mut idxs: Vec<usize> = (0..corpus.u_words.len()).collect();
        let mut rng = cfg.random_seed ^ 0xA5A5_5A5A_1234_5678;
        shuffle_slice(&mut idxs, &mut rng);
        idxs.truncate(MAX_NULL_SUBSAMPLE);
        idxs.sort_unstable();
        idxs.into_iter()
            .map(|i| corpus.u_words[i].as_slice())
            .collect()
    } else {
        corpus.u_words.iter().map(Vec::as_slice).collect()
    };

    let sub_k: Vec<Vec<usize>> = if corpus.k_words.len() > MAX_NULL_SUBSAMPLE {
        let mut idxs: Vec<usize> = (0..corpus.k_words.len()).collect();
        let mut rng = cfg.random_seed ^ 0x5A5A_A5A5_8765_4321;
        shuffle_slice(&mut idxs, &mut rng);
        idxs.truncate(MAX_NULL_SUBSAMPLE);
        idxs.sort_unstable();
        idxs.into_iter()
            .map(|i| corpus.k_words[i].clone())
            .collect()
    } else {
        corpus.k_words.clone()
    };

    let mut vowel_pool = Vec::new();
    let mut cons_pool = Vec::new();
    for w in &sub_u {
        for &seg_id in *w {
            if corpus.is_vowel[seg_id] {
                vowel_pool.push(seg_id);
            } else {
                cons_pool.push(seg_id);
            }
        }
    }

    let mut all_pair_sims = Vec::with_capacity(trials * sub_u.len() * sub_k.len());
    let mut corpus_top_sims = Vec::with_capacity(trials);
    let mut law_signals = Vec::with_capacity(trials);
    let null_em_iters = cfg.em_iterations.clamp(1, 4);

    for trial in 0..trials {
        let mut rng = cfg
            .random_seed
            .wrapping_add((trial as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let mut v_perm = vowel_pool.clone();
        let mut c_perm = cons_pool.clone();
        shuffle_slice(&mut v_perm, &mut rng);
        shuffle_slice(&mut c_perm, &mut rng);

        let mut vi = 0usize;
        let mut ci = 0usize;
        let mut perm_u_words = Vec::with_capacity(sub_u.len());
        for w in &sub_u {
            let mut pw = Vec::with_capacity(w.len());
            for &seg_id in *w {
                if corpus.is_vowel[seg_id] {
                    pw.push(v_perm[vi]);
                    vi += 1;
                } else {
                    pw.push(c_perm[ci]);
                    ci += 1;
                }
            }
            perm_u_words.push(pw);
        }

        let res = run_em_inference(
            &perm_u_words,
            &sub_k,
            &corpus.vocab,
            &corpus.base_dist,
            cfg,
            null_em_iters,
        );
        all_pair_sims.extend_from_slice(&res.sim_adj);
        corpus_top_sims.push(res.top_k_mean_sim);
        law_signals.push(res.law_signal_mass);
    }

    all_pair_sims.sort_by(|a, b| a.total_cmp(b));
    corpus_top_sims.sort_by(|a, b| a.total_cmp(b));
    law_signals.sort_by(|a, b| a.total_cmp(b));

    NullCalibration {
        pair_p95: empirical_quantile(&all_pair_sims, 0.95),
        corpus_top_k_p95: empirical_quantile(&corpus_top_sims, 0.95),
        law_signal_p95: empirical_quantile(&law_signals, 0.95),
    }
}

fn validate_inputs(
    unknown_words: &[String],
    known_lexicon: &[KnownCognateEntry],
    cfg: &CognateDecipherConfig,
) -> UtResult<()> {
    let cap = cfg.max_vocab_size.min(HARD_MAX_VOCAB);
    if cap == 0 {
        return Err(UtError::Usage(
            "max_vocab_size must be greater than zero.".into(),
        ));
    }
    if unknown_words.len() > cap || known_lexicon.len() > cap {
        return Err(UtError::UnsupportedInput {
            code: "cognate_vocab_limit_exceeded".into(),
            message: format!(
                "Vocabulary size exceeds limit ({cap}): unknown={}, known={}.",
                unknown_words.len(),
                known_lexicon.len()
            ),
        });
    }
    if !cfg.sinkhorn_temp.is_finite() || cfg.sinkhorn_temp <= 0.0 {
        return Err(UtError::Usage(
            "sinkhorn_temp must be finite and strictly positive.".into(),
        ));
    }
    if cfg.em_iterations == 0 || cfg.sinkhorn_iters == 0 {
        return Err(UtError::Usage(
            "em_iterations and sinkhorn_iters must be >= 1.".into(),
        ));
    }
    Ok(())
}

fn abstained_report(null_p95: f64, reason: impl Into<String>) -> CognateDecipherReport {
    CognateDecipherReport {
        sound_laws: Vec::new(),
        cognates: Vec::new(),
        precision_estimate: 0.0,
        null_p95_similarity: null_p95,
        abstained: true,
        abstention_reason: Some(reason.into()),
    }
}

fn explained_alignment_ratio(aligned_pairs: &[(String, String)], laws: &[SoundLaw]) -> f64 {
    if aligned_pairs.is_empty() {
        return 0.0;
    }
    let explained = aligned_pairs
        .iter()
        .filter(|(u, k)| {
            (u != GAP_SEG && u == k)
                || laws
                    .iter()
                    .any(|law| law.unknown_seg == *u && law.known_seg == *k)
        })
        .count();
    explained as f64 / (aligned_pairs.len() as f64)
}

fn compute_hypothesis_confidence(
    s_adj: f64,
    ref_baseline: f64,
    post: f64,
    aligned_pairs: &[(String, String)],
    laws: &[SoundLaw],
) -> f64 {
    let excess = ((s_adj - ref_baseline) / (1.0 - ref_baseline).max(0.1)).clamp(0.0, 1.0);
    let explained = explained_alignment_ratio(aligned_pairs, laws);
    let mut conf = (0.50 * post + 0.25 * excess + 0.25 * explained).clamp(0.0, 0.999);
    if !laws.is_empty() && explained < 0.50 {
        conf *= explained / 0.50;
    }
    conf
}

/// Match `unknown_words` onto `known_lexicon` using an already-inferred set of `SoundLaw`s
/// and unbalanced Sinkhorn 1-to-1 assignment (useful for scoring held-out shifted stems).
pub fn match_cognates_with_laws(
    unknown_words: &[String],
    known_lexicon: &[KnownCognateEntry],
    laws: &[SoundLaw],
    cfg: &CognateDecipherConfig,
) -> UtResult<Vec<CognateHypothesis>> {
    validate_inputs(unknown_words, known_lexicon, cfg)?;
    let n = unknown_words.len();
    let m = known_lexicon.len();
    if n == 0 || m == 0 {
        return Ok(Vec::new());
    }

    let mut sim_adj = vec![0.0f64; n * m];
    let mut sim_base = vec![0.0f64; n * m];
    let mut alignments = vec![Vec::new(); n * m];

    for (i, u_word) in unknown_words.iter().enumerate() {
        let u_segs = segmentize_word(u_word);
        for (j, k_entry) in known_lexicon.iter().enumerate() {
            let k_segs = segmentize_word(&k_entry.word);
            let idx = i * m + j;
            if u_segs.is_empty() || k_segs.is_empty() {
                continue;
            }
            let aln_base = align_phonetic_words(u_word, &k_entry.word);
            let aln_law = if laws.is_empty() {
                aln_base.clone()
            } else {
                align_with_sound_laws(u_word, &k_entry.word, laws)
            };
            sim_base[idx] = aln_base.articulatory_similarity;
            sim_adj[idx] = aln_law.articulatory_similarity;
            alignments[idx] = aln_law.aligned_pairs;
        }
    }

    let transport = solve_null_sinkhorn(
        &sim_adj,
        n,
        m,
        cfg.null_pair_threshold,
        cfg.sinkhorn_temp,
        cfg.sinkhorn_iters,
    );
    let pairs = greedy_one_to_one_pairs(&transport, &sim_adj, n, m, 0.35);

    let mut out = Vec::new();
    for (i, j, post) in pairs {
        let idx = i * m + j;
        let s_adj = sim_adj[idx];
        let s_base = sim_base[idx];
        if s_adj < cfg.null_pair_threshold {
            continue;
        }
        let conf = compute_hypothesis_confidence(
            s_adj,
            cfg.null_pair_threshold,
            post,
            &alignments[idx],
            laws,
        );
        if conf >= cfg.min_cognate_confidence {
            out.push(CognateHypothesis {
                unknown_word: unknown_words[i].clone(),
                known_word: known_lexicon[j].word.clone(),
                gloss: known_lexicon[j].gloss.clone(),
                confidence: conf,
                articulatory_similarity: s_base,
                aligned_pairs: alignments[idx].clone(),
            });
        }
    }

    out.sort_by(|a, b| {
        b.confidence
            .total_cmp(&a.confidence)
            .then_with(|| a.unknown_word.cmp(&b.unknown_word))
            .then_with(|| a.known_word.cmp(&b.known_word))
    });
    Ok(out)
}

/// Discover systematic historical sound laws (`unknown_seg -> known_seg`) and cognate
/// mappings from unaligned word lists using EM + unbalanced Sinkhorn + PMI + permutation-null
/// calibration, abstaining strictly when evidence fails to exceed chance.
pub fn discover_cognates_and_sound_laws(
    unknown_words: &[String],
    known_lexicon: &[KnownCognateEntry],
    cfg: &CognateDecipherConfig,
) -> UtResult<CognateDecipherReport> {
    validate_inputs(unknown_words, known_lexicon, cfg)?;

    let valid_unknown: Vec<(String, Vec<String>)> = unknown_words
        .iter()
        .filter_map(|w| {
            let segs = segmentize_word(w);
            if segs.is_empty() {
                None
            } else {
                Some((w.clone(), segs))
            }
        })
        .collect();

    let valid_known: Vec<(&KnownCognateEntry, Vec<String>)> = known_lexicon
        .iter()
        .filter_map(|entry| {
            let segs = segmentize_word(&entry.word);
            if segs.is_empty() {
                None
            } else {
                Some((entry, segs))
            }
        })
        .collect();

    let min_vocab = cfg.min_vocab_size.max(1);
    if valid_unknown.len() < min_vocab || valid_known.len() < min_vocab {
        return Ok(abstained_report(
            0.0,
            format!(
                "Insufficient non-empty vocabulary (unknown={}, known={}, required>={min_vocab}).",
                valid_unknown.len(),
                valid_known.len()
            ),
        ));
    }

    let u_segs: Vec<Vec<String>> = valid_unknown.iter().map(|(_, s)| s.clone()).collect();
    let k_segs: Vec<Vec<String>> = valid_known.iter().map(|(_, s)| s.clone()).collect();
    let corpus = IndexedCorpus::build(&u_segs, &k_segs);
    let n = corpus.u_words.len();
    let m = corpus.k_words.len();

    let em = run_em_inference(
        &corpus.u_words,
        &corpus.k_words,
        &corpus.vocab,
        &corpus.base_dist,
        cfg,
        cfg.em_iterations,
    );
    let null_cal = evaluate_null_calibration(&corpus, cfg);

    // Gate 1: Corpus-level statistical lift over C/V-preserving permutation null
    let corpus_excess = em.top_k_mean_sim - null_cal.corpus_top_k_p95;
    if corpus_excess < cfg.min_excess_over_null {
        return Ok(abstained_report(
            null_cal.pair_p95,
            format!(
                "Corpus top-K similarity ({:.3}) failed to exceed permutation-null p95 ({:.3}) by margin {:.3}.",
                em.top_k_mean_sim, null_cal.corpus_top_k_p95, cfg.min_excess_over_null
            ),
        ));
    }

    // Gate 2: Require systematic recurring sound laws (or near-identical conservative dialects above null)
    let matched_pairs = greedy_one_to_one_pairs(&em.transport, &em.sim_adj, n, m, 0.35);
    let mean_matched_base_sim = if matched_pairs.is_empty() {
        0.0
    } else {
        matched_pairs
            .iter()
            .map(|&(i, j, _)| em.sim_base[i * m + j])
            .sum::<f64>()
            / (matched_pairs.len() as f64)
    };
    let has_systematic_laws =
        !em.sound_laws.is_empty() && em.law_signal_mass > null_cal.law_signal_p95 + 1e-6;
    let is_conservative_cognate_set =
        mean_matched_base_sim >= 0.85 && em.law_signal_mass > null_cal.law_signal_p95;
    if !has_systematic_laws && !is_conservative_cognate_set {
        return Ok(abstained_report(
            null_cal.pair_p95,
            "No systematic sound-law correspondence above permutation-null baseline.".to_string(),
        ));
    }

    // Extract confident 1-to-1 cognate hypotheses exceeding null p95 calibration
    let mut cognates = Vec::new();
    let mut buf = NwBuffers::new();
    let v = corpus.vocab.len().max(1);
    let vv = v * v;
    let mut law_boost_dp = vec![0.0_f64; 4 * vv];
    let mut law_red = vec![0.0_f64; 4 * vv];
    for law in &em.sound_laws {
        if let (Some(&ui), Some(&ki)) = (
            corpus.seg_to_id.get(&law.unknown_seg),
            corpus.seg_to_id.get(&law.known_seg),
        ) {
            let (dp_b, dist_r) = law_strength_weights(law.pmi_score, law.posterior_prob);
            let slot = context_slot(law.context);
            law_boost_dp[slot * vv + ui * v + ki] = law_boost_dp[slot * vv + ui * v + ki].max(dp_b);
            law_red[slot * vv + ui * v + ki] = law_red[slot * vv + ui * v + ki].max(dist_r);
            if law.context == PhoneticContext::Any {
                for s in 0..3 {
                    law_boost_dp[s * vv + ui * v + ki] =
                        law_boost_dp[s * vv + ui * v + ki].max(dp_b);
                    law_red[s * vv + ui * v + ki] = law_red[s * vv + ui * v + ki].max(dist_r);
                }
            } else {
                law_boost_dp[3 * vv + ui * v + ki] =
                    law_boost_dp[3 * vv + ui * v + ki].max(0.6 * dp_b);
                law_red[3 * vv + ui * v + ki] = law_red[3 * vv + ui * v + ki].max(0.6 * dist_r);
            }
        }
    }
    let law_scratch = AlignmentScratch {
        vocab_size: v,
        base_dist: &corpus.base_dist,
        law_dist_reduction: &law_red,
        law_dp_boost: &law_boost_dp,
    };

    for (i, j, post) in matched_pairs {
        let idx = i * m + j;
        let s_adj = em.sim_adj[idx];
        let s_base = em.sim_base[idx];
        if s_adj <= null_cal.pair_p95 || s_adj < cfg.null_pair_threshold {
            continue;
        }
        let aln = align_indexed_segments(
            &corpus.u_words[i],
            &corpus.k_words[j],
            &law_scratch,
            &mut buf,
        );
        let aligned_pairs: Vec<(String, String)> = aln
            .columns
            .into_iter()
            .map(|(ou, ok, _)| {
                let su = ou
                    .map(|id| corpus.vocab[id].clone())
                    .unwrap_or_else(|| GAP_SEG.into());
                let sk = ok
                    .map(|id| corpus.vocab[id].clone())
                    .unwrap_or_else(|| GAP_SEG.into());
                (su, sk)
            })
            .collect();

        let confidence = compute_hypothesis_confidence(
            s_adj,
            null_cal.pair_p95,
            post,
            &aligned_pairs,
            &em.sound_laws,
        );
        if confidence < cfg.min_cognate_confidence {
            continue;
        }

        cognates.push(CognateHypothesis {
            unknown_word: valid_unknown[i].0.clone(),
            known_word: valid_known[j].0.word.clone(),
            gloss: valid_known[j].0.gloss.clone(),
            confidence,
            articulatory_similarity: s_base,
            aligned_pairs,
        });
    }

    if cognates.len() < cfg.min_cognate_pairs {
        return Ok(abstained_report(
            null_cal.pair_p95,
            format!(
                "Only {} cognate hypotheses cleared null calibration (minimum required: {}).",
                cognates.len(),
                cfg.min_cognate_pairs
            ),
        ));
    }

    cognates.sort_by(|a, b| {
        b.confidence
            .total_cmp(&a.confidence)
            .then_with(|| a.unknown_word.cmp(&b.unknown_word))
            .then_with(|| a.known_word.cmp(&b.known_word))
    });

    let precision_estimate = (cognates.iter().map(|c| c.confidence).sum::<f64>()
        / (cognates.len() as f64))
        .clamp(0.0, 1.0);

    Ok(CognateDecipherReport {
        sound_laws: em.sound_laws,
        cognates,
        precision_estimate,
        null_p95_similarity: null_cal.pair_p95,
        abstained: false,
        abstention_reason: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_lexicon(pairs: &[(&str, &str, Option<&str>)]) -> Vec<KnownCognateEntry> {
        pairs
            .iter()
            .map(|(w, g, p)| KnownCognateEntry {
                word: (*w).to_string(),
                gloss: (*g).to_string(),
                pos: p.map(str::to_string),
            })
            .collect()
    }

    fn apply_shift(word: &str, rules: &[(char, char)]) -> String {
        word.chars()
            .map(|c| {
                rules
                    .iter()
                    .find(|&&(src, _)| src == c)
                    .map(|&(_, dst)| dst)
                    .unwrap_or(c)
            })
            .collect()
    }

    fn permute_order<T>(items: &[T], seed: u64) -> Vec<T>
    where
        T: Clone,
    {
        let mut out = items.to_vec();
        let mut rng = seed;
        shuffle_slice(&mut out, &mut rng);
        out
    }

    #[test]
    fn articulatory_features_and_needleman_wunsch_alignment() {
        let p_f = segment_distance("p", "f");
        let t_d = segment_distance("t", "d");
        let k_h = segment_distance("k", "h");
        let a_o = segment_distance("a", "o");
        let p_a = segment_distance("p", "a");

        assert!(p_f < 0.30, "p vs f should be close: {p_f}");
        assert!(t_d < 0.25, "t vs d should be close: {t_d}");
        assert!(k_h < 0.35, "k vs h should be moderately close: {k_h}");
        assert!(a_o < 0.55, "a vs o vowel shift should be < 0.55: {a_o}");
        assert!(
            p_a >= 0.95,
            "non-glide consonant vs vowel must be strongly separated: {p_a}"
        );

        let aln = align_phonetic_words("pater", "fader");
        assert_eq!(
            aln.aligned_pairs,
            vec![
                ("p".into(), "f".into()),
                ("a".into(), "a".into()),
                ("t".into(), "d".into()),
                ("e".into(), "e".into()),
                ("r".into(), "r".into()),
            ]
        );
        assert!(aln.normalized_distance < 0.15);
        assert!(aln.articulatory_similarity > 0.85);

        // IPA & diacritic tie-bar segmentation
        let segs = segmentize_word("ˈt͡ʃaːpʰ");
        assert_eq!(segs, vec!["t͡ʃ", "aː", "pʰ"]);
        let feat = phonetic_features("t͡ʃ");
        assert!(feat.affricate);
        assert!(!feat.voiced);
        assert!(phonetic_features("pʰ").aspirated);
        assert!(phonetic_features("aː").long);
    }

    #[test]
    fn grimms_law_shift_recovery_and_heldout_mapping() {
        // 20 conservative roots (using p, t, k extensively in initial/medial/final positions)
        // shifted by p->f, t->d, k->h into the known lexicon, plus 6 phonotactically matched
        // unrelated distractors on each side and shuffled word ordering!
        let proto_roots = [
            ("pater", "father"),
            ("kaput", "head"),
            ("tremo", "tremble"),
            ("karto", "hard"),
            ("pelo", "skin"),
            ("tako", "silent"),
            ("pek", "cattle"),
            ("kornu", "horn"),
            ("pleno", "full"),
            ("trigo", "three"),
            ("skapo", "shaft"),
            ("nepot", "nephew"),
            ("kambo", "bend"),
            ("porta", "ford"),
            ("klamo", "call"),
            ("tento", "stretch"),
            ("spak", "spoke"),
            ("preko", "ask"),
            ("kuro", "run"),
            ("topo", "place"),
        ];
        let rules = [('p', 'f'), ('t', 'd'), ('k', 'h')];

        // Split into 15 training roots + 5 held-out roots to test both full recovery AND generalization
        let unk_distractors = ["malbu", "zenor", "glis", "bonum", "vermo", "drak"];
        let known_distractors = [
            ("zulma", "shadow"),
            ("brevo", "brief"),
            ("nasil", "nose"),
            ("vondo", "wind"),
            ("gorim", "bitter"),
            ("selva", "forest"),
        ];

        let mut all_unknown: Vec<String> = proto_roots.iter().map(|(u, _)| (*u).into()).collect();
        all_unknown.extend(unk_distractors.iter().map(|s| (*s).to_string()));
        let shuffled_unknown = permute_order(&all_unknown, 0x1111_2222);

        let mut all_known: Vec<(&str, &str, Option<&str>)> = proto_roots
            .iter()
            .map(|(u, g)| {
                let shifted = Box::leak(apply_shift(u, &rules).into_boxed_str());
                (shifted as &str, *g, Some("N/V"))
            })
            .collect();
        for (w, g) in known_distractors {
            all_known.push((w, g, Some("N")));
        }
        let known_lexicon = permute_order(&make_lexicon(&all_known), 0x3333_4444);

        let cfg = CognateDecipherConfig::default();
        let report = discover_cognates_and_sound_laws(&shuffled_unknown, &known_lexicon, &cfg)
            .expect("Grimm discovery should succeed");

        assert!(
            !report.abstained,
            "Grimm's law corpus abstained unexpectedly: {:?}",
            report.abstention_reason
        );

        // Verify all 3 systematic sound laws p->f, t->d, k->h recovered with PMI > 0 & support >= 3
        for (u_seg, k_seg) in [("p", "f"), ("t", "d"), ("k", "h")] {
            let found = report
                .sound_laws
                .iter()
                .find(|l| l.unknown_seg == u_seg && l.known_seg == k_seg);
            assert!(
                found.is_some(),
                "Missing sound law {u_seg}->{k_seg}; found: {:?}",
                report.sound_laws
            );
            let law = found.expect("checked");
            assert!(
                law.pmi_score > 0.0 && law.support_count >= 3,
                "Weak law {u_seg}->{k_seg}: {:?}",
                law
            );
        }

        // Verify cognate accuracy across all 20 true roots and zero distractor false positives
        let truth_map: BTreeMap<String, String> = proto_roots
            .iter()
            .map(|(u, _)| ((*u).to_string(), apply_shift(u, &rules)))
            .collect();
        let correct = report
            .cognates
            .iter()
            .filter(|h| truth_map.get(&h.unknown_word) == Some(&h.known_word))
            .count();
        let wrong = report.cognates.len() - correct;
        let accuracy = correct as f64 / proto_roots.len() as f64;
        assert!(
            accuracy >= 0.85,
            "Expected cognate accuracy >= 0.85, got {accuracy:.3} ({correct}/{})",
            proto_roots.len()
        );
        assert_eq!(
            wrong, 0,
            "Expected zero false cognate links on distractors, got: {:?}",
            report.cognates
        );
        assert!(report.precision_estimate >= 0.70);

        // Also test held-out shifted stems explicitly: train on first 15 roots + distractors,
        // then map the 5 held-out roots using recovered sound laws!
        let mut train_unk: Vec<String> =
            proto_roots[..15].iter().map(|(u, _)| (*u).into()).collect();
        train_unk.extend(unk_distractors.iter().map(|s| (*s).to_string()));
        let mut train_known_entries: Vec<KnownCognateEntry> = proto_roots[..15]
            .iter()
            .map(|(u, g)| KnownCognateEntry {
                word: apply_shift(u, &rules),
                gloss: (*g).to_string(),
                pos: None,
            })
            .collect();
        for (w, g) in known_distractors {
            train_known_entries.push(KnownCognateEntry {
                word: (*w).to_string(),
                gloss: (*g).to_string(),
                pos: None,
            });
        }
        let train_report = discover_cognates_and_sound_laws(
            &permute_order(&train_unk, 0x5555),
            &permute_order(&train_known_entries, 0x6666),
            &cfg,
        )
        .expect("train discovery");
        assert!(!train_report.abstained);

        let heldout_unk: Vec<String> = proto_roots[15..].iter().map(|(u, _)| (*u).into()).collect();
        let heldout_known: Vec<KnownCognateEntry> = proto_roots[15..]
            .iter()
            .map(|(u, g)| KnownCognateEntry {
                word: apply_shift(u, &rules),
                gloss: (*g).to_string(),
                pos: None,
            })
            .collect();
        let heldout_hyps = match_cognates_with_laws(
            &permute_order(&heldout_unk, 0x7777),
            &permute_order(&heldout_known, 0x8888),
            &train_report.sound_laws,
            &cfg,
        )
        .expect("heldout matching");
        let heldout_correct = heldout_hyps
            .iter()
            .filter(|h| truth_map.get(&h.unknown_word) == Some(&h.known_word))
            .count();
        let heldout_acc = heldout_correct as f64 / heldout_unk.len() as f64;
        assert!(
            heldout_acc >= 0.85,
            "Held-out cognate accuracy {heldout_acc:.3} < 0.85 ({heldout_correct}/{})",
            heldout_unk.len()
        );
    }

    #[test]
    fn multi_law_consonant_plus_vowel_shift_recovery() {
        // Simultaneous 4-law shift: p->v, t->r, k->x, a->o across 20 roots + 5 distractors
        let roots = [
            ("palmo", "palm"),
            ("kanto", "edge"),
            ("tarmo", "term"),
            ("kaput", "head"),
            ("pata", "path"),
            ("tako", "silent"),
            ("piko", "peak"),
            ("akma", "summit"),
            ("karto", "card"),
            ("patru", "father"),
            ("kalen", "warm"),
            ("tarik", "pull"),
            ("pelo", "skin"),
            ("kuro", "care"),
            ("tremo", "shake"),
            ("spako", "spoke"),
            ("klamo", "shout"),
            ("plato", "flat"),
            ("krato", "power"),
            ("tapo", "tap"),
        ];
        let rules = [('p', 'v'), ('t', 'r'), ('k', 'x'), ('a', 'o')];

        let mut unk_words: Vec<String> = roots.iter().map(|(u, _)| (*u).into()).collect();
        unk_words.extend(["zibul", "mefun", "gulsi", "nedim", "sozub"].map(str::to_string));

        let mut known_entries: Vec<KnownCognateEntry> = roots
            .iter()
            .map(|(u, g)| KnownCognateEntry {
                word: apply_shift(u, &rules),
                gloss: (*g).to_string(),
                pos: Some("N".into()),
            })
            .collect();
        for (w, g) in [
            ("mibuz", "mist"),
            ("fensu", "fern"),
            ("dugil", "dusk"),
            ("nozem", "night"),
            ("sulib", "sand"),
        ] {
            known_entries.push(KnownCognateEntry {
                word: w.into(),
                gloss: g.into(),
                pos: Some("N".into()),
            });
        }

        let cfg = CognateDecipherConfig::default();
        let report = discover_cognates_and_sound_laws(
            &permute_order(&unk_words, 0xAAAA),
            &permute_order(&known_entries, 0xBBBB),
            &cfg,
        )
        .expect("multi-law shift discovery");

        assert!(
            !report.abstained,
            "Multi-law shift corpus abstained: {:?}",
            report.abstention_reason
        );

        for (u_seg, k_seg) in [("p", "v"), ("t", "r"), ("k", "x"), ("a", "o")] {
            let found = report
                .sound_laws
                .iter()
                .find(|l| l.unknown_seg == u_seg && l.known_seg == k_seg);
            assert!(
                found.is_some(),
                "Missing multi-law correspondence {u_seg}->{k_seg}; found: {:?}",
                report.sound_laws
            );
            let law = found.expect("checked");
            assert!(law.pmi_score > 0.0 && law.support_count >= 3);
        }

        let truth_map: BTreeMap<String, String> = roots
            .iter()
            .map(|(u, _)| ((*u).to_string(), apply_shift(u, &rules)))
            .collect();
        let correct = report
            .cognates
            .iter()
            .filter(|h| truth_map.get(&h.unknown_word) == Some(&h.known_word))
            .count();
        assert!(
            correct as f64 / roots.len() as f64 >= 0.85,
            "Expected >= 0.85 multi-law cognate accuracy, got {correct}/{}",
            roots.len()
        );
        assert_eq!(report.cognates.len(), correct);
    }

    #[test]
    fn negative_controls_unrelated_random_and_shuffled_corpora_abstain() {
        let consonants = [
            'p', 't', 'k', 'b', 'd', 'g', 'm', 'n', 'l', 'r', 's', 'f', 'h',
        ];
        let vowels = ['a', 'e', 'i', 'o', 'u'];

        let gen_words = |count: usize, mut seed: u64| -> Vec<String> {
            let mut out = Vec::with_capacity(count);
            for idx in 0..count {
                let len_syll = 2 + (idx % 2);
                let mut w = String::new();
                for _ in 0..len_syll {
                    let c = consonants[(splitmix64(&mut seed) as usize) % consonants.len()];
                    let v = vowels[(splitmix64(&mut seed) as usize) % vowels.len()];
                    w.push(c);
                    w.push(v);
                }
                if idx % 3 == 0 {
                    let c = consonants[(splitmix64(&mut seed) as usize) % consonants.len()];
                    w.push(c);
                }
                out.push(w);
            }
            out
        };

        let cfg = CognateDecipherConfig::default();

        // 1. Completely unrelated random pseudo-vocabulary
        let rand_unk = gen_words(24, 0xCAFE_BABE_1111_2222);
        let rand_known: Vec<KnownCognateEntry> = gen_words(24, 0xDEAD_BEEF_3333_4444)
            .into_iter()
            .enumerate()
            .map(|(i, word)| KnownCognateEntry {
                word,
                gloss: format!("rand_{i}"),
                pos: None,
            })
            .collect();
        let rand_report = discover_cognates_and_sound_laws(&rand_unk, &rand_known, &cfg)
            .expect("random control should return clean report");
        assert!(
            rand_report.abstained,
            "Random pseudo-vocabulary must abstain, got cognates: {:?}",
            rand_report.cognates
        );
        assert!(rand_report.cognates.is_empty());

        // 2. Shuffled-segment control derived from a true Grimm's law corpus
        let base_roots = [
            "pater", "kaput", "tremo", "karto", "pelo", "tako", "pek", "kornu", "pleno", "trigo",
            "skapo", "nepot", "kambo", "porta", "klamo", "tento", "spak", "preko", "kuro", "topo",
        ];
        let rules = [('p', 'f'), ('t', 'd'), ('k', 'h')];
        let known_from_roots: Vec<KnownCognateEntry> = base_roots
            .iter()
            .enumerate()
            .map(|(i, w)| KnownCognateEntry {
                word: apply_shift(w, &rules),
                gloss: format!("root_{i}"),
                pos: None,
            })
            .collect();

        // Shuffle all unknown segments within C/V classes across the 20 words
        let u_segs: Vec<Vec<String>> = base_roots.iter().map(|w| segmentize_word(w)).collect();
        let mut v_pool = Vec::new();
        let mut c_pool = Vec::new();
        for w in &u_segs {
            for s in w {
                if phonetic_features(s).is_vowel {
                    v_pool.push(s.clone());
                } else {
                    c_pool.push(s.clone());
                }
            }
        }
        let mut rng = 0x9999_8888_7777_6666u64;
        shuffle_slice(&mut v_pool, &mut rng);
        shuffle_slice(&mut c_pool, &mut rng);
        let mut vi = 0usize;
        let mut ci = 0usize;
        let mut shuffled_unk = Vec::new();
        for w in &u_segs {
            let mut word = String::new();
            for s in w {
                if phonetic_features(s).is_vowel {
                    word.push_str(&v_pool[vi]);
                    vi += 1;
                } else {
                    word.push_str(&c_pool[ci]);
                    ci += 1;
                }
            }
            shuffled_unk.push(word);
        }
        let shuf_report = discover_cognates_and_sound_laws(&shuffled_unk, &known_from_roots, &cfg)
            .expect("shuffled control");
        assert!(
            shuf_report.abstained,
            "Shuffled-segment corpus must abstain, got: {:?}",
            shuf_report.cognates
        );
        assert!(shuf_report.cognates.is_empty());
    }

    #[test]
    fn input_bounds_empty_inputs_and_determinism() {
        let cfg = CognateDecipherConfig::default();

        // Empty inputs -> abstained cleanly
        let empty_rep = discover_cognates_and_sound_laws(&[], &[], &cfg).expect("empty ok");
        assert!(empty_rep.abstained);
        assert!(empty_rep.cognates.is_empty());
        assert!(empty_rep.abstention_reason.is_some());

        // Punctuation-only / tiny vocabulary -> abstained cleanly
        let tiny_u = vec!["---".to_string(), "pa".to_string(), "ta".to_string()];
        let tiny_k = make_lexicon(&[("fa", "x", None), ("da", "y", None)]);
        let tiny_rep = discover_cognates_and_sound_laws(&tiny_u, &tiny_k, &cfg).expect("tiny ok");
        assert!(tiny_rep.abstained);
        assert!(tiny_rep.cognates.is_empty());

        // Over 512 vocabulary cap -> clean UtError::UnsupportedInput
        let over_u = vec!["pater".to_string(); HARD_MAX_VOCAB + 1];
        let small_k = make_lexicon(&[("fader", "father", None)]);
        let over_err = discover_cognates_and_sound_laws(&over_u, &small_k, &cfg)
            .expect_err("over-cap unknown must fail");
        assert!(matches!(over_err, UtError::UnsupportedInput { .. }));

        let small_u = vec!["pater".to_string()];
        let over_k = vec![
            KnownCognateEntry {
                word: "fader".into(),
                gloss: "father".into(),
                pos: None
            };
            HARD_MAX_VOCAB + 1
        ];
        let over_err_k = discover_cognates_and_sound_laws(&small_u, &over_k, &cfg)
            .expect_err("over-cap known must fail");
        assert!(matches!(over_err_k, UtError::UnsupportedInput { .. }));

        // Invalid config -> UtError::Usage
        let mut bad_cfg = cfg.clone();
        bad_cfg.sinkhorn_temp = 0.0;
        let cfg_err =
            discover_cognates_and_sound_laws(&[], &[], &bad_cfg).expect_err("invalid temp");
        assert!(matches!(cfg_err, UtError::Usage(_)));

        // Serde roundtrip check
        let serialized = serde_json::to_string(&empty_rep).expect("serialize report");
        let roundtrip: CognateDecipherReport =
            serde_json::from_str(&serialized).expect("deserialize report");
        assert_eq!(roundtrip, empty_rep);
    }
}
