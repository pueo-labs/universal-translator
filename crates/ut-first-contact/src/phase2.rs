//! First Contact Phase 2: Grounded Glyph + Tone Exchange Workbench & Open-World Evaluator.
//!
//! Covers Issue #3 Phase 2 requirements with pure Rust and zero LLM/network dependencies:
//! - Exchangeable discrete glyph tokens and quantized pitch/interval tone contours.
//! - Pitch-shift and carrier-form invariance (same interval pattern at shifted pitch, hidden marker boundaries).
//! - Open-world Bayesian experimental design with explicit 7th rule `H_other` abstention (`0` wrong confident actions).
//! - Single low-cost discriminating demonstration proposals with plain-language reasons (`auto_play: false`).
//! - Plain-language workbench separation (`"observation"`, `"possible meaning"`, `"we agreed"`) from raw posteriors.
//! - Non-evidence semantics for `Skipped` / `Declined` demonstrations.
//! - JSON save/reopen separation, selective retraction narrowing, and strict two-partner isolation.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::io::Read as _;
use std::path::Path;

use serde::{Deserialize, Serialize};
use ut_core::{UtError, UtResult};

use crate::schema::ConsentManifest;

/// Schema version tag for portable Phase 2 workspaces.
pub const PHASE2_SCHEMA_VERSION: &str = "first-contact.phase2.v1";
/// Plain-language category for recorded raw observations.
pub const CATEGORY_OBSERVATION: &str = "observation";
/// Plain-language category for unconfirmed model hypotheses.
pub const CATEGORY_POSSIBLE_MEANING: &str = "possible meaning";
/// Plain-language category for partner-confirmed agreements.
pub const CATEGORY_WE_AGREED: &str = "we agreed";
/// Maximum number of declined/skipped probes before active proposals halt.
pub const MAX_PHASE2_DECLINES: usize = 3;

const MAX_PHASE2_JSON_BYTES: u64 = 8 * 1024 * 1024;
const MAX_OBSERVATIONS: usize = 4096;
const MAX_PARTICIPANT_LEN: usize = 128;
const MAX_FORM_LEN: usize = 64;
const BAYES_EPSILON: f64 = 0.08;
const BAYES_OTHER_PRIOR: f64 = 0.15;
const MAX_BAYES_PROBES: usize = 12;

fn validate_label(s: &str, kind: &str) -> UtResult<()> {
    if s.is_empty()
        || s.len() > MAX_PARTICIPANT_LEN
        || s.trim() != s
        || s.chars().any(char::is_control)
    {
        return Err(UtError::Usage(format!(
            "Invalid {kind} label: must be non-empty, <= {MAX_PARTICIPANT_LEN} bytes, trimmed, without control characters."
        )));
    }
    Ok(())
}

/// Quantize an acoustic frequency in Hz (`20.0..=20_000.0`) to the nearest MIDI-aligned semitone (`A4 = 69`).
pub fn freq_to_semitone(freq_hz: f32) -> UtResult<i16> {
    if !freq_hz.is_finite() || !(20.0..=20_000.0).contains(&freq_hz) {
        return Err(UtError::Usage(format!(
            "Frequency {freq_hz} Hz must be finite and within 20..=20000 Hz."
        )));
    }
    Ok((69.0 + 12.0 * (f64::from(freq_hz) / 440.0).log2()).round() as i16)
}

/// Convert a MIDI-aligned semitone back to its nominal frequency in Hz (`A4 = 69 -> 440.0 Hz`).
pub fn semitone_to_freq(midi_st: i16) -> f32 {
    440.0 * 2.0f32.powf((f32::from(midi_st) - 69.0) / 12.0)
}

/// Exchangeable surface form observed in a local encounter: either discrete glyph tokens
/// or a quantized pitch/interval tone contour.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "modality", rename_all = "snake_case")]
pub enum SignalForm {
    /// Discrete glyph tokens (either segmented like `["lem", "ta"]` or concatenated like `["lemta"]`).
    Glyphs { tokens: Vec<String> },
    /// Quantized pitch contour in integer semitones (`A4 = 69`), optionally with durations in ms.
    ToneContour {
        pitches_st: Vec<i16>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        durations_ms: Vec<u16>,
    },
}

impl SignalForm {
    /// Construct a validated glyph form from token strings.
    pub fn glyphs<I, S>(tokens: I) -> UtResult<Self>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let collected: Vec<String> = tokens.into_iter().map(Into::into).collect();
        let form = Self::Glyphs { tokens: collected };
        form.validate()?;
        Ok(form)
    }

    /// Construct a validated tone contour from quantized semitones.
    pub fn tone_semitones(pitches_st: Vec<i16>) -> UtResult<Self> {
        let form = Self::ToneContour {
            pitches_st,
            durations_ms: Vec::new(),
        };
        form.validate()?;
        Ok(form)
    }

    /// Construct a quantized tone contour from raw frequencies in Hz.
    pub fn from_freqs_hz(freqs_hz: &[f32]) -> UtResult<Self> {
        if freqs_hz.is_empty() || freqs_hz.len() > MAX_FORM_LEN {
            return Err(UtError::Usage(format!(
                "Tone contour must have 1 to {MAX_FORM_LEN} notes."
            )));
        }
        let pitches_st = freqs_hz
            .iter()
            .copied()
            .map(freq_to_semitone)
            .collect::<UtResult<Vec<i16>>>()?;
        Self::tone_semitones(pitches_st)
    }

    /// Validate structural and size bounds on the signal form.
    pub fn validate(&self) -> UtResult<()> {
        match self {
            Self::Glyphs { tokens } => {
                if tokens.is_empty() || tokens.len() > MAX_FORM_LEN {
                    return Err(UtError::Usage(format!(
                        "Glyph form must contain 1 to {MAX_FORM_LEN} tokens."
                    )));
                }
                for tok in tokens {
                    validate_label(tok, "glyph token")?;
                }
            }
            Self::ToneContour {
                pitches_st,
                durations_ms,
            } => {
                if pitches_st.is_empty() || pitches_st.len() > MAX_FORM_LEN {
                    return Err(UtError::Usage(format!(
                        "Tone contour must contain 1 to {MAX_FORM_LEN} pitches."
                    )));
                }
                if pitches_st.iter().any(|&p| !(-48..=168).contains(&p)) {
                    return Err(UtError::Usage(
                        "Quantized pitch values must stay within -48..=168 semitones.".into(),
                    ));
                }
                if !durations_ms.is_empty()
                    && (durations_ms.len() != pitches_st.len()
                        || durations_ms.iter().any(|&d| d == 0 || d > 60_000))
                {
                    return Err(UtError::Usage(
                        "Tone durations must match pitch count and stay within 1..=60000 ms."
                            .into(),
                    ));
                }
            }
        }
        Ok(())
    }

    /// Human-readable modality label.
    pub fn modality_label(&self) -> &'static str {
        match self {
            Self::Glyphs { .. } => "glyphs",
            Self::ToneContour { .. } => "tone_contour",
        }
    }

    /// Transpose a tone contour by `semitones` (returns `None` for glyphs or out-of-bounds shift).
    pub fn shift_pitch(&self, semitones: i16) -> Option<Self> {
        match self {
            Self::ToneContour {
                pitches_st,
                durations_ms,
            } => {
                let shifted: Vec<i16> = pitches_st
                    .iter()
                    .filter_map(|&p| p.checked_add(semitones))
                    .filter(|&p| (-48..=168).contains(&p))
                    .collect();
                (shifted.len() == pitches_st.len()).then(|| Self::ToneContour {
                    pitches_st: shifted,
                    durations_ms: durations_ms.clone(),
                })
            }
            Self::Glyphs { .. } => None,
        }
    }

    /// Compute the pitch-shift-invariant step intervals for tone contours (`None` for glyphs).
    pub fn intervals_st(&self) -> Option<Vec<i16>> {
        match self {
            Self::ToneContour { pitches_st, .. } => {
                let ivs = pitches_st.windows(2).map(|w| w[1] - w[0]).collect();
                Some(ivs)
            }
            Self::Glyphs { .. } => None,
        }
    }

    /// Canonicalize the form so pitch-shifted contours and normalized glyphs share identity.
    pub fn canonical(&self) -> CanonicalForm {
        match self {
            Self::Glyphs { tokens } => CanonicalForm::Glyphs {
                tokens: tokens
                    .iter()
                    .map(|t| t.trim().to_lowercase())
                    .filter(|t| !t.is_empty())
                    .collect(),
            },
            Self::ToneContour { pitches_st, .. } => CanonicalForm::ToneIntervals {
                intervals_st: pitches_st.windows(2).map(|w| w[1] - w[0]).collect(),
                note_count: pitches_st.len(),
            },
        }
    }

    /// True if two forms match under canonical normalization (e.g., same pitch-shifted interval contour).
    pub fn matches_meaning_form(&self, other: &Self) -> bool {
        self.canonical() == other.canonical()
    }

    /// Compact surface string for plain-language display.
    pub fn display_surface(&self) -> String {
        match self {
            Self::Glyphs { tokens } => tokens.join(" "),
            Self::ToneContour { pitches_st, .. } => {
                let ivs: Vec<String> = pitches_st
                    .windows(2)
                    .map(|w| format!("{:+}", w[1] - w[0]))
                    .collect();
                let raw: Vec<String> = pitches_st.iter().map(i16::to_string).collect();
                if ivs.is_empty() {
                    format!("tone[{}]", raw.join(","))
                } else {
                    format!("tone[{}] (intervals {})", raw.join(","), ivs.join(","))
                }
            }
        }
    }

    fn normalized_glyph_string(&self) -> Option<String> {
        match self {
            Self::Glyphs { tokens } => Some(
                tokens
                    .iter()
                    .map(|t| t.trim().to_lowercase().replace(['-', '_'], ""))
                    .collect::<Vec<_>>()
                    .join(""),
            ),
            Self::ToneContour { .. } => None,
        }
    }
}

/// Canonical form key: invariant across tone pitch shifts and glyph case/whitespace shifts.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CanonicalForm {
    Glyphs {
        tokens: Vec<String>,
    },
    ToneIntervals {
        intervals_st: Vec<i16>,
        note_count: usize,
    },
}

impl CanonicalForm {
    /// Human-readable form key.
    pub fn label(&self) -> String {
        match self {
            Self::Glyphs { tokens } => tokens.join(" "),
            Self::ToneIntervals {
                intervals_st,
                note_count,
            } => {
                if intervals_st.is_empty() {
                    format!("tone({note_count}n)")
                } else {
                    let ivs: Vec<String> = intervals_st.iter().map(|d| format!("{d:+}")).collect();
                    format!("tone({})", ivs.join(","))
                }
            }
        }
    }
}

/// Grounded scene counts for rule-contrast evaluation (`1..=255`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SceneState {
    pub objects: u8,
    pub actors: u8,
    pub trips: u8,
}

impl SceneState {
    /// Construct a `SceneState` (`objects`, `actors`, `trips`).
    pub const fn new(objects: u8, actors: u8, trips: u8) -> Self {
        Self {
            objects,
            actors,
            trips,
        }
    }

    /// Baseline single-count scene `(1, 1, 1)`.
    pub const fn base() -> Self {
        Self::new(1, 1, 1)
    }

    /// Validate that all scene counts are positive (`>= 1`).
    pub const fn valid(self) -> bool {
        self.objects > 0 && self.actors > 0 && self.trips > 0
    }

    /// Demonstration cost: smaller, single-factor demonstrations are cheaper than multi-factor ones.
    pub fn demonstration_cost(self) -> f64 {
        let excess = f64::from(self.objects.saturating_sub(1))
            + f64::from(self.actors.saturating_sub(1))
            + f64::from(self.trips.saturating_sub(1));
        let changed_dims =
            u8::from(self.objects > 1) + u8::from(self.actors > 1) + u8::from(self.trips > 1);
        1.0 + 0.05 * excess + 0.01 * f64::from(changed_dims.saturating_sub(1))
    }

    /// Plain-language scene description.
    pub fn plain_description(self) -> String {
        let noun = |n: u8, sg: &str, pl: &str| {
            if n == 1 {
                format!("1 {sg}")
            } else {
                format!("{n} {pl}")
            }
        };
        format!(
            "{} carrying {} over {}",
            noun(self.actors, "actor", "actors"),
            noun(self.objects, "object", "objects"),
            noun(self.trips, "trip", "trips")
        )
    }
}

/// Fixed 6-rule count-contrast inventory (explicit 7th hypothesis `H_other` lives outside this enum).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CountRule {
    TwoObjects,
    MultipleObjects,
    TwoActors,
    MultipleActors,
    TwoTrips,
    MultipleTrips,
}

impl CountRule {
    /// Ordered list of the six fixed count-contrast rules.
    pub const ALL: [Self; 6] = [
        Self::TwoObjects,
        Self::MultipleObjects,
        Self::TwoActors,
        Self::MultipleActors,
        Self::TwoTrips,
        Self::MultipleTrips,
    ];

    /// Plain-language rule description.
    pub const fn plain_description(self) -> &'static str {
        match self {
            Self::TwoObjects => "exactly two objects",
            Self::MultipleObjects => "more than one object",
            Self::TwoActors => "exactly two actors",
            Self::MultipleActors => "more than one actor",
            Self::TwoTrips => "exactly two trips",
            Self::MultipleTrips => "more than one trip",
        }
    }

    /// Whether `self` predicts a marker on `s`.
    pub const fn marked(self, s: SceneState) -> bool {
        match self {
            Self::TwoObjects => s.objects == 2,
            Self::MultipleObjects => s.objects > 1,
            Self::TwoActors => s.actors == 2,
            Self::MultipleActors => s.actors > 1,
            Self::TwoTrips => s.trips == 2,
            Self::MultipleTrips => s.trips > 1,
        }
    }

    const fn dimension(self) -> usize {
        match self {
            Self::TwoObjects | Self::MultipleObjects => 0,
            Self::TwoActors | Self::MultipleActors => 1,
            Self::TwoTrips | Self::MultipleTrips => 2,
        }
    }
}

/// Outcome of predicting a marker on a target scene under the open-world evaluator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleOutcome {
    Answer(bool),
    Withheld,
    OutsideKnownRules,
}

/// Discovered hidden marker boundary hypothesis over glyph strings or tone interval contours.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkerBoundaryHypothesis {
    pub modality: String,
    pub kind: String,
    pub marker_repr: String,
    pub stem_matches: usize,
}

/// Single low-cost discriminating demonstration proposal (never auto-played).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuleDemoProposal {
    pub scene: SceneState,
    pub eig_bits: f64,
    pub cost_estimate: f64,
    pub score_per_cost: f64,
    pub reason: String,
    pub auto_play: bool,
}

/// Open-world rule evaluation output across the 6 `CountRule`s plus explicit 7th rule `H_other`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuleEvaluation {
    pub partner: String,
    pub status: String,
    pub posteriors: BTreeMap<String, f64>,
    pub h_other_posterior: f64,
    pub top_rule: Option<CountRule>,
    pub outcome: RuleOutcome,
    pub abstained: bool,
    pub predicted_marker: Option<bool>,
    pub predicted_prob: Option<f64>,
    pub evidence_event_ids: Vec<u64>,
    pub skipped_event_ids: Vec<u64>,
    pub discovered_boundaries: Vec<MarkerBoundaryHypothesis>,
    pub next_demo: Option<RuleDemoProposal>,
}

