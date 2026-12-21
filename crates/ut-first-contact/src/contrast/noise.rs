//! Seeded sessions that measure the tolerant count-marker analysis under
//! mistaken replies, a declined probe and a true rule outside the six listed.
use std::ops::Range;

use serde::Serialize;

use super::{
    Observation, Outcome, RULES, Reply, Rule, Scene, Study, analyze_bayesian, analyze_tolerant,
    scene,
};

/// Seeds for the reported table. No other test or fixture in this crate uses them.
pub const MEASUREMENT_SEEDS: Range<u64> = 9001..9601;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Condition {
    NoNoise,
    OneMistake,
    TwoMistakes,
    OneDecline,
    OutsideList,
}

const CONDITIONS: [Condition; 5] = [
    Condition::NoNoise,
    Condition::OneMistake,
    Condition::TwoMistakes,
    Condition::OneDecline,
    Condition::OutsideList,
];

/// Counts for one condition and tolerance. Each session asks three questions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NoiseRow {
    pub condition: Condition,
    pub k: usize,
    pub sessions: usize,
    pub correct: usize,
    pub wrong: usize,
    pub withheld: usize,
    /// Sessions that ended with every listed rule ruled out. This is a false
    /// alarm unless the condition is `OutsideList`, where it is a detection.
    pub outside_known_rules: usize,
    /// Probes put to the partner, including declined ones.
    pub probes: usize,
}

#[derive(Clone, Copy)]
enum Truth {
    Listed(Rule),
    /// Exactly three in one dimension. A two-count probe contradicts both listed rules.
    Three(usize),
    /// Two or four in one dimension. Looks like "exactly two" up to three.
    Even(usize),
    /// More than one in one dimension while the others stay at one.
    Alone(usize),
}

impl Truth {
    fn marked(self, s: Scene) -> bool {
        let counts = [s.objects, s.actors, s.trips];
        match self {
            Self::Listed(rule) => rule.marked(s),
            Self::Three(d) => counts[d] == 3,
            Self::Even(d) => counts[d].is_multiple_of(2),
            Self::Alone(d) => counts[d] > 1 && counts.iter().filter(|&&c| c > 1).count() == 1,
        }
    }
}

fn splitmix(state: &mut u64) -> usize {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((z ^ (z >> 31)) >> 16) as usize
}

/// One fresh session. The seed fixes the hidden rule, the three questions and
/// which of the first three probes go wrong, so every `k` sees the same case.
fn session(seed: u64, condition: Condition, k: usize, row: &mut NoiseRow) {
    let mut rng = seed;
    let (pick, dim) = (splitmix(&mut rng), splitmix(&mut rng) % 3);
    let truth = match (condition, pick % 3) {
        (Condition::OutsideList, 0) => Truth::Three(dim),
        (Condition::OutsideList, 1) => Truth::Even(dim),
        (Condition::OutsideList, _) => Truth::Alone(dim),
        _ => Truth::Listed(RULES[pick % RULES.len()]),
    };
    let mut count = || 1 + (splitmix(&mut rng) % 4) as u8;
    let questions = [(); 3].map(|()| scene(count(), count(), count()));
    let first = splitmix(&mut rng) % 3;
    let second = (first + 1 + splitmix(&mut rng) % 2) % 3;
    let (flips, decline) = match condition {
        Condition::OneMistake => (vec![first], None),
        Condition::TwoMistakes => (vec![first, second], None),
        Condition::OneDecline => (vec![], Some(first)),
        Condition::NoNoise | Condition::OutsideList => (vec![], None),
    };

    let mut study = Study {
        partner: "A".into(),
        marker: "-ta".into(),
        observations: Vec::new(),
        predict: None,
    };
    // Every answered probe adds a contradiction to a rule that is still alive,
    // so this bound is never the reason a session stops.
    for step in 0..RULES.len() * (k + 1) + super::MAX_DECLINES + 2 {
        let Some(next) = analyze_tolerant(&study, k).expect("valid").report.next else {
            break;
        };
        let reply = if decline == Some(step) {
            Reply::Declined
        } else if truth.marked(next.scene) != flips.contains(&step) {
            Reply::Marked
        } else {
            Reply::Plain
        };
        study.observations.push(Observation {
            partner: "A".into(),
            scene: next.scene,
            reply,
        });
    }
    row.sessions += 1;
    row.probes += study.observations.len();
    for (i, question) in questions.into_iter().enumerate() {
        study.predict = Some(question);
        match analyze_tolerant(&study, k).expect("valid").outcome {
            Outcome::Answer(answer) if answer == truth.marked(question) => row.correct += 1,
            Outcome::Answer(_) => row.wrong += 1,
            Outcome::Withheld => row.withheld += 1,
            Outcome::OutsideKnownRules => {
                row.withheld += 1;
                row.outside_known_rules += usize::from(i == 0);
            }
        }
    }
}

