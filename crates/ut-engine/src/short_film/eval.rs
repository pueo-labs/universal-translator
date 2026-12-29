//! Frozen text/shot contrast evaluation suite for context-aware short-film localization (`#48`).
//!
//! Mirrors `ut_eval::twins` by counting harmful misses, correct false alarms, and harmless
//! paraphrase false alarms alongside counterfactual visual-context and reveal-timing controls.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use ut_core::{SCHEMA_VERSION, UtError, UtResult};

use crate::comedy::{ComedyBrief, ComedyCheckOptions};

use super::{DeliveryKind, QualificationBoundaries, ShortFilmStoryboard, validate_storyboard};

const MAX_CONTRAST_CASES: usize = 512;

/// Frozen contrast benchmark split (`development` guides iteration; `heldout` judges it).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShortFilmContrastSet {
    pub schema_version: u32,
    pub split: String,
    #[serde(default)]
    pub note: String,
    pub cases: Vec<ShortFilmContrastCase>,
}

/// One original text/shot contrast case with good, harmful, harmless, and visual/timing controls.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShortFilmContrastCase {
    pub id: String,
    pub phenomenon: String,
    pub delivery_kind: DeliveryKind,
    pub from: String,
    pub to: String,
    pub brief: ComedyBrief,
    pub good: ShortFilmStoryboard,
    pub harmful: ShortFilmStoryboard,
    #[serde(default)]
    pub expected_alarm_codes: Vec<String>,
    pub harmless: ShortFilmStoryboard,
    #[serde(default)]
    pub no_context_control: Option<ShortFilmStoryboard>,
    #[serde(default)]
    pub swapped_visual_control: Option<ShortFilmStoryboard>,
    #[serde(default)]
    pub premature_timing_control: Option<ShortFilmStoryboard>,
}

/// Aggregated counts per split, phenomenon, or delivery kind.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShortFilmContrastCounts {
    pub cases: usize,
    pub harmful_caught: usize,
    pub harmful_missed: usize,
    pub good_false_alarms: usize,
    pub harmless_false_alarms: usize,
    pub no_context_controls: usize,
    pub no_context_caught: usize,
    pub swapped_visual_controls: usize,
    pub swapped_visual_caught: usize,
    pub premature_timing_controls: usize,
    pub premature_timing_caught: usize,
}

/// Full offline evaluation report for a frozen short-film contrast split.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShortFilmContrastReport {
    pub schema_version: u32,
    pub split: String,
    pub total: ShortFilmContrastCounts,
    pub by_phenomenon: BTreeMap<String, ShortFilmContrastCounts>,
    pub by_delivery_kind: BTreeMap<String, ShortFilmContrastCounts>,
    pub missed: BTreeSet<String>,
    pub good_false_alarms: BTreeSet<String>,
    pub harmless_false_alarms: BTreeSet<String>,
    pub control_misses: BTreeSet<String>,
    pub qualification_boundaries: QualificationBoundaries,
}

/// Recorded baseline snapshot for deterministic regression detection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShortFilmContrastBaseline {
    pub schema_version: u32,
    pub split: String,
    pub cases: usize,
    pub missed: BTreeSet<String>,
    pub good_false_alarms: BTreeSet<String>,
    pub harmless_false_alarms: BTreeSet<String>,
    pub control_misses: BTreeSet<String>,
}

pub fn parse_contrast_set(bytes: &[u8]) -> UtResult<ShortFilmContrastSet> {
    let invalid = |why: &str| UtError::Usage(format!("Invalid short-film contrast cases: {why}"));
    let set: ShortFilmContrastSet =
        serde_json::from_slice(bytes).map_err(|e| invalid(&e.to_string()))?;
    if set.schema_version != SCHEMA_VERSION {
        return Err(invalid("schema_version must be 1."));
    }
    if !matches!(set.split.as_str(), "development" | "heldout") {
        return Err(invalid("split must be development or heldout."));
    }
    if set.cases.is_empty() || set.cases.len() > MAX_CONTRAST_CASES {
        return Err(invalid("supply 1 to 512 contrast cases."));
    }
    let mut seen = BTreeSet::new();
    for case in &set.cases {
        let id_ok = !case.id.is_empty()
            && case.id.len() <= 96
            && case
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
        if !id_ok || !seen.insert(case.id.as_str()) {
            return Err(invalid("case IDs must be unique, short, and plain ASCII."));
        }
        if case.phenomenon.trim().is_empty() || case.phenomenon.len() > 64 {
            return Err(invalid("phenomenon must be 1..=64 bytes."));
        }
        ut_core::validate_lang_code(&case.from, false)?;
        ut_core::validate_lang_code(&case.to, false)?;
        if case.good == case.harmful || case.good == case.harmless {
            return Err(invalid(
                "good, harmful, and harmless storyboards must differ.",
            ));
        }
    }
    Ok(set)
}