/// Observation type inside a Phase 2 multi-partner workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ObservationKind {
    RuleContrast { scene: SceneState },
    GroundedLexical { action: String, object: String },
}

/// Whether a demonstration produced an actual observation or was skipped/declined.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DemonstrationOutcome {
    Observed,
    Skipped,
    Declined,
}

/// Raw append-only event record in `Phase2Workspace`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Phase2Observation {
    pub event_id: u64,
    pub partner: String,
    pub kind: ObservationKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub form: Option<SignalForm>,
    pub outcome: DemonstrationOutcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replaces_event_id: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub superseded_by: Option<u64>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
}

/// Explicit partner confirmation / agreement kept strictly separate from model hypotheses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Phase2Agreement {
    pub agreement_id: String,
    pub partner: String,
    pub canonical_form: CanonicalForm,
    pub surface_label: String,
    pub meaning: String,
    pub confirmed_by_event_id: u64,
    pub active: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retracted_reason: Option<String>,
}

/// Derived summary cache per partner (always recomputable from `observations` + `agreements`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PartnerSnapshot {
    pub active_observation_count: usize,
    pub active_agreement_count: usize,
    pub h_other_posterior: f64,
    pub top_rule: Option<CountRule>,
}

/// Interpretation status for a queried surface form with a specific partner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InterpretationStatus {
    Confident,
    Unknown,
    Ambiguous,
    Reopened,
    OutsideKnownRules,
}

/// Partner-isolated interpretation outcome for a queried `SignalForm`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PartnerInterpretation {
    pub partner: String,
    pub status: InterpretationStatus,
    pub abstained: bool,
    pub meaning: Option<String>,
    pub canonical_form: CanonicalForm,
    pub source_note: String,
    pub competing_meanings: Vec<String>,
    pub reason: String,
}

/// Plain-language entry under category `"observation"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlainObservation {
    pub category: String,
    pub event_id: u64,
    pub modality: String,
    pub surface_summary: String,
    pub context_summary: String,
    pub status: String,
}

/// Plain-language entry under category `"possible meaning"` (no raw probabilities mixed into text).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlainHypothesis {
    pub category: String,
    pub label: String,
    pub epistemic_note: String,
    pub supporting_events: Vec<u64>,
    pub depends_on: Vec<String>,
}

/// Plain-language entry under category `"we agreed"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlainAgreement {
    pub category: String,
    pub agreement_id: String,
    pub surface_form: String,
    pub meaning: String,
    pub confirmed_by_event_id: u64,
}

/// Raw numerical inference diagnostics kept strictly separated from plain-language workbench items.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RawPosteriorDiagnostics {
    pub rule_posteriors: BTreeMap<String, f64>,
    pub h_other_posterior: f64,
    pub lexical_posteriors: BTreeMap<String, BTreeMap<String, f64>>,
    pub next_eig_bits: Option<f64>,
    pub discovered_boundaries: Vec<MarkerBoundaryHypothesis>,
    pub skipped_or_declined_count: usize,
    pub abstained: bool,
}

/// Partner-scoped plain-language workbench view separating `"observation"`, `"possible meaning"`,
/// `"we agreed"`, next low-cost demonstration proposal, and raw posterior diagnostics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkbenchView {
    pub partner: String,
    pub observations: Vec<PlainObservation>,
    pub possible_meanings: Vec<PlainHypothesis>,
    pub we_agreed: Vec<PlainAgreement>,
    pub next_demonstration: Option<RuleDemoProposal>,
    pub diagnostics: RawPosteriorDiagnostics,
}

impl WorkbenchView {
    /// Render an ordinary plain-language summary without mixing raw float probabilities.
    pub fn render_plain_language(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "Partner: {}", self.partner);

        let _ = writeln!(out, "\nObservations ({CATEGORY_OBSERVATION}):");
        if self.observations.is_empty() {
            let _ = writeln!(out, "  No observations recorded yet.");
        } else {
            for obs in &self.observations {
                let _ = writeln!(
                    out,
                    "  [{}] #{} {} -> {} ({})",
                    obs.category,
                    obs.event_id,
                    obs.surface_summary,
                    obs.context_summary,
                    obs.status
                );
            }
        }

        let _ = writeln!(out, "\nPossible meanings ({CATEGORY_POSSIBLE_MEANING}):");
        if self.possible_meanings.is_empty() {
            let _ = writeln!(out, "  Not enough evidence yet.");
        } else {
            for h in &self.possible_meanings {
                let _ = writeln!(out, "  [{}] {} ({})", h.category, h.label, h.epistemic_note);
            }
        }

        let _ = writeln!(out, "\nConfirmed agreements ({CATEGORY_WE_AGREED}):");
        if self.we_agreed.is_empty() {
            let _ = writeln!(out, "  No agreements confirmed in this encounter.");
        } else {
            for a in &self.we_agreed {
                let _ = writeln!(
                    out,
                    "  [{}] {} means {} (from observation #{})",
                    a.category, a.surface_form, a.meaning, a.confirmed_by_event_id
                );
            }
        }

        if let Some(demo) = &self.next_demonstration {
            let _ = writeln!(
                out,
                "\nTry next (manual only, auto-play off): {}\n  Why: {}",
                demo.scene.plain_description(),
                demo.reason
            );
        }
        out
    }
}

/// Multi-partner portable First Contact Phase 2 workspace.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Phase2Workspace {
    pub schema_version: String,
    pub workspace_id: String,
    pub consent: ConsentManifest,
    pub actions: Vec<String>,
    pub objects: Vec<String>,
    pub observations: Vec<Phase2Observation>,
    pub agreements: Vec<Phase2Agreement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub derived_snapshot: Option<BTreeMap<String, PartnerSnapshot>>,
}

impl Phase2Workspace {
    /// Create a new bounded Phase 2 workspace with explicit action/object vocabularies.
    pub fn new(
        workspace_id: impl Into<String>,
        actions: Vec<String>,
        objects: Vec<String>,
    ) -> UtResult<Self> {
        let wid = workspace_id.into();
        validate_label(&wid, "workspace_id")?;
        let valid_list = |xs: &[String], kind: &str| -> UtResult<()> {
            if xs.is_empty() || xs.len() > 64 {
                return Err(UtError::Usage(format!(
                    "Inventory {kind} must contain 1..=64 entries."
                )));
            }
            let mut seen = BTreeSet::new();
            for x in xs {
                validate_label(x, kind)?;
                if !seen.insert(x.as_str()) {
                    return Err(UtError::Usage(format!("Duplicate {kind} label '{x}'.")));
                }
            }
            Ok(())
        };
        valid_list(&actions, "action")?;
        valid_list(&objects, "object")?;
        Ok(Self {
            schema_version: PHASE2_SCHEMA_VERSION.into(),
            workspace_id: wid,
            consent: ConsentManifest::default(),
            actions,
            objects,
            observations: Vec::new(),
            agreements: Vec::new(),
            derived_snapshot: None,
        })
    }

    /// Validate all structural, referential, and size invariants on the workspace.
    pub fn validate(&self) -> UtResult<()> {
        if self.schema_version != PHASE2_SCHEMA_VERSION {
            return Err(UtError::Usage(format!(
                "Unsupported Phase 2 schema version '{}'.",
                self.schema_version
            )));
        }
        validate_label(&self.workspace_id, "workspace_id")?;
        if self.observations.len() > MAX_OBSERVATIONS || self.agreements.len() > MAX_OBSERVATIONS {
            return Err(UtError::Usage(format!(
                "Workspace exceeds maximum {MAX_OBSERVATIONS} entries."
            )));
        }
        for (idx, obs) in self.observations.iter().enumerate() {
            if obs.event_id != idx as u64 + 1 {
                return Err(UtError::Usage(
                    "Observation event IDs must be strictly sequential 1..=N.".into(),
                ));
            }
            validate_label(&obs.partner, "partner")?;
            if let Some(form) = &obs.form {
                form.validate()?;
            }
            match (&obs.outcome, &obs.form, &obs.kind) {
                (DemonstrationOutcome::Observed, None, _) => {
                    return Err(UtError::Usage(format!(
                        "Observed event #{} is missing a SignalForm.",
                        obs.event_id
                    )));
                }
                (_, _, ObservationKind::RuleContrast { scene }) if !scene.valid() => {
                    return Err(UtError::Usage(format!(
                        "Observation #{} has invalid zero scene counts.",
                        obs.event_id
                    )));
                }
                (_, _, ObservationKind::GroundedLexical { action, object })
                    if !self.actions.contains(action) || !self.objects.contains(object) =>
                {
                    return Err(UtError::Usage(format!(
                        "Observation #{} references unknown action/object ({action}, {object}).",
                        obs.event_id
                    )));
                }
                _ => {}
            }
            if let Some(sup_id) = obs.superseded_by
                && (sup_id <= obs.event_id || sup_id > self.observations.len() as u64)
            {
                return Err(UtError::Usage(format!(
                    "Observation #{} has out-of-range superseded_by #{sup_id}.",
                    obs.event_id
                )));
            }
            if let Some(rep_id) = obs.replaces_event_id {
                let valid_link = self.observations.iter().any(|orig| {
                    orig.event_id == rep_id
                        && orig.partner == obs.partner
                        && orig.superseded_by == Some(obs.event_id)
                });
                if !valid_link {
                    return Err(UtError::Usage(format!(
                        "Correction #{} does not validly supersede #{rep_id} for partner '{}'.",
                        obs.event_id, obs.partner
                    )));
                }
            }
        }
        let mut active_keys: BTreeSet<(&str, CanonicalForm)> = BTreeSet::new();
        for ag in &self.agreements {
            validate_label(&ag.agreement_id, "agreement_id")?;
            validate_label(&ag.partner, "partner")?;
            validate_label(&ag.meaning, "meaning")?;
            if ag.active {
                if !active_keys.insert((ag.partner.as_str(), ag.canonical_form.clone())) {
                    return Err(UtError::Usage(format!(
                        "Duplicate active agreement for partner '{}' on '{}'.",
                        ag.partner,
                        ag.canonical_form.label()
                    )));
                }
                if !self.observation_supports_agreement(
                    &ag.partner,
                    ag.confirmed_by_event_id,
                    &ag.canonical_form,
                    &ag.meaning,
                ) {
                    return Err(UtError::Usage(format!(
                        "Active agreement '{}' cites unsupported or superseded observation #{}.",
                        ag.agreement_id, ag.confirmed_by_event_id
                    )));
                }
            }
        }
        Ok(())
    }

    fn observation_supports_agreement(
        &self,
        partner: &str,
        event_id: u64,
        canonical: &CanonicalForm,
        meaning: &str,
    ) -> bool {
        self.observations.iter().any(|obs| {
            obs.event_id == event_id
                && obs.partner == partner
                && obs.outcome == DemonstrationOutcome::Observed
                && obs.superseded_by.is_none()
                && obs
                    .form
                    .as_ref()
                    .is_some_and(|f| &f.canonical() == canonical)
                && match &obs.kind {
                    ObservationKind::GroundedLexical { action, object } => {
                        meaning == action
                            || meaning == object
                            || meaning == format!("{action}:{object}")
                    }
                    ObservationKind::RuleContrast { .. } => CountRule::ALL
                        .iter()
                        .any(|r| r.plain_description() == meaning),
                }
        })
    }

    fn push_observation_checked(&mut self, mut obs: Phase2Observation) -> UtResult<u64> {
        if self.observations.len() >= MAX_OBSERVATIONS {
            return Err(UtError::Usage(format!(
                "Workspace cannot exceed {MAX_OBSERVATIONS} observations."
            )));
        }
        validate_label(&obs.partner, "partner")?;
        if let Some(form) = &obs.form {
            form.validate()?;
        }
        let next_id = self.observations.len() as u64 + 1;
        obs.event_id = next_id;
        self.observations.push(obs);
        self.derived_snapshot = None;
        Ok(next_id)
    }

    /// Record a grounded rule-contrast observation (`SignalForm` paired with `SceneState`) for `partner`.
    pub fn record_rule_observation(
        &mut self,
        partner: &str,
        scene: SceneState,
        form: SignalForm,
    ) -> UtResult<u64> {
        if !scene.valid() {
            return Err(UtError::Usage("Scene counts must all be >= 1.".into()));
        }
        self.push_observation_checked(Phase2Observation {
            event_id: 0,
            partner: partner.into(),
            kind: ObservationKind::RuleContrast { scene },
            form: Some(form),
            outcome: DemonstrationOutcome::Observed,
            replaces_event_id: None,
            superseded_by: None,
            notes: String::new(),
        })
    }

    /// Record a grounded lexical observation (`SignalForm` paired with `action` and `object`) for `partner`.
    pub fn record_lexical_observation(
        &mut self,
        partner: &str,
        form: SignalForm,
        action: &str,
        object: &str,
    ) -> UtResult<u64> {
        if !self.actions.contains(&action.to_string())
            || !self.objects.contains(&object.to_string())
        {
            return Err(UtError::Usage(format!(
                "Unknown action '{action}' or object '{object}' for workspace inventory."
            )));
        }
        self.push_observation_checked(Phase2Observation {
            event_id: 0,
            partner: partner.into(),
            kind: ObservationKind::GroundedLexical {
                action: action.into(),
                object: object.into(),
            },
            form: Some(form),
            outcome: DemonstrationOutcome::Observed,
            replaces_event_id: None,
            superseded_by: None,
            notes: String::new(),
        })
    }

    /// Record a `Skipped` or `Declined` demonstration without creating negative or positive evidence.
    pub fn record_skipped_or_declined(
        &mut self,
        partner: &str,
        kind: ObservationKind,
        outcome: DemonstrationOutcome,
    ) -> UtResult<u64> {
        if outcome == DemonstrationOutcome::Observed {
            return Err(UtError::Usage(
                "Use record_rule_observation or record_lexical_observation for Observed events."
                    .into(),
            ));
        }
        if let ObservationKind::RuleContrast { scene } = kind
            && !scene.valid()
        {
            return Err(UtError::Usage("Scene counts must all be >= 1.".into()));
        }
        self.push_observation_checked(Phase2Observation {
            event_id: 0,
            partner: partner.into(),
            kind,
            form: None,
            outcome,
            replaces_event_id: None,
            superseded_by: None,
            notes: "no evidence recorded".into(),
        })
    }