fn bayesian_session(seed: u64, condition: Condition, row: &mut NoiseRow) {
    let mut rng = seed;
    let (pick, dim) = (splitmix(&mut rng), splitmix(&mut rng) % 3);
    let truth = match (condition, pick % 3) {
        (Condition::OutsideList, 0) => Truth::Three(dim),
        (Condition::OutsideList, 1) => Truth::Even(dim),
        (Condition::OutsideList, _) => Truth::Alone(dim),
        _ => Truth::Listed(RULES[pick % RULES.len()]),
    };
    let mut count = || 1 + (splitmix(&mut rng) % 4) as u8;
    let questions = [(); 3].map(|()| scene(count(), count(), count()));
    let first = splitmix(&mut rng) % 3;
    let second = (first + 1 + splitmix(&mut rng) % 2) % 3;
    let (flips, decline) = match condition {
        Condition::OneMistake => (vec![first], None),
        Condition::TwoMistakes => (vec![first, second], None),
        Condition::OneDecline => (vec![], Some(first)),
        Condition::NoNoise | Condition::OutsideList => (vec![], None),
    };

    let mut study = Study {
        partner: "A".into(),
        marker: "-ta".into(),
        observations: Vec::new(),
        predict: None,
    };
    for step in 0..20 {
        let Some(next) = analyze_bayesian(&study).expect("valid").next else {
            break;
        };
        let reply = if decline == Some(step) {
            Reply::Declined
        } else if truth.marked(next.scene) != flips.contains(&step) {
            Reply::Marked
        } else {
            Reply::Plain
        };
        study.observations.push(Observation {
            partner: "A".into(),
            scene: next.scene,
            reply,
        });
    }
    row.sessions += 1;
    row.probes += study.observations.len();
    for (i, question) in questions.into_iter().enumerate() {
        study.predict = Some(question);
        match analyze_bayesian(&study).expect("valid").outcome {
            Outcome::Answer(answer) if answer == truth.marked(question) => row.correct += 1,
            Outcome::Answer(_) => row.wrong += 1,
            Outcome::Withheld => row.withheld += 1,
            Outcome::OutsideKnownRules => {
                row.withheld += 1;
                row.outside_known_rules += usize::from(i == 0);
            }
        }
    }
}

/// Run the open-world Bayesian experimental design across every condition without supplying `k`.
pub fn run_bayesian_benchmark(seeds: Range<u64>) -> Vec<NoiseRow> {
    CONDITIONS
        .into_iter()
        .map(|condition| {
            let mut row = NoiseRow {
                condition,
                k: usize::MAX,
                sessions: 0,
                correct: 0,
                wrong: 0,
                withheld: 0,
                outside_known_rules: 0,
                probes: 0,
            };
            for seed in seeds.clone() {
                bayesian_session(seed, condition, &mut row);
            }
            row
        })
        .collect()
}

/// Run every condition at k = 0, 1 and 2 over the same seeds.
pub fn run_noise_benchmark(seeds: Range<u64>) -> Vec<NoiseRow> {
    let mut rows = Vec::new();
    for condition in CONDITIONS {
        for k in 0..3 {
            let mut row = NoiseRow {
                condition,
                k,
                sessions: 0,
                correct: 0,
                wrong: 0,
                withheld: 0,
                outside_known_rules: 0,
                probes: 0,
            };
            for seed in seeds.clone() {
                session(seed, condition, k, &mut row);
            }
            rows.push(row);
        }
    }
    rows
}

/// Markdown table of the rows, in the form used by `docs/first-contact-noise.md`.
pub fn noise_table(rows: &[NoiseRow]) -> String {
    let mut table = String::from(
        "| Condition | k | Correct | Wrong | Withheld | Outside-rules sessions | Sessions | Probes |\n| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |\n",
    );
    for r in rows {
        let label = match r.condition {
            Condition::NoNoise => "(a) no noise",
            Condition::OneMistake => "(b) one mistaken reply",
            Condition::TwoMistakes => "(c) two mistaken replies",
            Condition::OneDecline => "(d) one declined probe",
            Condition::OutsideList => "(e) rule outside the list",
        };
        table.push_str(&format!(
            "| {label} | {} | {} | {} | {} | {} | {} | {} |\n",
            r.k, r.correct, r.wrong, r.withheld, r.outside_known_rules, r.sessions, r.probes
        ));
    }
    table
}

