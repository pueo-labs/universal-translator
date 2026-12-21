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

#[derive(Serialize)]
pub struct BayesianProposal {
    pub scene: Scene,
    pub eig_bits: f64,
    pub if_marked_top: Option<Rule>,
    pub if_plain_top: Option<Rule>,
}

#[derive(Serialize)]
pub struct BayesianAnalysis {
    pub status: &'static str,
    pub posteriors: [f64; RULES.len()],
    pub outside_rules_prob: f64,
    pub top_rule: Option<Rule>,
    pub evidence_rows: Vec<usize>,
    pub declined_rows: Vec<usize>,
    pub next: Option<BayesianProposal>,
    pub predicted_marker: Option<bool>,
    pub predicted_prob: Option<f64>,
    pub outcome: Outcome,
}

impl BayesianAnalysis {
    /// Posterior probability assigned to `top_rule`, if present.
    pub fn top_posterior(&self) -> Option<f64> {
        let top = self.top_rule?;
        RULES
            .iter()
            .position(|&rule| rule == top)
            .and_then(|idx| self.posteriors.get(idx))
            .copied()
    }

    /// Plain-language summary of the open-world Bayesian analysis.
    pub fn summary(&self) -> String {
        use std::fmt::Write;
        let mut text = format!(
            "Status: {} ({} answered, {} declined, outcome: {:?}).\n",
            self.status,
            self.evidence_rows.len(),
            self.declined_rows.len(),
            self.outcome
        );
        if let Some(top) = self.top_rule {
            let p = self.top_posterior().unwrap_or(0.0);
            let _ = writeln!(
                text,
                "Top rule: {} ({:.3}); outside-known-rules probability: {:.3}.",
                top.description(),
                p,
                self.outside_rules_prob
            );
        } else {
            let _ = writeln!(
                text,
                "Outside-known-rules probability: {:.3}.",
                self.outside_rules_prob
            );
        }
        if let Some(prop) = &self.next {
            let s = prop.scene;
            let _ = writeln!(
                text,
                "Try a scene with objects = {}, actors = {}, trips = {} (EIG {:.3} bits).",
                s.objects, s.actors, s.trips, prop.eig_bits
            );
        }
        match self.outcome {
            Outcome::Answer(true) => text.push_str("Prediction: marker present."),
            Outcome::Answer(false) => text.push_str("Prediction: no marker."),
            Outcome::Withheld => {
                if let Some(q) = self.predicted_prob {
                    let _ = write!(text, "Prediction withheld (posterior P(marker) = {q:.3}).");
                } else {
                    text.push_str("No prediction for this study.");
                }
            }
            Outcome::OutsideKnownRules => {
                text.push_str("Observed replies indicate a rule outside the listed set.");
            }
        }
        text
    }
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

const BAYES_EPSILON: f64 = 0.08;
const BAYES_OTHER_PRIOR: f64 = 0.15;
const MAX_BAYES_PROBES: usize = 12;

fn validate_study(study: &Study) -> UtResult<()> {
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
        return Err(UtError::Usage(
            "Use nonempty partner and marker labels, counts from 1 to 255 and up to 4096 observations."
                .into(),
        ));
    }
    Ok(())
}

fn entropy_bits(probs: &[f64]) -> f64 {
    probs
        .iter()
        .filter(|&&p| p > 1e-12)
        .map(|&p| -p * p.log2())
        .sum()
}

fn rule_dimension(rule: Rule) -> usize {
    match rule {
        Rule::TwoObjects | Rule::MultipleObjects => 0,
        Rule::TwoActors | Rule::MultipleActors => 1,
        Rule::TwoTrips | Rule::MultipleTrips => 2,
    }
}

fn scene_from_dim_count(dim: usize, count: u8) -> Scene {
    match dim {
        0 => scene(count, 1, 1),
        1 => scene(1, count, 1),
        _ => scene(1, 1, count),
    }
}