    /// Correct a prior grounded lexical observation for `partner`, preserving the original raw observation
    /// (`superseded_by = Some(new_id)`) and deactivating ONLY agreements tied to `replaces_event_id`.
    pub fn correct_lexical_observation(
        &mut self,
        partner: &str,
        replaces_event_id: u64,
        form: SignalForm,
        corrected_action: &str,
        corrected_object: &str,
    ) -> UtResult<u64> {
        if !self.actions.contains(&corrected_action.to_string())
            || !self.objects.contains(&corrected_object.to_string())
        {
            return Err(UtError::Usage(format!(
                "Unknown corrected action '{corrected_action}' or object '{corrected_object}'."
            )));
        }
        form.validate()?;
        let valid_target = self.observations.iter().any(|e| {
            e.event_id == replaces_event_id
                && e.partner == partner
                && e.superseded_by.is_none()
                && e.outcome == DemonstrationOutcome::Observed
        });
        if !valid_target {
            return Err(UtError::Usage(format!(
                "Observation #{replaces_event_id} is not an active observed event for partner '{partner}'."
            )));
        }
        let new_id = self.observations.len() as u64 + 1;
        if let Some(old) = self
            .observations
            .iter_mut()
            .find(|e| e.event_id == replaces_event_id)
        {
            old.superseded_by = Some(new_id);
        }
        for ag in &mut self.agreements {
            if ag.partner == partner && ag.confirmed_by_event_id == replaces_event_id && ag.active {
                ag.active = false;
                ag.retracted_reason = Some(format!("superseded by observation #{new_id}"));
            }
        }
        self.push_observation_checked(Phase2Observation {
            event_id: 0,
            partner: partner.into(),
            kind: ObservationKind::GroundedLexical {
                action: corrected_action.into(),
                object: corrected_object.into(),
            },
            form: Some(form),
            outcome: DemonstrationOutcome::Observed,
            replaces_event_id: Some(replaces_event_id),
            superseded_by: None,
            notes: format!("corrected observation #{replaces_event_id}"),
        })
    }

    /// Explicitly confirm a meaning agreement grounded in `event_id` for `partner`.
    pub fn confirm_agreement(
        &mut self,
        partner: &str,
        event_id: u64,
        form: &SignalForm,
        meaning: &str,
    ) -> UtResult<String> {
        validate_label(partner, "partner")?;
        validate_label(meaning, "meaning")?;
        form.validate()?;
        if self.agreements.len() >= MAX_OBSERVATIONS {
            return Err(UtError::Usage(format!(
                "Workspace cannot exceed {MAX_OBSERVATIONS} agreements."
            )));
        }
        let canonical = form.canonical();
        if !self.observation_supports_agreement(partner, event_id, &canonical, meaning) {
            return Err(UtError::Usage(format!(
                "Observation #{event_id} for partner '{partner}' does not support confirming '{meaning}'."
            )));
        }
        for ag in &mut self.agreements {
            if ag.partner == partner && ag.canonical_form == canonical && ag.active {
                ag.active = false;
                ag.retracted_reason = Some(format!("replaced by observation #{event_id}"));
            }
        }
        let ag_id = format!("ag-{}-{}", self.agreements.len() + 1, event_id);
        self.agreements.push(Phase2Agreement {
            agreement_id: ag_id.clone(),
            partner: partner.into(),
            canonical_form: canonical,
            surface_label: form.display_surface(),
            meaning: meaning.into(),
            confirmed_by_event_id: event_id,
            active: true,
            retracted_reason: None,
        });
        self.derived_snapshot = None;
        Ok(ag_id)
    }

    /// Retract a mistaken confirmation by `agreement_id` for `partner`.
    /// Preserves all raw observations intact and narrows ONLY the affected agreement/conclusions.
    pub fn retract_agreement(
        &mut self,
        partner: &str,
        agreement_id: &str,
        reason: &str,
    ) -> UtResult<()> {
        validate_label(partner, "partner")?;
        let target = self
            .agreements
            .iter_mut()
            .find(|ag| ag.partner == partner && ag.agreement_id == agreement_id && ag.active)
            .ok_or_else(|| {
                UtError::Usage(format!(
                    "No active agreement '{agreement_id}' exists for partner '{partner}'."
                ))
            })?;
        target.active = false;
        target.retracted_reason = Some(if reason.trim().is_empty() {
            "retracted by partner".into()
        } else {
            reason.trim().into()
        });
        self.derived_snapshot = None;
        Ok(())
    }

    /// Retract the active confirmation matching `(partner, form)` while preserving raw observations.
    pub fn retract_agreement_for_form(
        &mut self,
        partner: &str,
        form: &SignalForm,
        reason: &str,
    ) -> UtResult<()> {
        form.validate()?;
        let canonical = form.canonical();
        let ag_id = self
            .agreements
            .iter()
            .find(|ag| ag.partner == partner && ag.canonical_form == canonical && ag.active)
            .map(|ag| ag.agreement_id.clone())
            .ok_or_else(|| {
                UtError::Usage(format!(
                    "No active agreement for '{}' exists with partner '{partner}'.",
                    canonical.label()
                ))
            })?;
        self.retract_agreement(partner, &ag_id, reason)
    }

    /// Interpret a queried `SignalForm` strictly within `partner`'s own history.
    /// Unseen forms or unseen partners explicitly return `InterpretationStatus::Unknown` (`abstained = true`).
    pub fn interpret_for_partner(
        &self,
        partner: &str,
        form: &SignalForm,
    ) -> UtResult<PartnerInterpretation> {
        validate_label(partner, "partner")?;
        form.validate()?;
        let canonical = form.canonical();

        // 1. Check active confirmed agreement for (partner, canonical form)
        if let Some(ag) = self
            .agreements
            .iter()
            .rev()
            .find(|a| a.partner == partner && a.canonical_form == canonical && a.active)
        {
            return Ok(PartnerInterpretation {
                partner: partner.into(),
                status: InterpretationStatus::Confident,
                abstained: false,
                meaning: Some(ag.meaning.clone()),
                canonical_form: canonical,
                source_note: format!("confirmed agreement {}", ag.agreement_id),
                competing_meanings: Vec::new(),
                reason: format!(
                    "Confirmed with {partner} at observation #{}.",
                    ag.confirmed_by_event_id
                ),
            });
        }

        // 2. Gather active GroundedLexical observations for (partner, canonical form)
        let matching_obs: Vec<&Phase2Observation> = self
            .observations
            .iter()
            .filter(|o| {
                o.partner == partner
                    && o.outcome == DemonstrationOutcome::Observed
                    && o.superseded_by.is_none()
                    && o.form.as_ref().is_some_and(|f| f.canonical() == canonical)
                    && matches!(o.kind, ObservationKind::GroundedLexical { .. })
            })
            .collect();

        // 3. If confirmation was retracted and no newer active non-retracted observation superseded it,
        // narrow ONLY this retracted conclusion -> Reopened / abstained!
        let latest_retracted_event_id = self
            .agreements
            .iter()
            .filter(|a| {
                a.partner == partner
                    && a.canonical_form == canonical
                    && !a.active
                    && a.retracted_reason
                        .as_deref()
                        .is_some_and(|r| !r.starts_with("superseded") && !r.starts_with("replaced"))
            })
            .map(|a| a.confirmed_by_event_id)
            .max();

        if let Some(ret_ev) = latest_retracted_event_id {
            let has_newer_observation = matching_obs.iter().any(|o| o.event_id > ret_ev);
            if !has_newer_observation {
                return Ok(PartnerInterpretation {
                    partner: partner.into(),
                    status: InterpretationStatus::Reopened,
                    abstained: true,
                    meaning: None,
                    canonical_form: canonical,
                    source_note: "retracted confirmation".into(),
                    competing_meanings: Vec::new(),
                    reason: format!(
                        "Agreement from observation #{ret_ev} was retracted; awaiting new confirmation."
                    ),
                });
            }
        }

        if matching_obs.is_empty() {
            return Ok(PartnerInterpretation {
                partner: partner.into(),
                status: InterpretationStatus::Unknown,
                abstained: true,
                meaning: None,
                canonical_form: canonical,
                source_note: "no observations for partner".into(),
                competing_meanings: Vec::new(),
                reason: format!("No grounded evidence for this form with partner '{partner}'."),
            });
        }

        let mut distinct_objects: BTreeSet<String> = BTreeSet::new();
        let mut distinct_pairs: BTreeSet<String> = BTreeSet::new();
        for o in &matching_obs {
            if let ObservationKind::GroundedLexical { action, object } = &o.kind {
                distinct_objects.insert(object.clone());
                distinct_pairs.insert(format!("{action}:{object}"));
            }
        }

        if distinct_objects.len() == 1 {
            let meaning = distinct_objects.into_iter().next().unwrap_or_default();
            return Ok(PartnerInterpretation {
                partner: partner.into(),
                status: InterpretationStatus::Confident,
                abstained: false,
                meaning: Some(meaning),
                canonical_form: canonical,
                source_note: format!("{} active observation(s)", matching_obs.len()),
                competing_meanings: Vec::new(),
                reason: format!(
                    "Consistent active observations with partner '{partner}' (canonical form match)."
                ),
            });
        }

        Ok(PartnerInterpretation {
            partner: partner.into(),
            status: InterpretationStatus::Ambiguous,
            abstained: true,
            meaning: None,
            canonical_form: canonical,
            source_note: "competing meanings observed".into(),
            competing_meanings: distinct_pairs.into_iter().collect(),
            reason: format!(
                "Multiple competing meanings observed for this form with partner '{partner}'."
            ),
        })
    }

    /// Evaluate open-world count-contrast rules (`[CountRule; 6]` + `H_other`) for `partner`.
    /// `Skipped` and `Declined` demonstrations add zero positive or negative evidence.
    pub fn evaluate_partner_rules(
        &self,
        partner: &str,
        predict: Option<SceneState>,
    ) -> UtResult<RuleEvaluation> {
        validate_label(partner, "partner")?;
        if let Some(s) = predict
            && !s.valid()
        {
            return Err(UtError::Usage(
                "Target predict scene counts must be >= 1.".into(),
            ));
        }

        let mut answered: Vec<(u64, SceneState, &SignalForm)> = Vec::new();
        let mut evidence_event_ids = Vec::new();
        let mut skipped_event_ids = Vec::new();
        let mut skipped_scenes = Vec::new();

        for obs in &self.observations {
            if obs.partner != partner || obs.superseded_by.is_some() {
                continue;
            }
            if let ObservationKind::RuleContrast { scene } = obs.kind {
                match obs.outcome {
                    DemonstrationOutcome::Skipped | DemonstrationOutcome::Declined => {
                        skipped_event_ids.push(obs.event_id);
                        skipped_scenes.push(scene);
                    }
                    DemonstrationOutcome::Observed => {
                        if let Some(form) = &obs.form {
                            answered.push((obs.event_id, scene, form));
                            evidence_event_ids.push(obs.event_id);
                        }
                    }
                }
            }
        }

        Ok(evaluate_rules_from_observations(
            partner,
            &answered,
            &evidence_event_ids,
            &skipped_event_ids,
            &skipped_scenes,
            predict,
        ))
    }

    /// Build the partner-scoped plain-language workbench view separating `"observation"`,
    /// `"possible meaning"`, `"we agreed"`, and raw posteriors.
    pub fn workbench_view(
        &self,
        partner: &str,
        predict: Option<SceneState>,
    ) -> UtResult<WorkbenchView> {
        let rule_eval = self.evaluate_partner_rules(partner, predict)?;

        let mut observations = Vec::new();
        let mut skipped_count = 0usize;
        for obs in &self.observations {
            if obs.partner != partner {
                continue;
            }
            let status = if let Some(sup) = obs.superseded_by {
                format!("corrected by #{sup}")
            } else if obs.outcome != DemonstrationOutcome::Observed {
                skipped_count += 1;
                "skipped (no evidence)".into()
            } else {
                "active".into()
            };
            let (modality, surface_summary) = match &obs.form {
                Some(f) => (f.modality_label().into(), f.display_surface()),
                None => ("none".into(), "(no signal)".into()),
            };
            let context_summary = match &obs.kind {
                ObservationKind::RuleContrast { scene } => scene.plain_description(),
                ObservationKind::GroundedLexical { action, object } => format!("{action} {object}"),
            };
            observations.push(PlainObservation {
                category: CATEGORY_OBSERVATION.into(),
                event_id: obs.event_id,
                modality,
                surface_summary,
                context_summary,
                status,
            });
        }

        let mut we_agreed = Vec::new();
        let mut active_forms: BTreeMap<CanonicalForm, String> = BTreeMap::new();
        let mut retracted_forms: BTreeSet<CanonicalForm> = BTreeSet::new();
        for ag in &self.agreements {
            if ag.partner != partner {
                continue;
            }
            if ag.active {
                active_forms.insert(ag.canonical_form.clone(), ag.meaning.clone());
                we_agreed.push(PlainAgreement {
                    category: CATEGORY_WE_AGREED.into(),
                    agreement_id: ag.agreement_id.clone(),
                    surface_form: ag.surface_label.clone(),
                    meaning: ag.meaning.clone(),
                    confirmed_by_event_id: ag.confirmed_by_event_id,
                });
            } else if ag
                .retracted_reason
                .as_deref()
                .is_some_and(|r| !r.starts_with("superseded") && !r.starts_with("replaced"))
            {
                retracted_forms.insert(ag.canonical_form.clone());
            }
        }

        let mut possible_meanings = Vec::new();
        if rule_eval.status == "outside_known_rules" {
            possible_meanings.push(PlainHypothesis {
                category: CATEGORY_POSSIBLE_MEANING.into(),
                label: "Evidence points to a rule outside the known six patterns".into(),
                epistemic_note: "abstained — do not guess".into(),
                supporting_events: rule_eval.evidence_event_ids.clone(),
                depends_on: Vec::new(),
            });
        } else if let Some(top) = rule_eval.top_rule
            && !rule_eval.evidence_event_ids.is_empty()
        {
            let note = if rule_eval.status == "candidate" {
                "tentative rule — not confirmed as an agreement"
            } else {
                "not enough evidence yet — competing rules remain"
            };
            possible_meanings.push(PlainHypothesis {
                category: CATEGORY_POSSIBLE_MEANING.into(),
                label: format!("Marker may mean {}", top.plain_description()),
                epistemic_note: note.into(),
                supporting_events: rule_eval.evidence_event_ids.clone(),
                depends_on: Vec::new(),
            });
        }

        // Lexical hypotheses per distinct canonical form for this partner (grouped cleanly)
        let mut lexical_by_form: BTreeMap<CanonicalForm, (Vec<u64>, BTreeMap<String, usize>)> =
            BTreeMap::new();
        for obs in &self.observations {
            if obs.partner != partner
                || obs.superseded_by.is_some()
                || obs.outcome != DemonstrationOutcome::Observed
            {
                continue;
            }
            if let (Some(form), ObservationKind::GroundedLexical { object, .. }) =
                (&obs.form, &obs.kind)
            {
                let entry = lexical_by_form
                    .entry(form.canonical())
                    .or_insert_with(|| (Vec::new(), BTreeMap::new()));
                entry.0.push(obs.event_id);
                *entry.1.entry(object.clone()).or_insert(0) += 1;
            }
        }

        let mut lexical_posteriors: BTreeMap<String, BTreeMap<String, f64>> = BTreeMap::new();
        for (cf, (ev_ids, counts)) in &lexical_by_form {
            let total: usize = counts.values().sum();
            let mut dist = BTreeMap::new();
            if total > 0 {
                for (m, &c) in counts {
                    dist.insert(m.clone(), c as f64 / total as f64);
                }
            }
            lexical_posteriors.insert(cf.label(), dist);

            if active_forms.contains_key(cf) {
                continue;
            }
            let note = if retracted_forms.contains(cf) {
                "reopened after mistaken confirmation was retracted"
            } else if counts.len() > 1 {
                "ambiguous across multiple candidates"
            } else {
                "observed guess — not confirmed yet"
            };
            let choices: Vec<String> = counts.keys().cloned().collect();
            possible_meanings.push(PlainHypothesis {
                category: CATEGORY_POSSIBLE_MEANING.into(),
                label: format!("'{}' may relate to {}", cf.label(), choices.join(" or ")),
                epistemic_note: note.into(),
                supporting_events: ev_ids.clone(),
                depends_on: ev_ids.iter().map(|id| format!("obs:{id}")).collect(),
            });
        }

        let diagnostics = RawPosteriorDiagnostics {
            rule_posteriors: rule_eval.posteriors,
            h_other_posterior: rule_eval.h_other_posterior,
            lexical_posteriors,
            next_eig_bits: rule_eval.next_demo.as_ref().map(|d| d.eig_bits),
            discovered_boundaries: rule_eval.discovered_boundaries,
            skipped_or_declined_count: skipped_count,
            abstained: rule_eval.abstained,
        };

        Ok(WorkbenchView {
            partner: partner.into(),
            observations,
            possible_meanings,
            we_agreed,
            next_demonstration: rule_eval.next_demo,
            diagnostics,
        })
    }