/// Markdown table comparing tolerant `k = 0..=2` and open-world Bayesian rows.
pub fn noise_table_with_bayesian(rows: &[NoiseRow], bayes: &[NoiseRow]) -> String {
    let mut table = noise_table(rows);
    for r in bayes {
        let label = match r.condition {
            Condition::NoNoise => "(a) no noise",
            Condition::OneMistake => "(b) one mistaken reply",
            Condition::TwoMistakes => "(c) two mistaken replies",
            Condition::OneDecline => "(d) one declined probe",
            Condition::OutsideList => "(e) rule outside the list",
        };
        table.push_str(&format!(
            "| {label} | bayesian | {} | {} | {} | {} | {} | {} |\n",
            r.correct, r.wrong, r.withheld, r.outside_known_rules, r.sessions, r.probes
        ));
    }
    table
}

#[cfg(test)]
mod tests {
    use super::super::{BASE, MAX_DECLINES, PROBES, Proposal, Report, analyze};
    use super::*;

    /// Seeds used while writing this module. The table uses `MEASUREMENT_SEEDS`.
    const DEVELOPMENT_SEEDS: Range<u64> = 5001..5201;

    fn study(observations: Vec<Observation>, predict: Option<Scene>) -> Study {
        Study {
            partner: "A".into(),
            marker: "-ta".into(),
            observations,
            predict,
        }
    }

    fn obs(s: Scene, reply: Reply) -> Observation {
        Observation {
            partner: "A".into(),
            scene: s,
            reply,
        }
    }

    /// The analysis as it stood before contradiction counts: one contradiction
    /// removes a rule and a scene is never proposed twice.
    fn single_contradiction_reference(study: &Study) -> Report {
        let split = |candidates: &[Rule], s: Scene| {
            let (if_marked, if_plain) = candidates.iter().copied().partition(|r| r.marked(s));
            Proposal {
                scene: s,
                if_marked,
                if_plain,
            }
        };
        let mut candidates = RULES.to_vec();
        let (mut evidence_rows, mut declined_rows, mut asked) = (vec![], vec![], vec![]);
        let (mut marked, mut plain) = (false, false);
        for (i, o) in study.observations.iter().enumerate() {
            asked.push(o.scene);
            if o.reply == Reply::Declined {
                declined_rows.push(i + 1);
                continue;
            }
            evidence_rows.push(i + 1);
            marked |= o.reply == Reply::Marked;
            plain |= o.reply == Reply::Plain;
            candidates.retain(|rule| rule.marked(o.scene) == (o.reply == Reply::Marked));
        }
        let status = match candidates.len() {
            0 => "conflict",
            _ if !(marked && plain) => "insufficient",
            1 => "candidate",
            _ => "ambiguous",
        };
        let next = if candidates.is_empty() {
            None
        } else if !plain && !asked.contains(&BASE) {
            Some(split(&candidates, BASE))
        } else {
            PROBES
                .iter()
                .filter(|s| !asked.contains(s))
                .map(|&s| split(&candidates, s))
                .filter(|p| !p.if_marked.is_empty() && (!p.if_plain.is_empty() || !marked))
                .min_by_key(|p| p.if_marked.len().abs_diff(p.if_plain.len()))
        };
        let predicted_marker = study.predict.and_then(|s| {
            let guess = candidates.first()?.marked(s);
            (marked && plain && candidates.iter().all(|r| r.marked(s) == guess)).then_some(guess)
        });
        Report {
            status,
            candidates,
            evidence_rows,
            declined_rows,
            next,
            predicted_marker,
        }
    }