pub fn parse_contrast_baseline(bytes: &[u8]) -> UtResult<ShortFilmContrastBaseline> {
    serde_json::from_slice(bytes)
        .map_err(|e| UtError::Usage(format!("Invalid short-film contrast baseline: {e}")))
}

fn delivery_label(kind: DeliveryKind) -> &'static str {
    match kind {
        DeliveryKind::Voiceover => "voiceover",
        DeliveryKind::Dialogue => "dialogue",
    }
}

/// Evaluate all cases in a frozen contrast split deterministically offline.
pub fn run_short_film_contrast_eval(
    set: &ShortFilmContrastSet,
) -> UtResult<ShortFilmContrastReport> {
    let opts = ComedyCheckOptions::default();
    let mut report = ShortFilmContrastReport {
        schema_version: SCHEMA_VERSION,
        split: set.split.clone(),
        total: ShortFilmContrastCounts::default(),
        by_phenomenon: BTreeMap::new(),
        by_delivery_kind: BTreeMap::new(),
        missed: BTreeSet::new(),
        good_false_alarms: BTreeSet::new(),
        harmless_false_alarms: BTreeSet::new(),
        control_misses: BTreeSet::new(),
        qualification_boundaries: QualificationBoundaries::default(),
    };

    for case in &set.cases {
        let good_res = validate_storyboard(&case.good, Some(&case.brief), &opts)?;
        let harmful_res = validate_storyboard(&case.harmful, Some(&case.brief), &opts)?;
        let harmless_res = validate_storyboard(&case.harmless, Some(&case.brief), &opts)?;

        let good_alarm = !good_res.passed;
        let harmless_alarm = !harmless_res.passed;
        let harmful_caught = if case.expected_alarm_codes.is_empty() {
            !harmful_res.passed
        } else {
            case.expected_alarm_codes
                .iter()
                .any(|code| harmful_res.warnings.iter().any(|w| w.code == *code))
        };

        if !harmful_caught {
            report.missed.insert(case.id.clone());
        }
        if good_alarm {
            report.good_false_alarms.insert(case.id.clone());
        }
        if harmless_alarm {
            report.harmless_false_alarms.insert(case.id.clone());
        }

        let (has_no_ctx, no_ctx_caught) = if let Some(ref sb) = case.no_context_control {
            let res = validate_storyboard(sb, Some(&case.brief), &opts)?;
            let caught = res.warnings.iter().any(|w| {
                matches!(
                    w.code.as_str(),
                    "VISUAL_CONTEXT_MISSING" | "VISUAL_CONTRAST_ABSENT" | "SHOT_DIGEST_INVALID"
                )
            });
            if !caught {
                report
                    .control_misses
                    .insert(format!("{}:no_context", case.id));
            }
            (true, caught)
        } else {
            (false, false)
        };

        let (has_swap, swap_caught) = if let Some(ref sb) = case.swapped_visual_control {
            let res = validate_storyboard(sb, Some(&case.brief), &opts)?;
            let caught = res.warnings.iter().any(|w| {
                matches!(
                    w.code.as_str(),
                    "VISUAL_CONTRAST_ABSENT"
                        | "SHOT_DIGEST_INVALID"
                        | "VISUAL_CONTEXT_MISSING"
                        | "DEADPAN_NARRATOR_STANCE_MISMATCH"
                        | "FACTUAL_MODE_INVENTION_LEAK"
                )
            });
            if !caught {
                report
                    .control_misses
                    .insert(format!("{}:swapped_visual", case.id));
            }
            (true, caught)
        } else {
            (false, false)
        };

        let (has_timing, timing_caught) = if let Some(ref sb) = case.premature_timing_control {
            let res = validate_storyboard(sb, Some(&case.brief), &opts)?;
            let caught = res.warnings.iter().any(|w| {
                matches!(
                    w.code.as_str(),
                    "PREMATURE_PUNCHLINE_REVEAL" | "PREMATURE_PUNCHLINE_LEAK"
                )
            });
            if !caught {
                report
                    .control_misses
                    .insert(format!("{}:premature_timing", case.id));
            }
            (true, caught)
        } else {
            (false, false)
        };

        let groups = [
            &mut report.total,
            report
                .by_phenomenon
                .entry(case.phenomenon.clone())
                .or_default(),
            report
                .by_delivery_kind
                .entry(delivery_label(case.delivery_kind).to_string())
                .or_default(),
        ];
        for counts in groups {
            counts.cases += 1;
            counts.harmful_caught += usize::from(harmful_caught);
            counts.harmful_missed += usize::from(!harmful_caught);
            counts.good_false_alarms += usize::from(good_alarm);
            counts.harmless_false_alarms += usize::from(harmless_alarm);
            counts.no_context_controls += usize::from(has_no_ctx);
            counts.no_context_caught += usize::from(no_ctx_caught);
            counts.swapped_visual_controls += usize::from(has_swap);
            counts.swapped_visual_caught += usize::from(swap_caught);
            counts.premature_timing_controls += usize::from(has_timing);
            counts.premature_timing_caught += usize::from(timing_caught);
        }
    }

    Ok(report)
}