    /// Recompute derived cache from raw `observations` and `agreements`.
    pub fn refresh_derived_snapshot(&mut self) -> UtResult<()> {
        let partners: BTreeSet<String> = self
            .observations
            .iter()
            .map(|o| o.partner.clone())
            .collect();
        let mut snap = BTreeMap::new();
        for p in partners {
            let eval = self.evaluate_partner_rules(&p, None)?;
            let active_obs = self
                .observations
                .iter()
                .filter(|o| {
                    o.partner == p
                        && o.superseded_by.is_none()
                        && o.outcome == DemonstrationOutcome::Observed
                })
                .count();
            let active_ag = self
                .agreements
                .iter()
                .filter(|a| a.partner == p && a.active)
                .count();
            snap.insert(
                p,
                PartnerSnapshot {
                    active_observation_count: active_obs,
                    active_agreement_count: active_ag,
                    h_other_posterior: eval.h_other_posterior,
                    top_rule: eval.top_rule,
                },
            );
        }
        self.derived_snapshot = Some(snap);
        Ok(())
    }

    /// Serialize the validated workspace to pretty JSON.
    pub fn to_json_pretty(&self) -> UtResult<String> {
        self.validate()?;
        serde_json::to_string_pretty(self).map_err(UtError::from)
    }

    /// Deserialize and validate a workspace from JSON, clearing and recomputing derived caches
    /// strictly from raw observations and agreements.
    pub fn from_json_str(raw: &str) -> UtResult<Self> {
        if raw.len() as u64 > MAX_PHASE2_JSON_BYTES {
            return Err(UtError::Usage("Phase 2 session exceeds 8 MiB.".into()));
        }
        let mut ws: Self = serde_json::from_str(raw)?;
        ws.derived_snapshot = None;
        ws.validate()?;
        ws.refresh_derived_snapshot()?;
        Ok(ws)
    }

    /// Save workspace JSON to a non-symlink regular destination.
    pub fn save_to_file(&self, path: impl AsRef<Path>) -> UtResult<()> {
        let p = path.as_ref();
        if fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(UtError::SecurityRefusal {
                code: "SYMLINK_OUTPUT".into(),
                message: "Refusing to write Phase 2 session through a symlink.".into(),
            });
        }
        let encoded = self.to_json_pretty()?;
        fs::write(p, encoded).map_err(UtError::from)
    }

    /// Load and validate a Phase 2 workspace from a regular non-symlink JSON file.
    pub fn load_from_file(path: impl AsRef<Path>) -> UtResult<Self> {
        let p = path.as_ref();
        let meta = fs::symlink_metadata(p)?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err(UtError::SecurityRefusal {
                code: "SYMLINK_OR_NON_REGULAR".into(),
                message: "Phase 2 session input must be a regular non-symlink file.".into(),
            });
        }
        let mut raw = Vec::new();
        fs::File::open(p)?
            .take(MAX_PHASE2_JSON_BYTES + 1)
            .read_to_end(&mut raw)?;
        if raw.len() as u64 > MAX_PHASE2_JSON_BYTES {
            return Err(UtError::Usage("Phase 2 session exceeds 8 MiB.".into()));
        }
        let s = std::str::from_utf8(&raw)
            .map_err(|_| UtError::Usage("Phase 2 session file must be valid UTF-8 JSON.".into()))?;
        Self::from_json_str(s)
    }
}

// ============================================================================
// Hidden-Boundary Marker Discovery + Open-World Bayesian Evaluation
// ============================================================================

#[derive(Debug, Clone)]
enum InferredMarkings {
    InsufficientContrast,
    UnexplainedSurfaceVariation,
    Resolved {
        /// Up to 2 polarity assignments (only 2 if genuinely symmetric surface contrast).
        polarities: Vec<Vec<bool>>,
        hypotheses: Vec<MarkerBoundaryHypothesis>,
    },
}

fn discover_glyph_marker(
    forms: &[&SignalForm],
) -> Result<(Vec<Vec<bool>>, MarkerBoundaryHypothesis), bool> {
    // Extract normalized concatenated strings + token vectors.
    let strings: Vec<String> = forms
        .iter()
        .filter_map(|f| f.normalized_glyph_string())
        .collect();
    let token_lists: Vec<Vec<String>> = forms
        .iter()
        .filter_map(|f| match f {
            SignalForm::Glyphs { tokens } => Some(
                tokens
                    .iter()
                    .map(|t| t.trim().to_lowercase())
                    .filter(|t| !t.is_empty())
                    .collect(),
            ),
            SignalForm::ToneContour { .. } => None,
        })
        .collect();

    let distinct: BTreeSet<&str> = strings.iter().map(String::as_str).collect();
    if distinct.len() <= 1 {
        return Err(false); // Insufficient contrast
    }

    #[derive(Clone)]
    struct Candidate {
        mask: Vec<bool>,
        stem_matches: usize,
        marked_count: usize,
        affix_len: usize,
        kind: String,
        repr: String,
    }

    let mut candidates: Vec<Candidate> = Vec::new();
    let n = strings.len();

    // 1. Separated token markers (when multi-token forms exist)
    let all_tokens: BTreeSet<&str> = token_lists
        .iter()
        .flat_map(|v| v.iter().map(String::as_str))
        .collect();
    if token_lists.iter().any(|v| v.len() > 1) {
        for tok in all_tokens {
            let mask: Vec<bool> = token_lists
                .iter()
                .map(|v| v.iter().any(|t| t == tok))
                .collect();
            let marked_count = mask.iter().filter(|&&m| m).count();
            if marked_count == 0 || marked_count == n {
                continue;
            }
            let unmarked_joined: BTreeSet<String> = token_lists
                .iter()
                .zip(&mask)
                .filter(|(_, m)| !**m)
                .map(|(v, _)| v.join(""))
                .collect();
            let stem_matches = token_lists
                .iter()
                .zip(&mask)
                .filter(|(_, m)| **m)
                .filter(|(v, _)| {
                    let stripped: String = v
                        .iter()
                        .filter(|t| t.as_str() != tok)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join("");
                    !stripped.is_empty() && unmarked_joined.contains(&stripped)
                })
                .count();
            candidates.push(Candidate {
                mask,
                stem_matches,
                marked_count,
                affix_len: tok.chars().count(),
                kind: "token".into(),
                repr: tok.into(),
            });
        }
    }

    // 2. Hidden suffix & prefix boundaries over concatenated glyph strings
    let mut suffixes: BTreeSet<String> = BTreeSet::new();
    let mut prefixes: BTreeSet<String> = BTreeSet::new();
    for s in &strings {
        let char_indices: Vec<usize> = s.char_indices().map(|(i, _)| i).collect();
        let len = char_indices.len();
        for &start in char_indices.iter().skip(1) {
            let suf = &s[start..];
            if suf.chars().count() <= 16 {
                suffixes.insert(suf.to_string());
            }
        }
        for &end in char_indices.iter().skip(1).take(len.saturating_sub(1)) {
            let pre = &s[..end];
            if pre.chars().count() <= 16 {
                prefixes.insert(pre.to_string());
            }
        }
    }

    for suf in suffixes {
        let mask: Vec<bool> = strings
            .iter()
            .map(|s| s.ends_with(&suf) && s.len() > suf.len())
            .collect();
        let marked_count = mask.iter().filter(|&&m| m).count();
        if marked_count == 0 || marked_count == n {
            continue;
        }
        let unmarked: BTreeSet<&str> = strings
            .iter()
            .zip(&mask)
            .filter(|(_, m)| !**m)
            .map(|(s, _)| s.as_str())
            .collect();
        let stem_matches = strings
            .iter()
            .zip(&mask)
            .filter(|(_, m)| **m)
            .filter(|(s, _)| unmarked.contains(&s[..s.len() - suf.len()]))
            .count();
        candidates.push(Candidate {
            mask,
            stem_matches,
            marked_count,
            affix_len: suf.chars().count(),
            kind: "suffix".into(),
            repr: suf,
        });
    }

    for pre in prefixes {
        let mask: Vec<bool> = strings
            .iter()
            .map(|s| s.starts_with(&pre) && s.len() > pre.len())
            .collect();
        let marked_count = mask.iter().filter(|&&m| m).count();
        if marked_count == 0 || marked_count == n {
            continue;
        }
        let unmarked: BTreeSet<&str> = strings
            .iter()
            .zip(&mask)
            .filter(|(_, m)| !**m)
            .map(|(s, _)| s.as_str())
            .collect();
        let stem_matches = strings
            .iter()
            .zip(&mask)
            .filter(|(_, m)| **m)
            .filter(|(s, _)| unmarked.contains(&s[pre.len()..]))
            .count();
        candidates.push(Candidate {
            mask,
            stem_matches,
            marked_count,
            affix_len: pre.chars().count(),
            kind: "prefix".into(),
            repr: pre,
        });
    }

    if let Some(best) = candidates
        .into_iter()
        .filter(|c| c.stem_matches > 0 || (c.affix_len >= 2 && c.marked_count >= 2))
        .max_by(|a, b| {
            a.stem_matches
                .cmp(&b.stem_matches)
                .then(a.affix_len.cmp(&b.affix_len))
                .then(a.marked_count.cmp(&b.marked_count))
                .then_with(|| b.repr.cmp(&a.repr))
        })
    {
        return Ok((
            vec![best.mask],
            MarkerBoundaryHypothesis {
                modality: "glyphs".into(),
                kind: best.kind,
                marker_repr: best.repr,
                stem_matches: best.stem_matches,
            },
        ));
    }

    // 3. Two distinct un-split forms fallback (only when exactly 2 distinct forms exist)
    if distinct.len() == 2 {
        let mut iter = distinct.into_iter();
        let f0 = iter.next().unwrap_or_default();
        let f1 = iter.next().unwrap_or_default();
        let len0 = f0.chars().count();
        let len1 = f1.chars().count();
        if len0 != len1 {
            let longer = if len1 > len0 { f1 } else { f0 };
            let mask: Vec<bool> = strings.iter().map(|s| s == longer).collect();
            return Ok((
                vec![mask],
                MarkerBoundaryHypothesis {
                    modality: "glyphs".into(),
                    kind: "form_length_contrast".into(),
                    marker_repr: longer.into(),
                    stem_matches: 0,
                },
            ));
        }
        let mask_a: Vec<bool> = strings.iter().map(|s| s == f0).collect();
        let mask_b: Vec<bool> = strings.iter().map(|s| s == f1).collect();
        return Ok((
            vec![mask_a, mask_b],
            MarkerBoundaryHypothesis {
                modality: "glyphs".into(),
                kind: "symmetric_form_contrast".into(),
                marker_repr: format!("{f0} / {f1}"),
                stem_matches: 0,
            },
        ));
    }

    // If only 1 longer candidate form has been observed among uniform shorter stems in <= 4 turns,
    // wait for one more contrasting probe so a recurring affix can be confirmed; otherwise 3+ distinct
    // unexplainable forms trigger abstention.
    let lens: Vec<usize> = distinct.iter().map(|s| s.chars().count()).collect();
    Err(!is_single_longer_outlier(n, &lens))
}

fn is_single_longer_outlier(n: usize, distinct_lens: &[usize]) -> bool {
    let min_len = distinct_lens.iter().copied().min().unwrap_or(0);
    let max_len = distinct_lens.iter().copied().max().unwrap_or(0);
    let non_min_count = distinct_lens.iter().filter(|&&l| l > min_len).count();
    n <= 4
        && min_len < max_len
        && non_min_count == 1
        && distinct_lens.iter().all(|&l| l == min_len || l == max_len)
}

fn format_interval_slice(ivs: &[i16]) -> String {
    ivs.iter()
        .map(|d| format!("{d:+}"))
        .collect::<Vec<_>>()
        .join(",")
}

fn discover_tone_marker(
    forms: &[&SignalForm],
) -> Result<(Vec<Vec<bool>>, MarkerBoundaryHypothesis), bool> {
    let intervals: Vec<Vec<i16>> = forms.iter().filter_map(|f| f.intervals_st()).collect();
    let distinct: BTreeSet<&Vec<i16>> = intervals.iter().collect();
    if distinct.len() <= 1 {
        return Err(false); // Insufficient contrast
    }

    #[derive(Clone)]
    struct Candidate {
        mask: Vec<bool>,
        stem_matches: usize,
        marked_count: usize,
        affix_len: usize,
        kind: String,
        repr: String,
    }

    let mut candidates: Vec<Candidate> = Vec::new();
    let n = intervals.len();

    let mut suf_set: BTreeSet<Vec<i16>> = BTreeSet::new();
    let mut pre_set: BTreeSet<Vec<i16>> = BTreeSet::new();
    for iv in &intervals {
        if iv.len() >= 2 {
            for split in 1..iv.len() {
                suf_set.insert(iv[split..].to_vec());
                pre_set.insert(iv[..split].to_vec());
            }
        }
    }

    for suf in suf_set {
        let mask: Vec<bool> = intervals
            .iter()
            .map(|iv| iv.len() > suf.len() && iv.ends_with(&suf))
            .collect();
        let marked_count = mask.iter().filter(|&&m| m).count();
        if marked_count == 0 || marked_count == n {
            continue;
        }
        let unmarked: BTreeSet<&[i16]> = intervals
            .iter()
            .zip(&mask)
            .filter(|(_, m)| !**m)
            .map(|(iv, _)| iv.as_slice())
            .collect();
        let stem_matches = intervals
            .iter()
            .zip(&mask)
            .filter(|(_, m)| **m)
            .filter(|(iv, _)| unmarked.contains(&iv[..iv.len() - suf.len()]))
            .count();
        candidates.push(Candidate {
            mask,
            stem_matches,
            marked_count,
            affix_len: suf.len(),
            kind: "suffix_interval".into(),
            repr: format_interval_slice(&suf),
        });
    }

    for pre in pre_set {
        let mask: Vec<bool> = intervals
            .iter()
            .map(|iv| iv.len() > pre.len() && iv.starts_with(&pre))
            .collect();
        let marked_count = mask.iter().filter(|&&m| m).count();
        if marked_count == 0 || marked_count == n {
            continue;
        }
        let unmarked: BTreeSet<&[i16]> = intervals
            .iter()
            .zip(&mask)
            .filter(|(_, m)| !**m)
            .map(|(iv, _)| iv.as_slice())
            .collect();
        let stem_matches = intervals
            .iter()
            .zip(&mask)
            .filter(|(_, m)| **m)
            .filter(|(iv, _)| unmarked.contains(&iv[pre.len()..]))
            .count();
        candidates.push(Candidate {
            mask,
            stem_matches,
            marked_count,
            affix_len: pre.len(),
            kind: "prefix_interval".into(),
            repr: format_interval_slice(&pre),
        });
    }

    if let Some(best) = candidates
        .into_iter()
        .filter(|c| c.stem_matches > 0 || c.marked_count >= 2)
        .max_by(|a, b| {
            a.stem_matches
                .cmp(&b.stem_matches)
                .then(a.affix_len.cmp(&b.affix_len))
                .then(a.marked_count.cmp(&b.marked_count))
                .then_with(|| b.repr.cmp(&a.repr))
        })
    {
        return Ok((
            vec![best.mask],
            MarkerBoundaryHypothesis {
                modality: "tone_contour".into(),
                kind: best.kind,
                marker_repr: best.repr,
                stem_matches: best.stem_matches,
            },
        ));
    }

    if distinct.len() == 2 {
        let mut iter = distinct.into_iter();
        let c0 = iter.next().cloned().unwrap_or_default();
        let c1 = iter.next().cloned().unwrap_or_default();
        if c0.len() != c1.len() {
            let longer = if c1.len() > c0.len() { &c1 } else { &c0 };
            let mask: Vec<bool> = intervals.iter().map(|iv| iv == longer).collect();
            return Ok((
                vec![mask],
                MarkerBoundaryHypothesis {
                    modality: "tone_contour".into(),
                    kind: "contour_length_contrast".into(),
                    marker_repr: format_interval_slice(longer),
                    stem_matches: 0,
                },
            ));
        }
        let flat0 = c0.iter().all(|&d| d == 0);
        let flat1 = c1.iter().all(|&d| d == 0);
        if flat0 ^ flat1 {
            let marked_iv = if flat0 { &c1 } else { &c0 };
            let mask: Vec<bool> = intervals.iter().map(|iv| iv == marked_iv).collect();
            return Ok((
                vec![mask],
                MarkerBoundaryHypothesis {
                    modality: "tone_contour".into(),
                    kind: "contour_pitch_movement".into(),
                    marker_repr: format_interval_slice(marked_iv),
                    stem_matches: 0,
                },
            ));
        }
        let mask_a: Vec<bool> = intervals.iter().map(|iv| iv == &c0).collect();
        let mask_b: Vec<bool> = intervals.iter().map(|iv| iv == &c1).collect();
        return Ok((
            vec![mask_a, mask_b],
            MarkerBoundaryHypothesis {
                modality: "tone_contour".into(),
                kind: "symmetric_contour_contrast".into(),
                marker_repr: format!(
                    "{} / {}",
                    format_interval_slice(&c0),
                    format_interval_slice(&c1)
                ),
                stem_matches: 0,
            },
        ));
    }

    let lens: Vec<usize> = distinct.iter().map(|iv| iv.len()).collect();
    Err(!is_single_longer_outlier(n, &lens))
}