    #[test]
    fn k_zero_reproduces_single_contradiction_elimination_exactly() {
        let json = |r: &Report| serde_json::to_value(r).expect("report");
        let mut rng = 4242;
        let mut with_declines = 0;
        for _ in 0..3000 {
            let mut pool = vec![BASE, scene(2, 2, 2)];
            pool.extend(PROBES);
            let rows = (0..splitmix(&mut rng) % 9)
                .map(|_| {
                    let s = pool[splitmix(&mut rng) % pool.len()];
                    let reply = [Reply::Marked, Reply::Plain, Reply::Declined];
                    obs(s, reply[splitmix(&mut rng) % 3])
                })
                .collect();
            let case = study(rows, Some(pool[splitmix(&mut rng) % pool.len()]));
            let expected = single_contradiction_reference(&case);
            assert_eq!(json(&analyze(&case).expect("k0")), json(&expected));

            // The tolerant entry point differs only in what it proposes after
            // a decline: it may offer a compound scene, and it stops at the bound.
            let mut tolerant = analyze_tolerant(&case, 0).expect("tolerant");
            if expected.declined_rows.is_empty() {
                assert_eq!(json(&tolerant.report), json(&expected));
            } else {
                with_declines += 1;
                tolerant.report.next = None;
                let mut same = expected;
                same.next = None;
                assert_eq!(json(&tolerant.report), json(&same));
            }
        }
        assert!(with_declines > 500);
    }

    #[test]
    fn a_declined_probe_changes_no_count_and_is_not_asked_again() {
        for seed in DEVELOPMENT_SEEDS {
            for k in 0..3 {
                let truth = RULES[seed as usize % RULES.len()];
                let mut case = study(vec![], None);
                let mut declines = 0;
                for step in 0..40 {
                    let before = analyze_tolerant(&case, k).expect("before");
                    let Some(next) = before.report.next else {
                        break;
                    };
                    // Decline every third probe, starting at a seeded offset.
                    if (step + seed as usize).is_multiple_of(3) {
                        declines += 1;
                        case.observations.push(obs(next.scene, Reply::Declined));
                        let after = analyze_tolerant(&case, k).expect("after");
                        assert_eq!(after.contradictions, before.contradictions);
                        assert_eq!(after.report.candidates, before.report.candidates);
                        assert_eq!(after.report.status, before.report.status);
                        assert!(after.report.next.as_ref().is_none_or(|p| {
                            case.observations
                                .iter()
                                .all(|o| o.reply != Reply::Declined || o.scene != p.scene)
                        }));
                        assert_eq!(after.report.next.is_none(), declines == MAX_DECLINES);
                    } else {
                        let reply = if truth.marked(next.scene) {
                            Reply::Marked
                        } else {
                            Reply::Plain
                        };
                        case.observations.push(obs(next.scene, reply));
                    }
                }
                assert!(declines > 0 && declines <= MAX_DECLINES, "{seed} {k}");
                let end = analyze_tolerant(&case, k).expect("end");
                assert!(end.report.next.is_none(), "{seed} {k}");
            }
        }
        // Three declines and nothing else: no further probe, and no answer.
        let mut case = study(vec![], Some(scene(2, 1, 1)));
        for _ in 0..MAX_DECLINES {
            let next = analyze_tolerant(&case, 1).expect("ask").report.next;
            case.observations
                .push(obs(next.expect("probe").scene, Reply::Declined));
        }
        let end = analyze_tolerant(&case, 1).expect("end");
        assert!(end.report.next.is_none());
        assert_eq!(end.outcome, Outcome::Withheld);
        assert_eq!(end.contradictions, [0; 6]);
    }

    #[test]
    fn a_compound_scene_replaces_a_declined_separating_probe() {
        let mut case = study(
            vec![
                obs(BASE, Reply::Plain),
                obs(scene(2, 1, 1), Reply::Marked),
                obs(scene(3, 1, 1), Reply::Declined),
            ],
            Some(scene(4, 1, 1)),
        );
        let stuck = analyze_tolerant(&case, 0).expect("declined");
        assert_eq!(stuck.outcome, Outcome::Withheld);
        let next = stuck.report.next.expect("another separating scene");
        assert_ne!(next.scene, scene(3, 1, 1));
        assert_eq!(next.if_marked, [Rule::MultipleObjects]);
        assert_eq!(next.if_plain, [Rule::TwoObjects]);
        case.observations.push(obs(next.scene, Reply::Marked));
        let done = analyze_tolerant(&case, 0).expect("answered");
        assert_eq!(done.outcome, Outcome::Answer(true));
        assert!(analyze(&case).expect("k0").next.is_none());
    }