impl ShortFilmContrastReport {
    pub fn baseline(&self) -> ShortFilmContrastBaseline {
        ShortFilmContrastBaseline {
            schema_version: SCHEMA_VERSION,
            split: self.split.clone(),
            cases: self.total.cases,
            missed: self.missed.clone(),
            good_false_alarms: self.good_false_alarms.clone(),
            harmless_false_alarms: self.harmless_false_alarms.clone(),
            control_misses: self.control_misses.clone(),
        }
    }

    pub fn differences(&self, baseline: &ShortFilmContrastBaseline) -> Vec<String> {
        let mut out = Vec::new();
        if baseline.schema_version != SCHEMA_VERSION || baseline.split != self.split {
            out.push("The baseline belongs to a different split or version.".into());
        }
        if baseline.cases != self.total.cases {
            out.push(format!(
                "Case count changed from {} to {}.",
                baseline.cases, self.total.cases
            ));
        }
        let mut compare = |label: &str, now: &BTreeSet<String>, then: &BTreeSet<String>| {
            for id in now.difference(then) {
                out.push(format!("New {label}: {id}"));
            }
            for id in then.difference(now) {
                out.push(format!("No longer a {label}: {id}"));
            }
        };
        compare("miss", &self.missed, &baseline.missed);
        compare(
            "false alarm on a good case",
            &self.good_false_alarms,
            &baseline.good_false_alarms,
        );
        compare(
            "false alarm on a harmless paraphrase",
            &self.harmless_false_alarms,
            &baseline.harmless_false_alarms,
        );
        compare(
            "control miss",
            &self.control_misses,
            &baseline.control_misses,
        );
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn rejects_malformed_contrast_sets_and_detects_baseline_diffs() {
        assert!(parse_contrast_set(b"not json").is_err());
        assert!(
            parse_contrast_set(br#"{"schema_version":2,"split":"development","cases":[]}"#)
                .is_err()
        );
        assert!(parse_contrast_set(br#"{"schema_version":1,"split":"other","cases":[]}"#).is_err());
        assert!(
            parse_contrast_set(br#"{"schema_version":1,"split":"development","cases":[]}"#)
                .is_err()
        );
        assert!(parse_contrast_baseline(b"{}").is_err());

        let dev_path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("docs")
            .join("eval")
            .join("short-film-contrasts-dev.json");
        let bytes = std::fs::read(&dev_path).expect("read dev split");
        let set = parse_contrast_set(&bytes).expect("parse dev split");
        let report = run_short_film_contrast_eval(&set).expect("run dev eval");
        let mut baseline = report.baseline();
        assert!(report.differences(&baseline).is_empty());

        baseline.missed.insert("dev-01-deadpan-loaf".into());
        baseline.cases = 11;
        let diffs = report.differences(&baseline);
        assert!(diffs.iter().any(|d| d.contains("Case count")));
        assert!(diffs.iter().any(|d| d.contains("No longer a miss")));

        let raw = serde_json::to_vec(&report.baseline()).expect("serialize baseline");
        assert_eq!(
            parse_contrast_baseline(&raw).expect("parse baseline"),
            report.baseline()
        );
    }
}