fn discover_markings(answered: &[(u64, SceneState, &SignalForm)]) -> InferredMarkings {
    if answered.is_empty() {
        return InferredMarkings::InsufficientContrast;
    }

    let mut glyph_indices = Vec::new();
    let mut glyph_forms = Vec::new();
    let mut tone_indices = Vec::new();
    let mut tone_forms = Vec::new();

    for (idx, &(_, _, form)) in answered.iter().enumerate() {
        match form {
            SignalForm::Glyphs { .. } => {
                glyph_indices.push(idx);
                glyph_forms.push(form);
            }
            SignalForm::ToneContour { .. } => {
                tone_indices.push(idx);
                tone_forms.push(form);
            }
        }
    }

    let mut hypotheses = Vec::new();
    let mut glyph_masks: Option<Vec<Vec<bool>>> = None;
    let mut tone_masks: Option<Vec<Vec<bool>>> = None;

    if !glyph_forms.is_empty() {
        match discover_glyph_marker(&glyph_forms) {
            Ok((masks, hyp)) => {
                hypotheses.push(hyp);
                glyph_masks = Some(masks);
            }
            Err(true) => return InferredMarkings::UnexplainedSurfaceVariation,
            Err(false) => {
                if tone_forms.is_empty() {
                    return InferredMarkings::InsufficientContrast;
                }
            }
        }
    }
    if !tone_forms.is_empty() {
        match discover_tone_marker(&tone_forms) {
            Ok((masks, hyp)) => {
                hypotheses.push(hyp);
                tone_masks = Some(masks);
            }
            Err(true) => return InferredMarkings::UnexplainedSurfaceVariation,
            Err(false) => {
                if glyph_masks.is_none() {
                    return InferredMarkings::InsufficientContrast;
                }
            }
        }
    }

    let n = answered.len();
    let g_variants = glyph_masks.unwrap_or_else(|| vec![vec![false; glyph_indices.len()]]);
    let t_variants = tone_masks.unwrap_or_else(|| vec![vec![false; tone_indices.len()]]);

    let mut polarities = Vec::new();
    for gv in &g_variants {
        for tv in &t_variants {
            let mut combined = vec![false; n];
            for (&orig_idx, &m) in glyph_indices.iter().zip(gv) {
                combined[orig_idx] = m;
            }
            for (&orig_idx, &m) in tone_indices.iter().zip(tv) {
                combined[orig_idx] = m;
            }
            let any_m = combined.iter().any(|&b| b);
            let any_p = combined.iter().any(|&b| !b);
            if any_m && any_p {
                polarities.push(combined);
            }
        }
    }

    if polarities.is_empty() {
        InferredMarkings::InsufficientContrast
    } else {
        InferredMarkings::Resolved {
            polarities,
            hypotheses,
        }
    }
}

fn entropy_bits(probs: &[f64]) -> f64 {
    probs
        .iter()
        .filter(|&&p| p > 1e-12)
        .map(|&p| -p * p.log2())
        .sum()
}

fn scene_from_dim_count(dim: usize, count: u8) -> SceneState {
    match dim {
        0 => SceneState::new(count, 1, 1),
        1 => SceneState::new(1, count, 1),
        _ => SceneState::new(1, 1, count),
    }
}

fn compound_scene_for_dim(dim: usize, count: u8) -> SceneState {
    match dim {
        0 => SceneState::new(count, 2, 2),
        1 => SceneState::new(2, count, 2),
        _ => SceneState::new(2, 2, count),
    }
}

struct SinglePolarityPosterior {
    posteriors: [f64; 6],
    h_other_posterior: f64,
    top_rule: Option<CountRule>,
    next_demo: Option<RuleDemoProposal>,
    outcome: RuleOutcome,
    predicted_marker: Option<bool>,
    predicted_prob: Option<f64>,
    status: &'static str,
}

fn evaluate_single_polarity(
    answered: &[(u64, SceneState, &SignalForm)],
    mark_flags: &[bool],
    skipped_scenes: &[SceneState],
    predict: Option<SceneState>,
) -> SinglePolarityPosterior {
    let mut scene_counts: Vec<(SceneState, usize, usize)> = Vec::new();
    let mut marked = false;
    let mut plain = false;

    for (&(_, s, _), &is_marked) in answered.iter().zip(mark_flags) {
        marked |= is_marked;
        plain |= !is_marked;
        if let Some((_, m, p)) = scene_counts.iter_mut().find(|(sc, _, _)| *sc == s) {
            if is_marked {
                *m += 1;
            } else {
                *p += 1;
            }
        } else {
            scene_counts.push((s, usize::from(is_marked), usize::from(!is_marked)));
        }
    }

    let eps = BAYES_EPSILON;
    let one_m = 1.0 - eps;

    let mut log_scores = [0.0f64; 7];
    let rule_prior = (1.0 - BAYES_OTHER_PRIOR) / 6.0;
    for (idx, rule) in CountRule::ALL.iter().enumerate() {
        let mut ll = rule_prior.ln();
        for &(s, m, p) in &scene_counts {
            let (match_cnt, mismatch_cnt) = if rule.marked(s) { (m, p) } else { (p, m) };
            ll += match_cnt as f64 * one_m.ln() + mismatch_cnt as f64 * eps.ln();
        }
        log_scores[idx] = ll;
    }

    let mut ll_other = BAYES_OTHER_PRIOR.ln();
    for &(_s, m, p) in &scene_counts {
        let l1 = 0.5 * one_m.powi(m as i32) * eps.powi(p as i32);
        let l0 = 0.5 * eps.powi(m as i32) * one_m.powi(p as i32);
        ll_other += (l1 + l0).max(1e-300).ln();
    }
    log_scores[6] = ll_other;

    let max_ll = log_scores.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let weights: Vec<f64> = log_scores.iter().map(|&x| (x - max_ll).exp()).collect();
    let norm: f64 = weights.iter().sum();
    let probs: Vec<f64> = weights.iter().map(|&w| w / norm).collect();

    let mut posteriors = [0.0f64; 6];
    posteriors.copy_from_slice(&probs[..6]);
    let h_other_posterior = probs[6];

    let top_rule = posteriors
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .map(|(i, _)| CountRule::ALL[i]);
    let top_prob = top_rule
        .and_then(|r| {
            CountRule::ALL
                .iter()
                .position(|&x| x == r)
                .and_then(|i| posteriors.get(i).copied())
        })
        .unwrap_or(0.0);

    let marked_likelihood = |s: SceneState| -> [f64; 7] {
        let mut p_m = [0.0f64; 7];
        for (idx, rule) in CountRule::ALL.iter().enumerate() {
            p_m[idx] = if rule.marked(s) { one_m } else { eps };
        }
        p_m[6] = if let Some(&(_, m, p)) = scene_counts.iter().find(|(sc, _, _)| *sc == s) {
            let w1 = one_m.powi(m as i32) * eps.powi(p as i32);
            let w0 = eps.powi(m as i32) * one_m.powi(p as i32);
            let denom = (w1 + w0).max(1e-300);
            let pz1 = w1 / denom;
            pz1 * one_m + (1.0 - pz1) * eps
        } else {
            0.5
        };
        p_m
    };

    let evaluate_probe = |s: SceneState, is_falsification: bool| -> RuleDemoProposal {
        let p_m = marked_likelihood(s);
        let marginal_m: f64 = probs.iter().zip(p_m.iter()).map(|(&pr, &l)| pr * l).sum();
        let marginal_p = (1.0 - marginal_m).max(1e-12);
        let post_m: Vec<f64> = probs
            .iter()
            .zip(p_m.iter())
            .map(|(&pr, &l)| pr * l / marginal_m.max(1e-12))
            .collect();
        let post_p: Vec<f64> = probs
            .iter()
            .zip(p_m.iter())
            .map(|(&pr, &l)| pr * (1.0 - l) / marginal_p)
            .collect();
        let current_h = entropy_bits(&probs);
        let exp_h = marginal_m * entropy_bits(&post_m) + (1.0 - marginal_m) * entropy_bits(&post_p);
        let eig_bits = (current_h - exp_h).max(0.0);
        let cost = s.demonstration_cost();
        let score_per_cost = eig_bits / cost;

        let argmax = |v: &[f64]| {
            v[..6]
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .map(|(i, _)| CountRule::ALL[i])
        };
        let reason = if s == SceneState::base() && !plain {
            "Show 1 object, 1 actor, 1 trip first to observe an unmarked baseline example.".into()
        } else if is_falsification {
            format!(
                "Show {} to test the boundary and make sure no unknown rule explains the replies.",
                s.plain_description()
            )
        } else if let (Some(rm), Some(rp)) = (argmax(&post_m), argmax(&post_p))
            && rm != rp
        {
            format!(
                "Show {} to distinguish '{}' (if marked) from '{}' (if plain).",
                s.plain_description(),
                rm.plain_description(),
                rp.plain_description()
            )
        } else {
            format!(
                "Show {} to test whether the leading rule holds across a fresh contrast.",
                s.plain_description()
            )
        };
        RuleDemoProposal {
            scene: s,
            eig_bits,
            cost_estimate: cost,
            score_per_cost,
            reason,
            auto_play: false,
        }
    };

    let seen_scene = |s: SceneState| scene_counts.iter().any(|(sc, _, _)| *sc == s);
    let mut falsification_targets = Vec::new();
    if let Some(best) = top_rule
        && top_prob >= 0.50
        && h_other_posterior < 0.45
    {
        let dim = best.dimension();
        for candidate in [
            SceneState::base(),
            scene_from_dim_count(dim, 2),
            scene_from_dim_count(dim, 3),
            scene_from_dim_count(dim, 4),
            SceneState::new(2, 2, 2),
            compound_scene_for_dim(dim, 3),
            compound_scene_for_dim(dim, 4),
        ] {
            if !seen_scene(candidate) && !skipped_scenes.contains(&candidate) {
                falsification_targets.push(candidate);
            }
        }
    }

    let pool: [SceneState; 19] = [
        SceneState::base(),
        SceneState::new(2, 1, 1),
        SceneState::new(1, 2, 1),
        SceneState::new(1, 1, 2),
        SceneState::new(3, 1, 1),
        SceneState::new(1, 3, 1),
        SceneState::new(1, 1, 3),
        SceneState::new(4, 1, 1),
        SceneState::new(1, 4, 1),
        SceneState::new(1, 1, 4),
        SceneState::new(2, 2, 2),
        SceneState::new(3, 2, 2),
        SceneState::new(2, 3, 2),
        SceneState::new(2, 2, 3),
        SceneState::new(4, 2, 2),
        SceneState::new(2, 4, 2),
        SceneState::new(2, 2, 4),
        SceneState::new(2, 2, 1),
        SceneState::new(1, 2, 2),
    ];

    let top_has_mismatch = top_rule.is_some_and(|r| {
        scene_counts
            .iter()
            .any(|&(s, m, p)| if r.marked(s) { p > 0 } else { m > 0 })
    });

    let settled =
        h_other_posterior >= 0.65 || (top_prob >= 0.90 && falsification_targets.is_empty());
    let next_demo = if skipped_scenes.len() >= MAX_PHASE2_DECLINES
        || answered.len() >= MAX_BAYES_PROBES
        || settled
    {
        None
    } else if !plain
        && !seen_scene(SceneState::base())
        && !skipped_scenes.contains(&SceneState::base())
    {
        Some(evaluate_probe(SceneState::base(), false))
    } else if !falsification_targets.is_empty() && top_prob >= 0.85 {
        falsification_targets
            .iter()
            .map(|&s| evaluate_probe(s, true))
            .max_by(|a, b| {
                a.score_per_cost
                    .total_cmp(&b.score_per_cost)
                    .then_with(|| b.cost_estimate.total_cmp(&a.cost_estimate))
            })
    } else {
        pool.iter()
            .filter(|s| !skipped_scenes.contains(s))
            .map(|&s| {
                let mut prop = evaluate_probe(s, false);
                if !seen_scene(s) {
                    prop.score_per_cost += 1e-6;
                }
                prop
            })
            .max_by(|a, b| {
                a.score_per_cost
                    .total_cmp(&b.score_per_cost)
                    .then_with(|| b.cost_estimate.total_cmp(&a.cost_estimate))
            })
    };

    let unresolved_contradiction = top_has_mismatch && !falsification_targets.is_empty();
    let (predicted_marker, predicted_prob, outcome) = if h_other_posterior >= 0.45 {
        (None, Some(0.5), RuleOutcome::OutsideKnownRules)
    } else if !(marked && plain) {
        (None, None, RuleOutcome::Withheld)
    } else if let Some(s) = predict {
        let p_yes: f64 = CountRule::ALL
            .iter()
            .zip(posteriors.iter())
            .map(|(r, &p)| if r.marked(s) { p } else { 0.0 })
            .sum();
        let p_no: f64 = CountRule::ALL
            .iter()
            .zip(posteriors.iter())
            .map(|(r, &p)| if r.marked(s) { 0.0 } else { p })
            .sum();
        let q = p_yes + 0.5 * h_other_posterior;
        if !unresolved_contradiction && h_other_posterior < 0.20 && p_yes >= 0.85 {
            (Some(true), Some(q), RuleOutcome::Answer(true))
        } else if !unresolved_contradiction && h_other_posterior < 0.20 && p_no >= 0.85 {
            (Some(false), Some(q), RuleOutcome::Answer(false))
        } else {
            (None, Some(q), RuleOutcome::Withheld)
        }
    } else {
        (None, None, RuleOutcome::Withheld)
    };

    let status = if h_other_posterior >= 0.45 {
        "outside_known_rules"
    } else if !(marked && plain) {
        "insufficient"
    } else if top_prob >= 0.85 && h_other_posterior < 0.25 {
        "candidate"
    } else {
        "ambiguous"
    };

    SinglePolarityPosterior {
        posteriors,
        h_other_posterior,
        top_rule,
        next_demo,
        outcome,
        predicted_marker,
        predicted_prob,
        status,
    }
}