    #[test]
    fn counts_keep_a_rule_alive_until_it_exceeds_k() {
        // The truth is "exactly two objects". The reply to three objects is wrong.
        let mut case = study(
            vec![
                obs(BASE, Reply::Plain),
                obs(scene(2, 1, 1), Reply::Marked),
                obs(scene(3, 1, 1), Reply::Marked),
            ],
            Some(scene(4, 1, 1)),
        );
        let strict = analyze_tolerant(&case, 0).expect("k0");
        assert_eq!(strict.report.candidates, [Rule::MultipleObjects]);
        assert_eq!(strict.outcome, Outcome::Answer(true));
        let lenient = analyze_tolerant(&case, 1).expect("k1");
        assert_eq!(lenient.contradictions, [1, 0, 2, 2, 2, 2]);
        assert_eq!(lenient.outcome, Outcome::Withheld);
        // It asks again instead of answering, and two honest replies settle it.
        for _ in 0..2 {
            let next = analyze_tolerant(&case, 1).expect("ask").report.next;
            assert_eq!(next.expect("separating scene").scene, scene(3, 1, 1));
            case.observations.push(obs(scene(3, 1, 1), Reply::Plain));
        }
        let settled = analyze_tolerant(&case, 1).expect("settled");
        assert_eq!(settled.report.candidates, [Rule::TwoObjects]);
        assert_eq!(settled.outcome, Outcome::Answer(false));

        // Replies that fit no listed rule end in the explicit outcome.
        case.observations = vec![obs(BASE, Reply::Marked), obs(BASE, Reply::Marked)];
        let outside = analyze_tolerant(&case, 1).expect("outside");
        assert_eq!(outside.outcome, Outcome::OutsideKnownRules);
        assert!(outside.report.candidates.is_empty() && outside.report.next.is_none());
        let json = serde_json::to_value(&outside).expect("json");
        assert_eq!(json["outcome"], "outside_known_rules");
        assert_eq!(
            analyze_tolerant(&case, 2).expect("k2").outcome,
            Outcome::Withheld
        );
    }

    fn check_properties(rows: &[NoiseRow], sessions: usize) {
        assert_eq!(rows.len(), 15);
        for r in rows {
            assert_eq!(r.sessions, sessions);
            assert_eq!(r.correct + r.wrong + r.withheld, 3 * sessions);
            let mistakes = match r.condition {
                Condition::NoNoise | Condition::OneDecline => 0,
                Condition::OneMistake => 1,
                Condition::TwoMistakes => 2,
                Condition::OutsideList => continue,
            };
            if r.k >= mistakes {
                // The true rule cannot exceed k contradictions, so it stays
                // alive and every answer agrees with it.
                assert_eq!(r.wrong, 0, "{r:?}");
                assert_eq!(r.outside_known_rules, 0, "{r:?}");
            }
            if r.condition == Condition::NoNoise {
                assert_eq!((r.correct, r.withheld), (3 * sessions, 0), "{r:?}");
            }
        }
    }

    #[test]
    fn tolerance_removes_the_errors_that_mistakes_cause_at_k_zero() {
        let rows = run_noise_benchmark(DEVELOPMENT_SEEDS);
        check_properties(&rows, DEVELOPMENT_SEEDS.count());
        let row = |condition, k| {
            rows.iter()
                .find(|r| r.condition == condition && r.k == k)
                .expect("row")
        };
        // The comparison is not vacuous: without tolerance the same mistakes
        // produce wrong answers and false alarms.
        for condition in [Condition::OneMistake, Condition::TwoMistakes] {
            let strict = row(condition, 0);
            assert!(strict.wrong > 0 && strict.outside_known_rules > 0);
        }
        assert!(row(Condition::OutsideList, 0).outside_known_rules > 0);
        assert!(noise_table(&rows).contains("| (d) one declined probe | 2 |"));
    }

    /// Prints the table in `docs/first-contact-noise.md`. Run with `--nocapture`.
    #[test]
    fn measurement_table() {
        let rows = run_noise_benchmark(MEASUREMENT_SEEDS);
        let bayes = run_bayesian_benchmark(MEASUREMENT_SEEDS);
        println!("{}", noise_table_with_bayesian(&rows, &bayes));
        check_properties(&rows, MEASUREMENT_SEEDS.count());
        let dev_bayes = run_bayesian_benchmark(DEVELOPMENT_SEEDS);
        let out_row = dev_bayes
            .iter()
            .find(|r| r.condition == Condition::OutsideList)
            .expect("outside");
        let dev_old_out = run_noise_benchmark(DEVELOPMENT_SEEDS)
            .into_iter()
            .find(|r| r.condition == Condition::OutsideList && r.k == 0)
            .expect("old outside");
        assert!(
            out_row.outside_known_rules > dev_old_out.outside_known_rules,
            "expected Bayesian open-world design to exceed static {} detections, got {}",
            dev_old_out.outside_known_rules,
            out_row.outside_known_rules
        );
    }
}
