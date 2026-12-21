//! Paired check cases: one correct translation, one that changes the meaning
//! and one harmless rewording. Counting misses and false alarms together keeps
//! a checker from improving one by giving up the other.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use ut_core::{QaConfig, SegmentIr, Severity, UtError, UtResult, check_segment_qa};

const MAX_CASES: usize = 20_000;
const MAX_TEXT: usize = 4_096;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TwinSet {
    pub schema_version: u32,
    /// "development" cases may guide a change. "sealed" cases only judge it.
    pub split: String,
    #[serde(default)]
    pub note: String,
    pub cases: Vec<TwinCase>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TwinCase {
    pub id: String,
    pub phenomenon: String,
    pub from: String,
    pub to: String,
    pub source: String,
    pub good: String,
    pub harmful: String,
    pub harmless: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TwinCounts {
    pub cases: usize,
    pub harmful_caught: usize,
    pub harmful_missed: usize,
    pub good_false_alarms: usize,
    pub harmless_false_alarms: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TwinReport {
    pub schema_version: u32,
    pub split: String,
    pub total: TwinCounts,
    pub by_phenomenon: BTreeMap<String, TwinCounts>,
    pub by_target: BTreeMap<String, TwinCounts>,
    /// Case IDs only. The passages stay in the case file.
    pub missed: BTreeSet<String>,
    pub good_false_alarms: BTreeSet<String>,
    pub harmless_false_alarms: BTreeSet<String>,
}

/// The recorded outcome a later run is compared against.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TwinBaseline {
    pub schema_version: u32,
    pub split: String,
    pub cases: usize,
    pub missed: BTreeSet<String>,
    pub good_false_alarms: BTreeSet<String>,
    pub harmless_false_alarms: BTreeSet<String>,
}

pub fn parse_twin_set(bytes: &[u8]) -> UtResult<TwinSet> {
    let invalid = |why: &str| UtError::Usage(format!("Invalid check cases: {why}"));
    let set: TwinSet = serde_json::from_slice(bytes).map_err(|e| invalid(&e.to_string()))?;
    if set.schema_version != 1 {
        return Err(invalid("schema_version must be 1."));
    }
    if !matches!(set.split.as_str(), "development" | "sealed") {
        return Err(invalid("split must be development or sealed."));
    }
    if set.cases.is_empty() || set.cases.len() > MAX_CASES {
        return Err(invalid("supply 1 to 20,000 cases."));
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
            return Err(invalid("case IDs must be unique, short and plain ASCII."));
        }
        ut_core::validate_lang_code(&case.from, false)?;
        ut_core::validate_lang_code(&case.to, false)?;
        let texts = [&case.source, &case.good, &case.harmful, &case.harmless];
        if texts
            .iter()
            .any(|t| t.trim().is_empty() || t.len() > MAX_TEXT || t.contains('\0'))
            || case.phenomenon.is_empty()
            || case.phenomenon.len() > 48
        {
            return Err(invalid("each passage needs 1 to 4,096 bytes of text."));
        }
        if case.good == case.harmful || case.good == case.harmless {
            return Err(invalid("the three translations of a case must differ."));
        }
    }
    Ok(set)
}

fn alarms(case: &TwinCase, candidate: &str) -> bool {
    check_segment_qa(
        &SegmentIr::plain(&case.source),
        &SegmentIr::plain(candidate),
        None,
        None,
        &QaConfig::new(&case.from, &case.to),
    )
    .warnings
    .iter()
    .any(|w| w.severity != Severity::Info)
}

/// Run the deterministic checks over every case. No model is involved.
pub fn run_twin_checks(set: &TwinSet) -> TwinReport {
    let mut report = TwinReport {
        schema_version: 1,
        split: set.split.clone(),
        total: TwinCounts::default(),
        by_phenomenon: BTreeMap::new(),
        by_target: BTreeMap::new(),
        missed: BTreeSet::new(),
        good_false_alarms: BTreeSet::new(),
        harmless_false_alarms: BTreeSet::new(),
    };
    for case in &set.cases {
        let caught = alarms(case, &case.harmful);
        let good_alarm = alarms(case, &case.good);
        let harmless_alarm = alarms(case, &case.harmless);
        if !caught {
            report.missed.insert(case.id.clone());
        }
        if good_alarm {
            report.good_false_alarms.insert(case.id.clone());
        }
        if harmless_alarm {
            report.harmless_false_alarms.insert(case.id.clone());
        }
        let groups = [
            &mut report.total,
            report
                .by_phenomenon
                .entry(case.phenomenon.clone())
                .or_default(),
            report.by_target.entry(case.to.clone()).or_default(),
        ];
        for counts in groups {
            counts.cases += 1;
            counts.harmful_caught += usize::from(caught);
            counts.harmful_missed += usize::from(!caught);
            counts.good_false_alarms += usize::from(good_alarm);
            counts.harmless_false_alarms += usize::from(harmless_alarm);
        }
    }
    report
}

impl TwinReport {
    pub fn baseline(&self) -> TwinBaseline {
        TwinBaseline {
            schema_version: 1,
            split: self.split.clone(),
            cases: self.total.cases,
            missed: self.missed.clone(),
            good_false_alarms: self.good_false_alarms.clone(),
            harmless_false_alarms: self.harmless_false_alarms.clone(),
        }
    }

    /// Describe every difference from a recorded baseline. Empty means equal.
    /// An improvement is also a difference: the baseline must be re-recorded
    /// on purpose so that a later regression cannot hide behind it.
    pub fn differences(&self, baseline: &TwinBaseline) -> Vec<String> {
        let mut out = Vec::new();
        if baseline.schema_version != 1 || baseline.split != self.split {
            out.push("The baseline belongs to a different split or version.".to_string());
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
            "false alarm on a correct translation",
            &self.good_false_alarms,
            &baseline.good_false_alarms,
        );
        compare(
            "false alarm on a harmless rewording",
            &self.harmless_false_alarms,
            &baseline.harmless_false_alarms,
        );
        out
    }
}

pub fn parse_twin_baseline(bytes: &[u8]) -> UtResult<TwinBaseline> {
    serde_json::from_slice(bytes).map_err(|e| UtError::Usage(format!("Invalid baseline: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> TwinSet {
        parse_twin_set(
            br#"{"schema_version":1,"split":"development","cases":[
            {"id":"time-1","phenomenon":"omitted_value","from":"en","to":"de",
             "source":"The bus leaves at 09:30 from stop 4.",
             "good":"Der Bus f\u00e4hrt um 09:30 Uhr von Haltestelle 4 ab.",
             "harmful":"Der Bus f\u00e4hrt von Haltestelle 4 ab.",
             "harmless":"Von Haltestelle 4 f\u00e4hrt der Bus um 09:30 Uhr ab."},
            {"id":"role-1","phenomenon":"role","from":"en","to":"de",
             "source":"Mara paid Nora 40 euros.",
             "good":"Mara hat Nora 40 Euro gezahlt.",
             "harmful":"Nora hat Mara 40 Euro gezahlt.",
             "harmless":"40 Euro hat Mara an Nora gezahlt."},
            {"id":"only-1","phenomenon":"restriction","from":"en","to":"fr",
             "source":"Mara has only 3 tickets.",
             "good":"Mara n'a que 3 billets.",
             "harmful":"Mara n'a pas 3 billets.",
             "harmless":"Mara a seulement 3 billets."},
            {"id":"sym-1","phenomenon":"symmetric","from":"en","to":"de",
             "source":"Mara met Nora.",
             "good":"Mara traf Nora.",
             "harmful":"Nora traf Mara.",
             "harmless":"Nora wurde von Mara getroffen."}]}"#,
        )
        .expect("valid test data")
    }

    #[test]
    fn counts_misses_and_false_alarms_separately() {
        let report = run_twin_checks(&sample());
        assert_eq!(report.total.cases, 4);
        // Directed roles, omitted values, and restrictions are caught without false alarms.
        assert!(!report.missed.contains("time-1"));
        assert!(!report.missed.contains("role-1"));
        assert!(!report.harmless_false_alarms.contains("role-1"));
        // Symmetric predicates abstain conservatively.
        assert!(report.missed.contains("sym-1"));
        assert!(!report.good_false_alarms.contains("only-1"));
        assert!(!report.missed.contains("only-1"));
        assert_eq!(report.by_target["de"].cases, 3);
        assert_eq!(report.by_phenomenon["role"].harmful_caught, 1);
        assert_eq!(
            report.total.harmful_caught + report.total.harmful_missed,
            report.total.cases
        );
    }

    #[test]
    fn baseline_reports_regressions_and_improvements() {
        let report = run_twin_checks(&sample());
        let mut baseline = report.baseline();
        assert!(report.differences(&baseline).is_empty());
        baseline.missed.remove("sym-1");
        baseline.good_false_alarms.insert("only-1".into());
        let found = report.differences(&baseline);
        assert!(found.iter().any(|d| d == "New miss: sym-1"));
        assert!(
            found
                .iter()
                .any(|d| d.starts_with("No longer a false alarm"))
        );
        baseline.cases = 9;
        assert!(
            report
                .differences(&baseline)
                .iter()
                .any(|d| d.contains("Case count"))
        );
        let bytes = serde_json::to_vec(&report.baseline()).expect("valid test data");
        assert_eq!(
            parse_twin_baseline(&bytes).expect("valid test data"),
            report.baseline()
        );
        assert!(parse_twin_baseline(b"{}").is_err());
    }

    #[test]
    fn rejects_malformed_sets() {
        let base = r#"{"id":"a","phenomenon":"p","from":"en","to":"de","source":"s","good":"g","harmful":"h","harmless":"k"}"#;
        let wrap = |split: &str, version: u32, cases: &str| {
            format!(r#"{{"schema_version":{version},"split":"{split}","cases":[{cases}]}}"#)
        };
        assert!(parse_twin_set(wrap("sealed", 1, base).as_bytes()).is_ok());
        assert!(parse_twin_set(wrap("sealed", 2, base).as_bytes()).is_err());
        assert!(parse_twin_set(wrap("other", 1, base).as_bytes()).is_err());
        assert!(parse_twin_set(wrap("sealed", 1, "").as_bytes()).is_err());
        assert!(parse_twin_set(wrap("sealed", 1, &format!("{base},{base}")).as_bytes()).is_err());
        for (from, to) in [
            (r#""id":"a""#, r#""id":"a b""#),
            (r#""good":"g""#, r#""good":"h""#),
            (r#""harmless":"k""#, r#""harmless":"g""#),
            (r#""source":"s""#, r#""source":" ""#),
            (r#""to":"de""#, r#""to":"../x""#),
            (r#""phenomenon":"p""#, r#""phenomenon":"""#),
            (r#""harmless":"k""#, r#""harmless":"k","extra":1"#),
        ] {
            let case = base.replace(from, to);
            assert!(
                parse_twin_set(wrap("sealed", 1, &case).as_bytes()).is_err(),
                "{to}"
            );
        }
        assert!(parse_twin_set(b"not json").is_err());
    }
}