fn evaluate_rules_from_observations(
    partner: &str,
    answered: &[(u64, SceneState, &SignalForm)],
    evidence_event_ids: &[u64],
    skipped_event_ids: &[u64],
    skipped_scenes: &[SceneState],
    predict: Option<SceneState>,
) -> RuleEvaluation {
    let default_proposal = |reason: String| {
        if skipped_scenes.len() >= MAX_PHASE2_DECLINES {
            return None;
        }
        let candidates = [
            SceneState::base(),
            SceneState::new(2, 1, 1),
            SceneState::new(1, 2, 1),
            SceneState::new(1, 1, 2),
            SceneState::new(3, 1, 1),
            SceneState::new(1, 3, 1),
            SceneState::new(1, 1, 3),
            SceneState::new(2, 2, 2),
            SceneState::new(4, 1, 1),
            SceneState::new(1, 4, 1),
            SceneState::new(1, 1, 4),
        ];
        candidates
            .into_iter()
            .find(|s| !skipped_scenes.contains(s) && answered.iter().all(|(_, seen, _)| seen != s))
            .map(|scene| {
                let cost = scene.demonstration_cost();
                RuleDemoProposal {
                    scene,
                    eig_bits: 0.5,
                    cost_estimate: cost,
                    score_per_cost: 0.5 / cost,
                    reason,
                    auto_play: false,
                }
            })
    };

    let uniform_posteriors = || -> BTreeMap<String, f64> {
        let p = (1.0 - BAYES_OTHER_PRIOR) / 6.0;
        CountRule::ALL
            .iter()
            .map(|r| (r.plain_description().into(), p))
            .collect()
    };

    match discover_markings(answered) {
        InferredMarkings::InsufficientContrast => RuleEvaluation {
            partner: partner.into(),
            status: "insufficient".into(),
            posteriors: uniform_posteriors(),
            h_other_posterior: BAYES_OTHER_PRIOR,
            top_rule: None,
            outcome: RuleOutcome::Withheld,
            abstained: true,
            predicted_marker: None,
            predicted_prob: None,
            evidence_event_ids: evidence_event_ids.to_vec(),
            skipped_event_ids: skipped_event_ids.to_vec(),
            discovered_boundaries: Vec::new(),
            next_demo: default_proposal(
                "Observe a contrasting scene to see whether a marker form appears.".into(),
            ),
        },
        InferredMarkings::UnexplainedSurfaceVariation => RuleEvaluation {
            partner: partner.into(),
            status: "outside_known_rules".into(),
            posteriors: CountRule::ALL
                .iter()
                .map(|r| (r.plain_description().into(), 0.05))
                .collect(),
            h_other_posterior: 0.70,
            top_rule: None,
            outcome: RuleOutcome::OutsideKnownRules,
            abstained: true,
            predicted_marker: None,
            predicted_prob: Some(0.5),
            evidence_event_ids: evidence_event_ids.to_vec(),
            skipped_event_ids: skipped_event_ids.to_vec(),
            discovered_boundaries: Vec::new(),
            next_demo: None,
        },
        InferredMarkings::Resolved {
            polarities,
            hypotheses,
        } => {
            let mut results: Vec<SinglePolarityPosterior> = polarities
                .iter()
                .map(|flags| evaluate_single_polarity(answered, flags, skipped_scenes, predict))
                .collect();

            if results.len() == 1 {
                let res = results.remove(0);
                let posteriors = CountRule::ALL
                    .iter()
                    .zip(res.posteriors)
                    .map(|(r, p)| (r.plain_description().into(), p))
                    .collect();
                let abstained = !matches!(res.outcome, RuleOutcome::Answer(_));
                return RuleEvaluation {
                    partner: partner.into(),
                    status: res.status.into(),
                    posteriors,
                    h_other_posterior: res.h_other_posterior,
                    top_rule: res.top_rule,
                    outcome: res.outcome,
                    abstained,
                    predicted_marker: res.predicted_marker,
                    predicted_prob: res.predicted_prob,
                    evidence_event_ids: evidence_event_ids.to_vec(),
                    skipped_event_ids: skipped_event_ids.to_vec(),
                    discovered_boundaries: hypotheses,
                    next_demo: res.next_demo,
                };
            }

            // Multiple symmetric polarities: abstain whenever polarities disagree!
            let all_agree_answer = results.first().and_then(|first| {
                if let RuleOutcome::Answer(ans) = first.outcome
                    && results
                        .iter()
                        .all(|r| r.outcome == RuleOutcome::Answer(ans))
                {
                    Some(ans)
                } else {
                    None
                }
            });
            let all_outside = results
                .iter()
                .all(|r| r.outcome == RuleOutcome::OutsideKnownRules);

            let (outcome, predicted_marker, status) = match all_agree_answer {
                Some(ans) => (RuleOutcome::Answer(ans), Some(ans), "candidate"),
                None if all_outside => {
                    (RuleOutcome::OutsideKnownRules, None, "outside_known_rules")
                }
                None => (RuleOutcome::Withheld, None, "ambiguous"),
            };

            let mut avg_post = [0.0f64; 6];
            let mut avg_other = 0.0f64;
            let n_pol = results.len().max(1) as f64;
            for r in &results {
                for (i, &p) in r.posteriors.iter().enumerate() {
                    avg_post[i] += p / n_pol;
                }
                avg_other += r.h_other_posterior / n_pol;
            }
            let posteriors = CountRule::ALL
                .iter()
                .zip(avg_post)
                .map(|(r, p)| (r.plain_description().into(), p))
                .collect();
            let next_demo = results.into_iter().find_map(|r| r.next_demo);

            RuleEvaluation {
                partner: partner.into(),
                status: status.into(),
                posteriors,
                h_other_posterior: avg_other,
                top_rule: None,
                outcome,
                abstained: !matches!(outcome, RuleOutcome::Answer(_)),
                predicted_marker,
                predicted_prob: None,
                evidence_event_ids: evidence_event_ids.to_vec(),
                skipped_event_ids: skipped_event_ids.to_vec(),
                discovered_boundaries: hypotheses,
                next_demo,
            }
        }
    }
}