/// Open-world Bayesian experimental design with a scene-consistent `H_other`
/// alternative hypothesis (`prior = 0.15`), symmetric noise (`epsilon = 0.08`),
/// and active falsification probing along boundary (`4`) and compound scenes.
pub fn analyze_bayesian(study: &Study) -> UtResult<BayesianAnalysis> {
    validate_study(study)?;

    let mut evidence_rows = Vec::new();
    let mut declined_rows = Vec::new();
    let mut declined = Vec::new();
    let mut scene_counts: Vec<(Scene, usize, usize)> = Vec::new();
    let mut marked = false;
    let mut plain = false;

    for (i, obs) in study.observations.iter().enumerate() {
        if obs.partner != study.partner {
            continue;
        }
        if obs.reply == Reply::Declined {
            declined_rows.push(i + 1);
            declined.push(obs.scene);
            continue;
        }
        evidence_rows.push(i + 1);
        let is_marked = obs.reply == Reply::Marked;
        marked |= is_marked;
        plain |= !is_marked;
        if let Some((_, m, p)) = scene_counts.iter_mut().find(|(s, _, _)| *s == obs.scene) {
            if is_marked {
                *m += 1;
            } else {
                *p += 1;
            }
        } else {
            scene_counts.push((obs.scene, usize::from(is_marked), usize::from(!is_marked)));
        }
    }

    let eps = BAYES_EPSILON;
    let one_m = 1.0 - eps;

    // Log-likelihoods (shifted by max at normalization to prevent underflow).
    let mut log_scores = [0.0f64; RULES.len() + 1];
    let rule_prior = (1.0 - BAYES_OTHER_PRIOR) / RULES.len() as f64;
    for (idx, rule) in RULES.iter().enumerate() {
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
    log_scores[RULES.len()] = ll_other;

    let max_ll = log_scores.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let weights: Vec<f64> = log_scores.iter().map(|&x| (x - max_ll).exp()).collect();
    let norm: f64 = weights.iter().sum();
    let probs: Vec<f64> = weights.iter().map(|&w| w / norm).collect();

    let mut posteriors = [0.0f64; RULES.len()];
    posteriors.copy_from_slice(&probs[..RULES.len()]);
    let outside_rules_prob = probs[RULES.len()];

    let top_rule = posteriors
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .map(|(i, _)| RULES[i]);
    let top_prob = top_rule
        .and_then(|r| posteriors.get(RULES.iter().position(|&x| x == r)?).copied())
        .unwrap_or(0.0);

    // Predictive probabilities P(Marked | H, s) and total posterior update helper.
    let marked_likelihood = |s: Scene| -> [f64; RULES.len() + 1] {
        let mut p_m = [0.0f64; RULES.len() + 1];
        for (idx, rule) in RULES.iter().enumerate() {
            p_m[idx] = if rule.marked(s) { one_m } else { eps };
        }
        p_m[RULES.len()] = if let Some(&(_, m, p)) = scene_counts.iter().find(|(sc, _, _)| *sc == s)
        {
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

    let evaluate_probe = |s: Scene| -> BayesianProposal {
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
        let argmax = |v: &[f64]| {
            v[..RULES.len()]
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .map(|(i, _)| RULES[i])
        };
        BayesianProposal {
            scene: s,
            eig_bits,
            if_marked_top: argmax(&post_m),
            if_plain_top: argmax(&post_p),
        }
    };

    // Determine whether active falsification needs more boundary or compound probes.
    let seen_scene = |s: Scene| scene_counts.iter().any(|(sc, _, _)| *sc == s);
    let mut falsification_targets: Vec<Scene> = Vec::new();
    if let Some(best) = top_rule
        && top_prob >= 0.70
        && outside_rules_prob < 0.50
    {
        let dim = rule_dimension(best);
        let compound_three = match dim {
            0 => scene(3, 2, 2),
            1 => scene(2, 3, 2),
            _ => scene(2, 2, 3),
        };
        for candidate in [
            BASE,
            scene_from_dim_count(dim, 2),
            scene_from_dim_count(dim, 3),
            scene_from_dim_count(dim, 4),
            scene(2, 2, 2),
            compound_three,
        ] {
            if !seen_scene(candidate) && !declined.contains(&candidate) {
                falsification_targets.push(candidate);
            }
        }
    }

    let pool: [Scene; 19] = [
        BASE,
        scene(2, 1, 1),
        scene(1, 2, 1),
        scene(1, 1, 2),
        scene(3, 1, 1),
        scene(1, 3, 1),
        scene(1, 1, 3),
        scene(4, 1, 1),
        scene(1, 4, 1),
        scene(1, 1, 4),
        scene(2, 2, 2),
        scene(3, 2, 2),
        scene(2, 3, 2),
        scene(2, 2, 3),
        scene(4, 2, 2),
        scene(2, 4, 2),
        scene(2, 2, 4),
        scene(2, 2, 1),
        scene(1, 2, 2),
    ];

    let settled =
        outside_rules_prob >= 0.65 || (top_prob >= 0.90 && falsification_targets.is_empty());
    let next =
        if declined.len() >= MAX_DECLINES || evidence_rows.len() >= MAX_BAYES_PROBES || settled {
            None
        } else if !plain && !seen_scene(BASE) && !declined.contains(&BASE) {
            Some(evaluate_probe(BASE))
        } else if !falsification_targets.is_empty() && top_prob >= 0.85 {
            falsification_targets
                .iter()
                .map(|&s| evaluate_probe(s))
                .max_by(|a, b| a.eig_bits.total_cmp(&b.eig_bits))
        } else {
            pool.iter()
                .filter(|s| !declined.contains(s))
                .map(|&s| {
                    let mut prop = evaluate_probe(s);
                    // Small bonus for unasked boundary/compound scenes on near-ties.
                    if !seen_scene(s) {
                        prop.eig_bits += 1e-6;
                    }
                    prop
                })
                .max_by(|a, b| a.eig_bits.total_cmp(&b.eig_bits))
        };

    let (predicted_marker, predicted_prob, outcome) = if outside_rules_prob >= 0.50 {
        (None, Some(0.5), Outcome::OutsideKnownRules)
    } else if !(marked && plain) {
        (None, None, Outcome::Withheld)
    } else if let Some(s) = study.predict {
        let q: f64 = RULES
            .iter()
            .zip(posteriors.iter())
            .map(|(r, &p)| if r.marked(s) { p } else { 0.0 })
            .sum::<f64>()
            + 0.5 * outside_rules_prob;
        if q >= 0.85 {
            (Some(true), Some(q), Outcome::Answer(true))
        } else if q <= 0.15 {
            (Some(false), Some(q), Outcome::Answer(false))
        } else {
            (None, Some(q), Outcome::Withheld)
        }
    } else {
        (None, None, Outcome::Withheld)
    };

    let status = if outside_rules_prob >= 0.50 {
        "outside_known_rules"
    } else if !(marked && plain) {
        "insufficient"
    } else if top_prob >= 0.85 && outside_rules_prob < 0.25 {
        "candidate"
    } else {
        "ambiguous"
    };

    Ok(BayesianAnalysis {
        status,
        posteriors,
        outside_rules_prob,
        top_rule,
        evidence_rows,
        declined_rows,
        next,
        predicted_marker,
        predicted_prob,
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

    #[test]
    fn bayesian_converges_cleanly_recovers_from_mistake_and_detects_outside_rules() {
        // 1. Clean convergence across active probes on MultipleObjects.
        let mut study = example();
        study.observations = vec![observation(BASE, Reply::Plain)];
        for _ in 0..8 {
            let Some(prop) = analyze_bayesian(&study).expect("step").next else {
                break;
            };
            assert!(prop.eig_bits >= 0.0);
            let reply = if Rule::MultipleObjects.marked(prop.scene) {
                Reply::Marked
            } else {
                Reply::Plain
            };
            study.observations.push(observation(prop.scene, reply));
        }
        study.predict = Some(scene(4, 2, 1));
        let clean = analyze_bayesian(&study).expect("clean");
        assert_eq!(clean.status, "candidate");
        assert_eq!(clean.top_rule, Some(Rule::MultipleObjects));
        assert_eq!(clean.outcome, Outcome::Answer(true));
        assert!(clean.outside_rules_prob < 0.15);

        // 2. Mistaken reply on scene(3, 1, 1) for TwoObjects recovers with follow-up probes.
        let mut noisy = Study {
            partner: "A".into(),
            marker: "-ta".into(),
            observations: vec![
                observation(BASE, Reply::Plain),
                observation(scene(2, 1, 1), Reply::Marked),
                observation(scene(3, 1, 1), Reply::Marked),
            ],
            predict: None,
        };
        for _ in 0..8 {
            let Some(prop) = analyze_bayesian(&noisy).expect("noisy step").next else {
                break;
            };
            let reply = if Rule::TwoObjects.marked(prop.scene) {
                Reply::Marked
            } else {
                Reply::Plain
            };
            noisy.observations.push(observation(prop.scene, reply));
        }
        noisy.predict = Some(scene(4, 1, 1));
        let recovered = analyze_bayesian(&noisy).expect("recovered");
        assert_eq!(recovered.top_rule, Some(Rule::TwoObjects));
        assert_eq!(recovered.outcome, Outcome::Answer(false));

        // 3. Unlisted rule: even number of objects (2 or 4 marked, 1 or 3 plain).
        // Interactive Bayesian falsification detects it cleanly as OutsideKnownRules.
        let mut outside_study = Study {
            partner: "A".into(),
            marker: "-ta".into(),
            observations: vec![
                observation(BASE, Reply::Plain),
                observation(scene(2, 1, 1), Reply::Marked),
            ],
            predict: None,
        };
        for _ in 0..12 {
            let step = analyze_bayesian(&outside_study).expect("outside step");
            let Some(prop) = step.next else {
                break;
            };
            let reply = if prop.scene.objects.is_multiple_of(2) {
                Reply::Marked
            } else {
                Reply::Plain
            };
            outside_study
                .observations
                .push(observation(prop.scene, reply));
        }
        outside_study.predict = Some(scene(2, 2, 2));
        let outside = analyze_bayesian(&outside_study).expect("outside");
        assert_eq!(outside.status, "outside_known_rules");
        assert_eq!(outside.outcome, Outcome::OutsideKnownRules);
        assert!(outside.outside_rules_prob >= 0.50);
        assert_eq!(outside.predicted_marker, None);
    }

    #[test]
    fn bayesian_respects_max_declines_and_withholds_in_uncertainty_band() {
        // MAX_DECLINES stops further proposals.
        let mut declined_study = example();
        for i in 0..MAX_DECLINES {
            declined_study
                .observations
                .push(observation(scene(3 + i as u8, 1, 1), Reply::Declined));
        }
        let stopped = analyze_bayesian(&declined_study).expect("max declines");
        assert_eq!(stopped.declined_rows.len(), MAX_DECLINES);
        assert!(stopped.next.is_none());

        // Partial evidence leaves TwoObjects and MultipleObjects near 50/50 for scene(3, 1, 1),
        // placing predicted_prob in (0.15, 0.85) and returning Outcome::Withheld.
        let uncertain_study = Study {
            partner: "A".into(),
            marker: "-ta".into(),
            observations: vec![
                observation(BASE, Reply::Plain),
                observation(scene(2, 1, 1), Reply::Marked),
            ],
            predict: Some(scene(3, 1, 1)),
        };
        let uncertain = analyze_bayesian(&uncertain_study).expect("uncertain");
        let p = uncertain.predicted_prob.expect("prob present");
        assert!(
            p > 0.15 && p < 0.85,
            "expected prob in (0.15, 0.85), got {p}"
        );
        assert_eq!(uncertain.predicted_marker, None);
        assert_eq!(uncertain.outcome, Outcome::Withheld);
    }
}
