//! A bounded, read-only experiment for a possible count marker.
//! Only the observer decides whether a reply contains the marker.
use serde::{Deserialize, Serialize};
use ut_core::{UtError, UtResult};

pub mod noise;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Scene {
    objects: u8,
    actors: u8,
    trips: u8,
}

impl Scene {
    fn valid(self) -> bool {
        self.objects > 0 && self.actors > 0 && self.trips > 0
    }
}

const fn scene(objects: u8, actors: u8, trips: u8) -> Scene {
    Scene {
        objects,
        actors,
        trips,
    }
}

const BASE: Scene = scene(1, 1, 1);
// Vary one dimension at a time. Three distinguishes a pair from any plurality.
const PROBES: [Scene; 6] = [
    scene(2, 1, 1),
    scene(1, 2, 1),
    scene(1, 1, 2),
    scene(3, 1, 1),
    scene(1, 3, 1),
    scene(1, 1, 3),
];

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Reply {
    Marked,
    Plain,
    Declined,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Observation {
    partner: String,
    scene: Scene,
    reply: Reply,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Study {
    partner: String,
    marker: String,
    observations: Vec<Observation>,
    predict: Option<Scene>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Rule {
    TwoObjects,
    MultipleObjects,
    TwoActors,
    MultipleActors,
    TwoTrips,
    MultipleTrips,
}

const RULES: [Rule; 6] = [
    Rule::TwoObjects,
    Rule::MultipleObjects,
    Rule::TwoActors,
    Rule::MultipleActors,
    Rule::TwoTrips,
    Rule::MultipleTrips,
];

impl Rule {
    fn description(self) -> &'static str {
        match self {
            Self::TwoObjects => "exactly two objects",
            Self::MultipleObjects => "more than one object",
            Self::TwoActors => "exactly two actors",
            Self::MultipleActors => "more than one actor",
            Self::TwoTrips => "exactly two trips",
            Self::MultipleTrips => "more than one trip",
        }
    }

    fn marked(self, s: Scene) -> bool {
        match self {
            Self::TwoObjects => s.objects == 2,
            Self::MultipleObjects => s.objects > 1,
            Self::TwoActors => s.actors == 2,
            Self::MultipleActors => s.actors > 1,
            Self::TwoTrips => s.trips == 2,
            Self::MultipleTrips => s.trips > 1,
        }
    }
}

#[derive(Serialize)]
pub struct Proposal {
    pub scene: Scene,
    pub if_marked: Vec<Rule>,
    pub if_plain: Vec<Rule>,
}

#[derive(Serialize)]
pub struct Report {
    pub status: &'static str,
    pub candidates: Vec<Rule>,
    pub evidence_rows: Vec<usize>,
    pub declined_rows: Vec<usize>,
    pub next: Option<Proposal>,
    pub predicted_marker: Option<bool>,
}

impl Report {
    pub fn summary(&self) -> String {
        let descriptions = |rules: &[Rule]| {
            rules
                .iter()
                .map(|r| r.description())
                .collect::<Vec<_>>()
                .join(", ")
        };
        let mut text = format!(
            "{} observations, {} declined.\n",
            self.evidence_rows.len(),
            self.declined_rows.len()
        );
        if self.candidates.is_empty() {
            return text
                + "No tested rule fits. Check the observations or consider a different explanation.";
        }
        text.push_str(&format!(
            "The evidence still allows {}.\n",
            descriptions(&self.candidates)
        ));
        if let Some(next) = &self.next {
            let s = next.scene;
            text.push_str(&format!(
                "Try a scene with objects = {}, actors = {}, trips = {}.\n",
                s.objects, s.actors, s.trips
            ));
            if !next.if_marked.is_empty() && !next.if_plain.is_empty() {
                text.push_str(&format!(
                    "A reply with the marker supports {}.\nA reply without it supports {}.\n",
                    descriptions(&next.if_marked),
                    descriptions(&next.if_plain)
                ));
            }
        }
        text.push_str(match self.predicted_marker {
            None if self.status == "ambiguous" => {
                "The rules still disagree. Leave the prediction open."
            }
            None => "No prediction for this study.",
            Some(true) => "The remaining rules predict a marker. Test this on a new example.",
            Some(false) => "The remaining rules predict no marker. Test this on a new example.",
        });
        text
    }
}

fn split(candidates: &[Rule], s: Scene) -> Proposal {
    let (if_marked, if_plain) = candidates.iter().copied().partition(|rule| rule.marked(s));
    Proposal {
        scene: s,
        if_marked,
        if_plain,
    }
}

/// Declined probes after which the tolerant analysis stops proposing scenes.
pub const MAX_DECLINES: usize = 3;

/// What the tolerant analysis says about the scene in `predict`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// Every rule still alive gives this answer.
    Answer(bool),
    /// The alive rules disagree, the evidence is thin, or no scene was asked about.
    Withheld,
    /// Every listed rule has more than `k` contradictions.
    OutsideKnownRules,
}

#[derive(Serialize)]
pub struct Tolerant {
    pub report: Report,
    /// Answered observations each rule contradicts, in the order of the rule list.
    pub contradictions: [usize; RULES.len()],
    pub outcome: Outcome,
}

/// Noise-free analysis: one contradiction removes a rule.
pub fn analyze(study: &Study) -> UtResult<Report> {
    Ok(tally(study, 0, false)?.report)
}

/// A rule stays alive while it contradicts at most `k` answered observations.
/// A declined scene counts for and against nothing and is not proposed again.
/// If the one-change scenes run out, a compound scene that still separates the
/// alive rules is proposed, until `MAX_DECLINES` declines have been recorded.
pub fn analyze_tolerant(study: &Study, k: usize) -> UtResult<Tolerant> {
    tally(study, k, true)
}

fn tally(study: &Study, k: usize, fallback: bool) -> UtResult<Tolerant> {
    let invalid =
        |s: &str| s.is_empty() || s.len() > 128 || s.trim() != s || s.chars().any(char::is_control);
    if invalid(&study.partner)
        || invalid(&study.marker)
        || study.observations.len() > 4096
        || study.predict.is_some_and(|s| !s.valid())
        || study
            .observations
            .iter()
            .any(|r| invalid(&r.partner) || !r.scene.valid())
    {
        return Err(UtError::Usage("Use nonempty partner and marker labels, counts from 1 to 255 and up to 4096 observations.".into()));
    }
    let mut contradictions = [0usize; RULES.len()];
    let mut evidence_rows = Vec::new();
    let mut declined_rows = Vec::new();
    let mut asked = Vec::new();
    let mut declined = Vec::new();
    let mut marked = false;
    let mut plain = false;
    for (i, obs) in study.observations.iter().enumerate() {
        if obs.partner != study.partner {
            continue;
        }
        asked.push(obs.scene);
        if obs.reply == Reply::Declined {
            declined_rows.push(i + 1);
            declined.push(obs.scene);
            continue;
        }
        evidence_rows.push(i + 1);
        marked |= obs.reply == Reply::Marked;
        plain |= obs.reply == Reply::Plain;
        for (count, rule) in contradictions.iter_mut().zip(RULES) {
            *count += usize::from(rule.marked(obs.scene) != (obs.reply == Reply::Marked));
        }
    }
    let candidates: Vec<Rule> = RULES
        .into_iter()
        .zip(contradictions)
        .filter_map(|(rule, count)| (count <= k).then_some(rule))
        .collect();
    let status = match candidates.len() {
        0 => "conflict",
        _ if !(marked && plain) => "insufficient",
        1 => "candidate",
        _ => "ambiguous",
    };
    // With equal priors and binary answers, the most balanced partition gives
    // the highest information gain. Keep ties reproducible. An answered scene
    // stays eligible only while the alive rules still disagree about it.
    let best = |pool: &[Scene]| {
        pool.iter()
            .filter(|s| !declined.contains(s))
            .map(|&s| split(&candidates, s))
            .filter(|p| !p.if_marked.is_empty() && (!p.if_plain.is_empty() || !marked))
            .min_by_key(|p| p.if_marked.len().abs_diff(p.if_plain.len()))
    };
    let next = if candidates.is_empty() || (fallback && declined.len() >= MAX_DECLINES) {
        None
    } else if !plain && !asked.contains(&BASE) {
        Some(split(&candidates, BASE))
    } else {
        best(&PROBES).or_else(|| {
            let compound: Vec<Scene> = (0..64u8)
                .map(|i| scene(1 + i / 16, 1 + i / 4 % 4, 1 + i % 4))
                .collect();
            fallback.then(|| best(&compound)).flatten()
        })
    };
    let predicted_marker = study.predict.and_then(|s| {
        let guess = candidates.first()?.marked(s);
        (marked && plain && candidates.iter().all(|r| r.marked(s) == guess)).then_some(guess)
    });
    let outcome = match predicted_marker {
        Some(answer) => Outcome::Answer(answer),
        None if candidates.is_empty() => Outcome::OutsideKnownRules,
        None => Outcome::Withheld,
    };
    Ok(Tolerant {
        report: Report {
            status,
            candidates,
            evidence_rows,
            declined_rows,
            next,
            predicted_marker,
        },
        contradictions,
        outcome,
    })
}

fn observation(s: Scene, reply: Reply) -> Observation {
    Observation {
        partner: "A".into(),
        scene: s,
        reply,
    }
}

pub fn example() -> Study {
    Study {
        partner: "A".into(),
        marker: "-ta".into(),
        observations: vec![
            observation(BASE, Reply::Plain),
            observation(scene(2, 1, 1), Reply::Marked),
            observation(scene(1, 2, 1), Reply::Plain),
            observation(scene(1, 1, 2), Reply::Plain),
        ],
        predict: Some(scene(3, 1, 1)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declining_is_not_negative_and_a_conflict_stops_predictions() {
        let mut study = example();
        let report = analyze(&study).expect("example");
        assert_eq!(report.status, "ambiguous");
        assert_eq!(report.predicted_marker, None);
        let next = report.next.expect("test three objects");
        assert_eq!(next.scene, scene(3, 1, 1));
        assert_eq!(next.if_marked, [Rule::MultipleObjects]);
        assert_eq!(next.if_plain, [Rule::TwoObjects]);
        study
            .observations
            .push(observation(next.scene, Reply::Declined));
        let skipped = analyze(&study).expect("skip");
        assert_eq!(skipped.declined_rows, [5]);
        assert_eq!(skipped.candidates, report.candidates);
        assert!(skipped.next.is_none());
        study
            .observations
            .push(observation(next.scene, Reply::Marked));
        let answered = analyze(&study).expect("answer");
        assert_eq!(answered.status, "candidate");
        assert_eq!(answered.predicted_marker, Some(true));
        study
            .observations
            .push(observation(next.scene, Reply::Plain));
        let conflict = analyze(&study).expect("conflict");
        assert_eq!(conflict.status, "conflict");
        assert!(conflict.next.is_none() && conflict.predicted_marker.is_none());
        study.partner = "B".into();
        let fresh = analyze(&study).expect("new partner");
        assert!(fresh.evidence_rows.is_empty());
        assert_eq!(fresh.status, "insufficient");
        assert_eq!(fresh.next.expect("ask for baseline").scene, BASE);
        assert_eq!(fresh.predicted_marker, None);
        study.predict = Some(scene(0, 1, 1));
        assert!(analyze(&study).is_err());
        study.predict = None;
        study.observations[0].partner = " ".into();
        assert!(analyze(&study).is_err());
    }

    #[test]
    fn equal_cost_across_all_six_rules() {
        let mut totals = [(0, 0, 0); 2];
        for (active, total) in [false, true].into_iter().zip(&mut totals) {
            for truth in RULES {
                let mut study = example();
                study.observations = vec![
                    observation(BASE, Reply::Plain),
                    observation(scene(2, 2, 2), Reply::Marked),
                ];
                for fixed in &PROBES[..3] {
                    let next = if active {
                        analyze(&study).expect("step").next.expect("probe").scene
                    } else {
                        *fixed
                    };
                    study.observations.push(observation(
                        next,
                        if truth.marked(next) {
                            Reply::Marked
                        } else {
                            Reply::Plain
                        },
                    ));
                    if analyze(&study).expect("test").status == "candidate" {
                        break;
                    }
                }
                for novel in [scene(4, 2, 1), scene(1, 4, 2), scene(2, 1, 4)] {
                    study.predict = Some(novel);
                    let reopened: Study =
                        serde_json::from_slice(&serde_json::to_vec(&study).expect("save"))
                            .expect("read");
                    match analyze(&reopened).expect("predict").predicted_marker {
                        Some(answer) if answer == truth.marked(novel) => total.0 += 1,
                        Some(_) => total.1 += 1,
                        None => total.2 += 1,
                    }
                }
            }
        }
        assert_eq!(totals, [(12, 0, 6), (18, 0, 0)]);

        // Choosing a weak fixed order would overstate the benefit. Check every
        // three-scene subset, including the best one for these exact targets.
        let mut fixed_histogram = std::collections::BTreeMap::new();
        for mask in (0u8..64).filter(|bits| bits.count_ones() == 3) {
            let mut correct = 0;
            for truth in RULES {
                let mut study = example();
                study.observations = vec![
                    observation(BASE, Reply::Plain),
                    observation(scene(2, 2, 2), Reply::Marked),
                ];
                for (i, &s) in PROBES.iter().enumerate() {
                    if mask & (1 << i) != 0 {
                        study.observations.push(observation(
                            s,
                            if truth.marked(s) {
                                Reply::Marked
                            } else {
                                Reply::Plain
                            },
                        ));
                    }
                }
                for novel in [scene(4, 2, 1), scene(1, 4, 2), scene(2, 1, 4)] {
                    study.predict = Some(novel);
                    if let Some(answer) = analyze(&study).expect("check fixed").predicted_marker {
                        assert_eq!(truth.marked(novel), answer);
                        correct += 1;
                    }
                }
            }
            *fixed_histogram.entry(correct).or_insert(0) += 1;
        }
        assert_eq!(fixed_histogram, [(9, 4), (12, 7), (14, 9)].into());
    }
}