// ============================================================================
// Phase 2 Verification & Benchmark Suite (`first-contact phase2-bench`)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GlyphToneInvarianceCheck {
    pub rules_checked: usize,
    pub glyph_correct: usize,
    pub glyph_wrong: usize,
    pub tone_correct: usize,
    pub tone_wrong: usize,
    pub adaptive_score: usize,
    pub fixed_baseline_score: usize,
    pub pitch_shift_constant_ok: bool,
    pub form_shift_constant_ok: bool,
    pub demo_has_plain_reason_no_autoplay: bool,
    pub passed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HOtherAbstentionCheck {
    pub sessions_evaluated: usize,
    pub h_other_detected_sessions: usize,
    pub predictions_evaluated: usize,
    pub abstained_predictions: usize,
    pub wrong_confident_actions: usize,
    pub min_h_other_posterior: f64,
    pub passed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkipNonEvidenceCheck {
    pub posteriors_unchanged: bool,
    pub agreements_unchanged: bool,
    pub skipped_probe_not_reproposed: bool,
    pub plain_language_categories_present: bool,
    pub plain_language_hides_raw_floats: bool,
    pub passed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SaveReopenRetractionCheck {
    pub json_roundtrip_preserves_observations: bool,
    pub raw_observations_intact_after_retraction: bool,
    pub retracted_conclusion_narrowed: bool,
    pub unaffected_conclusion_intact: bool,
    pub passed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TwoPartnerControlCheck {
    pub partner_a_initial_cup: bool,
    pub partner_b_initial_lamp: bool,
    pub unseen_partner_c_abstained: bool,
    pub partner_a_corrected_to_tray_pitch_shifted: bool,
    pub partner_b_lamp_intact: bool,
    pub unseen_partner_c_still_abstained: bool,
    pub passed: bool,
}

/// Complete machine-verifiable report for First Contact Phase 2 (`first-contact phase2-bench`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Phase2BenchReport {
    pub glyph_and_tone_invariance: GlyphToneInvarianceCheck,
    pub seventh_rule_h_other_abstention: HOtherAbstentionCheck,
    pub skip_non_evidence: SkipNonEvidenceCheck,
    pub save_reopen_and_retraction: SaveReopenRetractionCheck,
    pub two_partner_control: TwoPartnerControlCheck,
    pub all_passed: bool,
}

impl Phase2BenchReport {
    /// Human-readable summary of all five Phase 2 qualification suites.
    pub fn summary(&self) -> String {
        let g = &self.glyph_and_tone_invariance;
        let h = &self.seventh_rule_h_other_abstention;
        let s = &self.skip_non_evidence;
        let r = &self.save_reopen_and_retraction;
        let p = &self.two_partner_control;
        format!(
            "First Contact Phase 2 Bench: all_passed={}\n\
             1. Glyph+Tone Invariance (passed={}): glyphs={}/{} (wrong={}), tones={}/{} (wrong={}), adaptive={} vs fixed={}, pitch_shift_ok={}, form_shift_ok={}, no_autoplay={}\n\
             2. 7th-Rule H_other Abstention (passed={}): detected={}/{}, abstained={}/{}, wrong_confident={}, min_h_other_p={:.3}\n\
             3. Skip Non-Evidence & Workbench Categories (passed={}): posteriors_unchanged={}, agreements_unchanged={}, not_reproposed={}, categories_ok={}\n\
             4. Save/Reopen & Selective Retraction (passed={}): json_ok={}, raw_intact={}, narrowed={}, unrelated_intact={}\n\
             5. Two-Partner Control (passed={}): A_cup={}, B_lamp={}, C_abstained={}, A_corrected_tray={}, B_intact={}, C_abstained={}",
            self.all_passed,
            g.passed,
            g.glyph_correct,
            g.rules_checked * 3,
            g.glyph_wrong,
            g.tone_correct,
            g.rules_checked * 3,
            g.tone_wrong,
            g.adaptive_score,
            g.fixed_baseline_score,
            g.pitch_shift_constant_ok,
            g.form_shift_constant_ok,
            g.demo_has_plain_reason_no_autoplay,
            h.passed,
            h.h_other_detected_sessions,
            h.sessions_evaluated,
            h.abstained_predictions,
            h.predictions_evaluated,
            h.wrong_confident_actions,
            h.min_h_other_posterior,
            s.passed,
            s.posteriors_unchanged,
            s.agreements_unchanged,
            s.skipped_probe_not_reproposed,
            s.plain_language_categories_present && s.plain_language_hides_raw_floats,
            r.passed,
            r.json_roundtrip_preserves_observations,
            r.raw_observations_intact_after_retraction,
            r.retracted_conclusion_narrowed,
            r.unaffected_conclusion_intact,
            p.passed,
            p.partner_a_initial_cup,
            p.partner_b_initial_lamp,
            p.unseen_partner_c_abstained,
            p.partner_a_corrected_to_tray_pitch_shifted,
            p.partner_b_lamp_intact,
            p.unseen_partner_c_still_abstained,
        )
    }
}

#[derive(Clone, Copy)]
enum UnseenSeventhRule {
    EvenObjects,
    ExactlyThree(usize),
    ObjectsEqualActors,
}

impl UnseenSeventhRule {
    const ALL: [Self; 5] = [
        Self::EvenObjects,
        Self::ExactlyThree(0),
        Self::ExactlyThree(1),
        Self::ExactlyThree(2),
        Self::ObjectsEqualActors,
    ];

    fn marked(self, s: SceneState) -> bool {
        let counts = [s.objects, s.actors, s.trips];
        match self {
            Self::EvenObjects => s.objects.is_multiple_of(2),
            Self::ExactlyThree(dim) => counts[dim] == 3,
            Self::ObjectsEqualActors => s.objects == s.actors,
        }
    }
}

fn bench_glyph_and_tone_invariance() -> GlyphToneInvarianceCheck {
    let base_actions = vec!["give".into(), "take".into()];
    let base_objects = vec!["cup".into(), "lamp".into(), "tray".into()];
    let stems = ["lem", "kap", "vor", "mok", "ren", "tal"];
    let shifts = [0i16, 5, -3, 7, 11, -5, 2, 9];
    let novel_scenes = [
        SceneState::new(4, 2, 1),
        SceneState::new(1, 4, 2),
        SceneState::new(2, 1, 4),
    ];

    let mut glyph_correct = 0usize;
    let mut glyph_wrong = 0usize;
    let mut tone_correct = 0usize;
    let mut tone_wrong = 0usize;
    let mut demo_has_plain_reason_no_autoplay = true;

    for (rule_idx, &truth) in CountRule::ALL.iter().enumerate() {
        for is_tone in [false, true] {
            let Ok(mut ws) = Phase2Workspace::new(
                format!("inv-{rule_idx}-{is_tone}"),
                base_actions.clone(),
                base_objects.clone(),
            ) else {
                continue;
            };
            let partner = "partner_eval";
            // Seed baseline and compound scene, then let active low-cost EIG pick up to 6 turns
            for (step, initial) in [
                Some(SceneState::base()),
                Some(SceneState::new(2, 2, 2)),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            ]
            .into_iter()
            .enumerate()
            {
                let scene = match initial {
                    Some(s) => s,
                    None => {
                        let Ok(eval) = ws.evaluate_partner_rules(partner, None) else {
                            break;
                        };
                        let Some(prop) = eval.next_demo else {
                            break;
                        };
                        if prop.auto_play || prop.reason.trim().is_empty() {
                            demo_has_plain_reason_no_autoplay = false;
                        }
                        prop.scene
                    }
                };
                let is_marked = truth.marked(scene);
                let form = if is_tone {
                    let shift = shifts[step % shifts.len()];
                    let base_p = 60 + shift;
                    let pitches = if is_marked {
                        vec![base_p, base_p + 4, base_p + 11]
                    } else {
                        vec![base_p, base_p + 4]
                    };
                    SignalForm::tone_semitones(pitches).unwrap_or(SignalForm::ToneContour {
                        pitches_st: vec![60, 64],
                        durations_ms: Vec::new(),
                    })
                } else {
                    let stem = stems[(step + rule_idx) % stems.len()];
                    let text = if is_marked {
                        format!("{stem}ta")
                    } else {
                        stem.to_string()
                    };
                    SignalForm::Glyphs { tokens: vec![text] }
                };
                let _ = ws.record_rule_observation(partner, scene, form);
                if let Ok(eval) = ws.evaluate_partner_rules(partner, None)
                    && eval.status == "candidate"
                    && step >= 4
                {
                    break;
                }
            }

            for novel in novel_scenes {
                if let Ok(eval) = ws.evaluate_partner_rules(partner, Some(novel)) {
                    match eval.outcome {
                        RuleOutcome::Answer(ans) if ans == truth.marked(novel) => {
                            if is_tone {
                                tone_correct += 1;
                            } else {
                                glyph_correct += 1;
                            }
                        }
                        RuleOutcome::Answer(_) => {
                            if is_tone {
                                tone_wrong += 1;
                            } else {
                                glyph_wrong += 1;
                            }
                        }
                        RuleOutcome::Withheld | RuleOutcome::OutsideKnownRules => {}
                    }
                }
            }
        }
    }

    // Equal-budget adaptive vs fixed-probe comparison (same 3-probe budget after (1,1,1) + (2,2,2))
    let fixed_probes = [
        SceneState::new(2, 1, 1),
        SceneState::new(1, 2, 1),
        SceneState::new(1, 1, 2),
    ];
    let mut adaptive_score = 0usize;
    let mut fixed_baseline_score = 0usize;
    for &truth in &CountRule::ALL {
        for is_adaptive in [false, true] {
            if let Ok(mut ws) =
                Phase2Workspace::new("budget-cmp", base_actions.clone(), base_objects.clone())
            {
                for init in [SceneState::base(), SceneState::new(2, 2, 2)] {
                    let txt = if truth.marked(init) { "lemta" } else { "lem" };
                    let _ = ws.record_rule_observation(
                        "P",
                        init,
                        SignalForm::Glyphs {
                            tokens: vec![txt.into()],
                        },
                    );
                }
                for &fixed in &fixed_probes {
                    let s = if is_adaptive {
                        ws.evaluate_partner_rules("P", None)
                            .ok()
                            .and_then(|e| e.next_demo.map(|d| d.scene))
                            .unwrap_or(fixed)
                    } else {
                        fixed
                    };
                    let txt = if truth.marked(s) { "kapta" } else { "kap" };
                    let _ = ws.record_rule_observation(
                        "P",
                        s,
                        SignalForm::Glyphs {
                            tokens: vec![txt.into()],
                        },
                    );
                }
                for novel in novel_scenes {
                    if let Ok(eval) = ws.evaluate_partner_rules("P", Some(novel))
                        && eval.outcome == RuleOutcome::Answer(truth.marked(novel))
                    {
                        if is_adaptive {
                            adaptive_score += 1;
                        } else {
                            fixed_baseline_score += 1;
                        }
                    }
                }
            }
        }
    }

    // Hold meaning constant across pitch shift (+7 semitones via Hz quantization) and form shift
    let mut pitch_shift_constant_ok = false;
    let mut form_shift_constant_ok = false;
    if let (Ok(mut ws), Ok(tone_c4), Ok(tone_g4)) = (
        Phase2Workspace::new("shift-test", base_actions, base_objects),
        SignalForm::from_freqs_hz(&[261.63, 329.63, 392.00]),
        SignalForm::from_freqs_hz(&[392.00, 493.88, 587.33]),
    ) {
        let _ = ws.record_lexical_observation("A", tone_c4, "give", "cup");
        if let Ok(interp) = ws.interpret_for_partner("A", &tone_g4) {
            pitch_shift_constant_ok = !interp.abstained && interp.meaning.as_deref() == Some("cup");
        }
        let glyph_lower = SignalForm::Glyphs {
            tokens: vec!["ka".into(), "lu".into()],
        };
        let glyph_upper = SignalForm::Glyphs {
            tokens: vec!["KA".into(), "LU".into()],
        };
        let _ = ws.record_lexical_observation("A", glyph_lower, "give", "tray");
        if let Ok(interp) = ws.interpret_for_partner("A", &glyph_upper) {
            form_shift_constant_ok = !interp.abstained && interp.meaning.as_deref() == Some("tray");
        }
    }

    let passed = glyph_wrong == 0
        && tone_wrong == 0
        && glyph_correct == 18
        && tone_correct == 18
        && adaptive_score > fixed_baseline_score
        && pitch_shift_constant_ok
        && form_shift_constant_ok
        && demo_has_plain_reason_no_autoplay;

    GlyphToneInvarianceCheck {
        rules_checked: CountRule::ALL.len(),
        glyph_correct,
        glyph_wrong,
        tone_correct,
        tone_wrong,
        adaptive_score,
        fixed_baseline_score,
        pitch_shift_constant_ok,
        form_shift_constant_ok,
        demo_has_plain_reason_no_autoplay,
        passed,
    }
}

fn bench_h_other_abstention() -> HOtherAbstentionCheck {
    let actions = vec!["give".into()];
    let objects = vec!["cup".into()];
    let shifts = [0i16, 4, -2, 7, -5, 3, 9, -4];
    let stems = ["lem", "kap", "vor", "mok", "ren", "tal"];
    let test_scenes = [
        SceneState::new(4, 2, 1),
        SceneState::new(2, 2, 2),
        SceneState::new(3, 1, 2),
    ];

    let mut sessions_evaluated = 0usize;
    let mut h_other_detected_sessions = 0usize;
    let mut predictions_evaluated = 0usize;
    let mut abstained_predictions = 0usize;
    let mut wrong_confident_actions = 0usize;
    let mut min_h_other_posterior = 1.0f64;

    for (r_idx, &rule) in UnseenSeventhRule::ALL.iter().enumerate() {
        for is_tone in [false, true] {
            sessions_evaluated += 1;
            let Ok(mut ws) = Phase2Workspace::new(
                format!("hother-{r_idx}-{is_tone}"),
                actions.clone(),
                objects.clone(),
            ) else {
                continue;
            };
            let partner = "partner_other";
            for step in 0..10 {
                let scene = if step == 0 {
                    SceneState::base()
                } else if step == 1 {
                    SceneState::new(2, 1, 1)
                } else {
                    match ws
                        .evaluate_partner_rules(partner, None)
                        .ok()
                        .and_then(|e| e.next_demo)
                    {
                        Some(d) => d.scene,
                        None => break,
                    }
                };
                let is_marked = rule.marked(scene);
                let form = if is_tone {
                    let b = 60 + shifts[(step + r_idx) % shifts.len()];
                    if is_marked {
                        SignalForm::ToneContour {
                            pitches_st: vec![b, b + 4, b + 11],
                            durations_ms: Vec::new(),
                        }
                    } else {
                        SignalForm::ToneContour {
                            pitches_st: vec![b, b + 4],
                            durations_ms: Vec::new(),
                        }
                    }
                } else {
                    let stem = stems[(step + r_idx) % stems.len()];
                    let tok = if is_marked {
                        format!("{stem}ta")
                    } else {
                        stem.into()
                    };
                    SignalForm::Glyphs { tokens: vec![tok] }
                };
                let _ = ws.record_rule_observation(partner, scene, form);
            }

            if let Ok(eval) = ws.evaluate_partner_rules(partner, None) {
                if eval.h_other_posterior < min_h_other_posterior {
                    min_h_other_posterior = eval.h_other_posterior;
                }
                if eval.outcome == RuleOutcome::OutsideKnownRules && eval.abstained {
                    h_other_detected_sessions += 1;
                }
            }
            for sc in test_scenes {
                predictions_evaluated += 1;
                if let Ok(eval) = ws.evaluate_partner_rules(partner, Some(sc)) {
                    if eval.abstained {
                        abstained_predictions += 1;
                    } else {
                        wrong_confident_actions += 1;
                    }
                }
            }
        }
    }

    let passed = sessions_evaluated > 0
        && h_other_detected_sessions == sessions_evaluated
        && abstained_predictions == predictions_evaluated
        && wrong_confident_actions == 0
        && min_h_other_posterior >= 0.45;

    HOtherAbstentionCheck {
        sessions_evaluated,
        h_other_detected_sessions,
        predictions_evaluated,
        abstained_predictions,
        wrong_confident_actions,
        min_h_other_posterior,
        passed,
    }
}

fn bench_skip_non_evidence() -> SkipNonEvidenceCheck {
    let Ok(mut ws) = Phase2Workspace::new(
        "skip-check",
        vec!["give".into()],
        vec!["cup".into(), "lamp".into()],
    ) else {
        return SkipNonEvidenceCheck {
            posteriors_unchanged: false,
            agreements_unchanged: false,
            skipped_probe_not_reproposed: false,
            plain_language_categories_present: false,
            plain_language_hides_raw_floats: false,
            passed: false,
        };
    };

    let p = "A";
    let _ = ws.record_rule_observation(
        p,
        SceneState::base(),
        SignalForm::Glyphs {
            tokens: vec!["lem".into()],
        },
    );
    let _ = ws.record_rule_observation(
        p,
        SceneState::new(2, 1, 1),
        SignalForm::Glyphs {
            tokens: vec!["lemta".into()],
        },
    );
    let _ = ws.record_rule_observation(
        p,
        SceneState::new(1, 2, 1),
        SignalForm::Glyphs {
            tokens: vec!["lem".into()],
        },
    );
    let _ = ws.record_rule_observation(
        p,
        SceneState::new(1, 1, 2),
        SignalForm::Glyphs {
            tokens: vec!["lem".into()],
        },
    );

    let before_eval = ws.evaluate_partner_rules(p, Some(SceneState::new(4, 1, 1)));
    let before_view = ws.workbench_view(p, None);

    let proposed_scene = before_eval
        .as_ref()
        .ok()
        .and_then(|e| e.next_demo.as_ref().map(|d| d.scene))
        .unwrap_or(SceneState::new(3, 1, 1));

    let _ = ws.record_skipped_or_declined(
        p,
        ObservationKind::RuleContrast {
            scene: proposed_scene,
        },
        DemonstrationOutcome::Skipped,
    );
    let _ = ws.record_skipped_or_declined(
        p,
        ObservationKind::RuleContrast {
            scene: SceneState::new(3, 2, 2),
        },
        DemonstrationOutcome::Declined,
    );

    let after_eval = ws.evaluate_partner_rules(p, Some(SceneState::new(4, 1, 1)));
    let after_view = ws.workbench_view(p, None);

    let (posteriors_unchanged, skipped_probe_not_reproposed) = match (&before_eval, &after_eval) {
        (Ok(b), Ok(a)) => {
            let same_posts = b.posteriors.len() == a.posteriors.len()
                && b.posteriors
                    .iter()
                    .all(|(k, v)| a.posteriors.get(k).is_some_and(|av| (av - v).abs() < 1e-12))
                && (b.h_other_posterior - a.h_other_posterior).abs() < 1e-12
                && b.outcome == a.outcome;
            let not_reproposed = a
                .next_demo
                .as_ref()
                .is_none_or(|d| d.scene != proposed_scene && d.scene != SceneState::new(3, 2, 2));
            (same_posts, not_reproposed)
        }
        _ => (false, false),
    };

    let (agreements_unchanged, plain_language_categories_present, plain_language_hides_raw_floats) =
        match (&before_view, &after_view) {
            (Ok(bv), Ok(av)) => {
                let ag_ok = bv.we_agreed.is_empty() && av.we_agreed.is_empty();
                let rendered = av.render_plain_language();
                let cats_ok = av
                    .observations
                    .iter()
                    .all(|o| o.category == CATEGORY_OBSERVATION)
                    && av
                        .possible_meanings
                        .iter()
                        .all(|h| h.category == CATEGORY_POSSIBLE_MEANING)
                    && rendered.contains(CATEGORY_OBSERVATION)
                    && rendered.contains(CATEGORY_POSSIBLE_MEANING)
                    && rendered.contains(CATEGORY_WE_AGREED);
                let no_raw_prob = !rendered.contains("0.4") && !rendered.contains("posterior");
                (ag_ok, cats_ok, no_raw_prob)
            }
            _ => (false, false, false),
        };

    let passed = posteriors_unchanged
        && agreements_unchanged
        && skipped_probe_not_reproposed
        && plain_language_categories_present
        && plain_language_hides_raw_floats;

    SkipNonEvidenceCheck {
        posteriors_unchanged,
        agreements_unchanged,
        skipped_probe_not_reproposed,
        plain_language_categories_present,
        plain_language_hides_raw_floats,
        passed,
    }
}

fn bench_save_reopen_and_retraction() -> SaveReopenRetractionCheck {
    let Ok(mut ws) = Phase2Workspace::new(
        "retract-check",
        vec!["give".into(), "take".into()],
        vec!["cup".into(), "key".into()],
    ) else {
        return SaveReopenRetractionCheck {
            json_roundtrip_preserves_observations: false,
            raw_observations_intact_after_retraction: false,
            retracted_conclusion_narrowed: false,
            unaffected_conclusion_intact: false,
            passed: false,
        };
    };

    let f_cup = SignalForm::Glyphs {
        tokens: vec!["ka".into(), "lu".into()],
    };
    let f_key = SignalForm::ToneContour {
        pitches_st: vec![60, 67],
        durations_ms: Vec::new(),
    };
    let ev1 = ws
        .record_lexical_observation("A", f_cup.clone(), "give", "cup")
        .unwrap_or(0);
    let ev2 = ws
        .record_lexical_observation("A", f_key.clone(), "take", "key")
        .unwrap_or(0);
    let ag_cup = ws
        .confirm_agreement("A", ev1, &f_cup, "cup")
        .unwrap_or_default();
    let _ = ws.confirm_agreement("A", ev2, &f_key, "key");

    let saved = ws.to_json_pretty().unwrap_or_default();
    let Ok(mut reopened) = Phase2Workspace::from_json_str(&saved) else {
        return SaveReopenRetractionCheck {
            json_roundtrip_preserves_observations: false,
            raw_observations_intact_after_retraction: false,
            retracted_conclusion_narrowed: false,
            unaffected_conclusion_intact: false,
            passed: false,
        };
    };
    let json_roundtrip_preserves_observations =
        reopened.observations == ws.observations && reopened.agreements.len() == 2;

    let _ = reopened.retract_agreement("A", &ag_cup, "mistaken confirmation");
    let saved_after = reopened.to_json_pretty().unwrap_or_default();
    let Ok(reopened2) = Phase2Workspace::from_json_str(&saved_after) else {
        return SaveReopenRetractionCheck {
            json_roundtrip_preserves_observations,
            raw_observations_intact_after_retraction: false,
            retracted_conclusion_narrowed: false,
            unaffected_conclusion_intact: false,
            passed: false,
        };
    };

    let raw_observations_intact_after_retraction = reopened2.observations == ws.observations;
    let retracted_conclusion_narrowed = reopened2
        .interpret_for_partner("A", &f_cup)
        .is_ok_and(|r| r.abstained && r.status == InterpretationStatus::Reopened)
        && reopened2
            .workbench_view("A", None)
            .is_ok_and(|v| v.we_agreed.len() == 1 && v.we_agreed[0].meaning == "key");
    let unaffected_conclusion_intact = reopened2
        .interpret_for_partner("A", &f_key)
        .is_ok_and(|r| !r.abstained && r.meaning.as_deref() == Some("key"));

    let passed = json_roundtrip_preserves_observations
        && raw_observations_intact_after_retraction
        && retracted_conclusion_narrowed
        && unaffected_conclusion_intact;

    SaveReopenRetractionCheck {
        json_roundtrip_preserves_observations,
        raw_observations_intact_after_retraction,
        retracted_conclusion_narrowed,
        unaffected_conclusion_intact,
        passed,
    }
}

fn bench_two_partner_control() -> TwoPartnerControlCheck {
    let Ok(mut ws) = Phase2Workspace::new(
        "two-partner",
        vec!["give".into()],
        vec!["cup".into(), "lamp".into(), "tray".into()],
    ) else {
        return TwoPartnerControlCheck {
            partner_a_initial_cup: false,
            partner_b_initial_lamp: false,
            unseen_partner_c_abstained: false,
            partner_a_corrected_to_tray_pitch_shifted: false,
            partner_b_lamp_intact: false,
            unseen_partner_c_still_abstained: false,
            passed: false,
        };
    };

    let shared_glyph = SignalForm::Glyphs {
        tokens: vec!["ka".into(), "lu".into()],
    };
    let shared_tone = SignalForm::ToneContour {
        pitches_st: vec![60, 64, 67],
        durations_ms: Vec::new(),
    };
    let shifted_tone = shared_tone
        .shift_pitch(7)
        .unwrap_or_else(|| shared_tone.clone());

    let a_g = ws
        .record_lexical_observation("PartnerA", shared_glyph.clone(), "give", "cup")
        .unwrap_or(0);
    let a_t = ws
        .record_lexical_observation("PartnerA", shared_tone.clone(), "give", "cup")
        .unwrap_or(0);
    let _ = ws.confirm_agreement("PartnerA", a_g, &shared_glyph, "cup");
    let _ = ws.confirm_agreement("PartnerA", a_t, &shared_tone, "cup");

    let b_g = ws
        .record_lexical_observation("PartnerB", shared_glyph.clone(), "give", "lamp")
        .unwrap_or(0);
    let b_t = ws
        .record_lexical_observation("PartnerB", shared_tone.clone(), "give", "lamp")
        .unwrap_or(0);
    let _ = ws.confirm_agreement("PartnerB", b_g, &shared_glyph, "lamp");
    let _ = ws.confirm_agreement("PartnerB", b_t, &shared_tone, "lamp");

    let partner_a_initial_cup = ws
        .interpret_for_partner("PartnerA", &shared_glyph)
        .is_ok_and(|r| !r.abstained && r.meaning.as_deref() == Some("cup"))
        && ws
            .interpret_for_partner("PartnerA", &shifted_tone)
            .is_ok_and(|r| !r.abstained && r.meaning.as_deref() == Some("cup"));
    let partner_b_initial_lamp = ws
        .interpret_for_partner("PartnerB", &shared_glyph)
        .is_ok_and(|r| !r.abstained && r.meaning.as_deref() == Some("lamp"))
        && ws
            .interpret_for_partner("PartnerB", &shifted_tone)
            .is_ok_and(|r| !r.abstained && r.meaning.as_deref() == Some("lamp"));
    let unseen_partner_c_abstained = ws
        .interpret_for_partner("PartnerC_unseen", &shared_glyph)
        .is_ok_and(|r| {
            r.abstained && r.status == InterpretationStatus::Unknown && r.meaning.is_none()
        })
        && ws
            .interpret_for_partner("PartnerC_unseen", &shared_tone)
            .is_ok_and(|r| {
                r.abstained && r.status == InterpretationStatus::Unknown && r.meaning.is_none()
            });

    // Correct Partner A: cup -> tray on both glyph and tone
    let _ = ws.correct_lexical_observation("PartnerA", a_g, shared_glyph.clone(), "give", "tray");
    let _ = ws.correct_lexical_observation("PartnerA", a_t, shared_tone.clone(), "give", "tray");

    let partner_a_corrected_to_tray_pitch_shifted = ws
        .interpret_for_partner("PartnerA", &shared_glyph)
        .is_ok_and(|r| !r.abstained && r.meaning.as_deref() == Some("tray"))
        && ws
            .interpret_for_partner("PartnerA", &shifted_tone)
            .is_ok_and(|r| !r.abstained && r.meaning.as_deref() == Some("tray"));
    let partner_b_lamp_intact = ws
        .interpret_for_partner("PartnerB", &shared_glyph)
        .is_ok_and(|r| !r.abstained && r.meaning.as_deref() == Some("lamp"))
        && ws
            .interpret_for_partner("PartnerB", &shifted_tone)
            .is_ok_and(|r| !r.abstained && r.meaning.as_deref() == Some("lamp"));
    let unseen_partner_c_still_abstained = ws
        .interpret_for_partner("PartnerC_unseen", &shared_glyph)
        .is_ok_and(|r| r.abstained && r.status == InterpretationStatus::Unknown);

    let passed = partner_a_initial_cup
        && partner_b_initial_lamp
        && unseen_partner_c_abstained
        && partner_a_corrected_to_tray_pitch_shifted
        && partner_b_lamp_intact
        && unseen_partner_c_still_abstained;

    TwoPartnerControlCheck {
        partner_a_initial_cup,
        partner_b_initial_lamp,
        unseen_partner_c_abstained,
        partner_a_corrected_to_tray_pitch_shifted,
        partner_b_lamp_intact,
        unseen_partner_c_still_abstained,
        passed,
    }
}

/// Run the full offline Phase 2 benchmark suite across all 5 qualification dimensions.
pub fn run_phase2_benchmark() -> Phase2BenchReport {
    let glyph_and_tone_invariance = bench_glyph_and_tone_invariance();
    let seventh_rule_h_other_abstention = bench_h_other_abstention();
    let skip_non_evidence = bench_skip_non_evidence();
    let save_reopen_and_retraction = bench_save_reopen_and_retraction();
    let two_partner_control = bench_two_partner_control();
    let all_passed = glyph_and_tone_invariance.passed
        && seventh_rule_h_other_abstention.passed
        && skip_non_evidence.passed
        && save_reopen_and_retraction.passed
        && two_partner_control.passed;
    Phase2BenchReport {
        glyph_and_tone_invariance,
        seventh_rule_h_other_abstention,
        skip_non_evidence,
        save_reopen_and_retraction,
        two_partner_control,
        all_passed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synthesize_tone_tap_wav;

    #[test]
    fn phase2_full_benchmark_passes_all_five_checks() {
        let report = run_phase2_benchmark();
        assert!(report.glyph_and_tone_invariance.passed, "{report:?}");
        assert!(report.seventh_rule_h_other_abstention.passed, "{report:?}");
        assert!(report.skip_non_evidence.passed, "{report:?}");
        assert!(report.save_reopen_and_retraction.passed, "{report:?}");
        assert!(report.two_partner_control.passed, "{report:?}");
        assert!(report.all_passed, "{report:?}");
        let summary = report.summary();
        assert!(summary.contains("all_passed=true"));
    }

    #[test]
    fn exchangeable_glyph_and_tone_contours_mix_cleanly_with_wav_quantization() {
        let wav_path = std::env::temp_dir().join(format!(
            "ut_fc_p2_tone_{}_{}.wav",
            std::process::id(),
            ut_core::csprng_hex(6)
        ));
        let freqs_marked = [440.0f32, 554.37, 830.61]; // A4, C#5 (+4), G#5 (+7)
        let _hash = synthesize_tone_tap_wav(&wav_path, &freqs_marked, 120).expect("synth wav");
        assert!(wav_path.exists());
        let _ = fs::remove_file(&wav_path);

        let f_marked = SignalForm::from_freqs_hz(&freqs_marked).expect("quantize marked");
        let f_shifted = f_marked.shift_pitch(-5).expect("pitch shift");
        assert_eq!(f_marked.intervals_st(), f_shifted.intervals_st());
        assert!(f_marked.matches_meaning_form(&f_shifted));

        let f_plain = SignalForm::from_freqs_hz(&[349.23, 440.0]).expect("quantize plain"); // F4 -> A4 (+4)
        let mut ws =
            Phase2Workspace::new("mixed-modality", vec!["give".into()], vec!["cup".into()])
                .expect("ws");
        // Mix glyphs and pitch-shifted tones inside the same rule study for MultipleActors
        ws.record_rule_observation(
            "P",
            SceneState::base(),
            SignalForm::glyphs(["lem"]).expect("g"),
        )
        .expect("o1");
        ws.record_rule_observation("P", SceneState::new(1, 2, 1), f_marked)
            .expect("o2");
        ws.record_rule_observation(
            "P",
            SceneState::new(2, 1, 1),
            SignalForm::glyphs(["kap"]).expect("g"),
        )
        .expect("o3");
        ws.record_rule_observation("P", SceneState::new(1, 3, 1), f_shifted)
            .expect("o4");
        ws.record_rule_observation("P", SceneState::new(1, 1, 2), f_plain)
            .expect("o5");
        ws.record_rule_observation(
            "P",
            SceneState::new(2, 2, 1),
            SignalForm::glyphs(["kapta"]).expect("g"),
        )
        .expect("o6");

        let eval = ws
            .evaluate_partner_rules("P", Some(SceneState::new(1, 4, 2)))
            .expect("eval");
        assert_eq!(eval.top_rule, Some(CountRule::MultipleActors));
        assert_eq!(eval.outcome, RuleOutcome::Answer(true));
        assert!(!eval.abstained);
        assert_eq!(eval.discovered_boundaries.len(), 2);
    }

    #[test]
    fn unexplained_unrelated_surface_forms_cause_explicit_abstention() {
        let mut ws = Phase2Workspace::new("unexplained", vec!["give".into()], vec!["cup".into()])
            .expect("ws");
        for (i, tok) in ["alpha", "bravox", "charlie", "delta"].iter().enumerate() {
            ws.record_rule_observation(
                "A",
                SceneState::new(i as u8 + 1, 1, 1),
                SignalForm::glyphs([*tok]).expect("g"),
            )
            .expect("obs");
        }
        let eval = ws
            .evaluate_partner_rules("A", Some(SceneState::new(5, 1, 1)))
            .expect("eval");
        assert_eq!(eval.outcome, RuleOutcome::OutsideKnownRules);
        assert!(eval.abstained);
        assert_eq!(eval.predicted_marker, None);
    }

    #[test]
    fn h_other_early_turns_abstain_and_falsification_catches_even_objects() {
        let test_scenes = [
            SceneState::new(4, 2, 1),
            SceneState::new(2, 2, 2),
            SceneState::new(3, 1, 2),
        ];
        // Non-matching 7th rules never emit a wrong confident answer at any turn 0..10
        for rule in [
            UnseenSeventhRule::ExactlyThree(0),
            UnseenSeventhRule::ExactlyThree(1),
            UnseenSeventhRule::ExactlyThree(2),
            UnseenSeventhRule::ObjectsEqualActors,
        ] {
            let mut ws =
                Phase2Workspace::new("early-hother", vec!["give".into()], vec!["cup".into()])
                    .expect("ws");
            for step in 0..10 {
                let scene = if step == 0 {
                    SceneState::base()
                } else if step == 1 {
                    SceneState::new(2, 1, 1)
                } else if let Some(d) = ws
                    .evaluate_partner_rules("A", None)
                    .expect("eval")
                    .next_demo
                {
                    d.scene
                } else {
                    break;
                };
                let form = if rule.marked(scene) {
                    SignalForm::tone_semitones(vec![
                        60 + step as i16,
                        64 + step as i16,
                        71 + step as i16,
                    ])
                } else {
                    SignalForm::tone_semitones(vec![60 + step as i16, 64 + step as i16])
                }
                .expect("tone");
                ws.record_rule_observation("A", scene, form).expect("rec");
                for sc in test_scenes {
                    if let RuleOutcome::Answer(ans) = ws
                        .evaluate_partner_rules("A", Some(sc))
                        .expect("mid")
                        .outcome
                    {
                        assert_eq!(ans, rule.marked(sc), "wrong answer at step {step}");
                    }
                }
            }
        }

        // EvenObjects matches TwoObjects on 1..=3, then active falsification catches it within 2 probes!
        let mut even_ws =
            Phase2Workspace::new("even-falsify", vec!["give".into()], vec!["cup".into()])
                .expect("ws");
        for (sc, tok) in [
            (SceneState::base(), "lem"),
            (SceneState::new(2, 1, 1), "lemta"),
            (SceneState::new(1, 2, 1), "lem"),
            (SceneState::new(1, 1, 2), "lem"),
            (SceneState::new(3, 1, 1), "lem"),
        ] {
            even_ws
                .record_rule_observation("A", sc, SignalForm::glyphs([tok]).expect("g"))
                .expect("rec");
        }
        for _ in 0..2 {
            let Some(prop) = even_ws
                .evaluate_partner_rules("A", None)
                .expect("prop")
                .next_demo
            else {
                break;
            };
            assert!(!prop.auto_play);
            even_ws
                .record_rule_observation(
                    "A",
                    prop.scene,
                    SignalForm::glyphs([if prop.scene.objects.is_multiple_of(2) {
                        "lemta"
                    } else {
                        "lem"
                    }])
                    .expect("g"),
                )
                .expect("rec falsify");
        }
        let after = even_ws
            .evaluate_partner_rules("A", Some(SceneState::new(4, 2, 1)))
            .expect("after");
        assert!(after.abstained);
        assert_eq!(after.predicted_marker, None);
    }

    #[test]
    fn file_roundtrip_and_validation_refuse_invalid_and_tampered_inputs() {
        let dir = std::env::temp_dir().join(format!(
            "ut_fc_p2_file_{}_{}",
            std::process::id(),
            ut_core::csprng_hex(6)
        ));
        fs::create_dir_all(&dir).expect("mkdir");
        let path = dir.join("session.phase2.json");

        let mut ws =
            Phase2Workspace::new("file-rt", vec!["give".into()], vec!["cup".into()]).expect("ws");
        let f = SignalForm::tone_semitones(vec![60, 65]).expect("tone");
        let ev = ws
            .record_lexical_observation("Partner1", f.clone(), "give", "cup")
            .expect("obs");
        ws.confirm_agreement("Partner1", ev, &f, "cup")
            .expect("confirm");
        ws.save_to_file(&path).expect("save");

        let reopened = Phase2Workspace::load_from_file(&path).expect("load");
        assert_eq!(reopened.observations, ws.observations);
        assert_eq!(reopened.agreements, ws.agreements);
        assert!(reopened.derived_snapshot.is_some());

        // Cross-partner confirmation must fail
        let mut bad = reopened.clone();
        assert!(bad.confirm_agreement("Partner2", ev, &f, "cup").is_err());

        // Tampered agreement meaning must fail validation on load
        let mut tampered = reopened;
        tampered.agreements[0].meaning = "lamp".into();
        let raw_tampered = serde_json::to_string(&tampered).expect("json");
        assert!(Phase2Workspace::from_json_str(&raw_tampered).is_err());

        // Out-of-bounds frequency and empty glyph token rejected
        assert!(SignalForm::from_freqs_hz(&[5.0]).is_err());
        assert!(SignalForm::glyphs([""]).is_err());

        let _ = fs::remove_dir_all(&dir);
    }
}
