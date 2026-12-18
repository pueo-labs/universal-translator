use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::{Deserialize, Serialize};

use crate::schema::{
    AbstentionReason, Contradiction, EpistemicStatus, EquivalenceClass, ExchangeEvent,
    ExperimentProposal, Hypothesis, InferenceState, PartnerFeedback, SessionBundle,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WordOrder {
    ActionObject,
    ObjectAction,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorldOntology {
    pub actions: Vec<String>,
    pub objects: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum PredictionOutcome {
    Confident { prediction: String, posterior: f64 },
    Abstain { equivalence_class: EquivalenceClass },
}

/// Replaceable cognitive inference adapter trait — pure Rust BOED runs offline with 0 LLM dependency;
/// future local LLM adapters plug behind this exact boundary without touching `SessionBundle` ground truth.
pub trait InferenceAdapter {
    fn adapter_id(&self) -> &str;
    fn infer(&self, session: &SessionBundle, ontology: &WorldOntology) -> InferenceState;
    fn interpret_inbound(
        &self,
        session: &SessionBundle,
        ontology: &WorldOntology,
        signal_tokens: &[String],
    ) -> PredictionOutcome;
    fn compose_outbound(
        &self,
        session: &SessionBundle,
        ontology: &WorldOntology,
        action: &str,
        object: &str,
    ) -> PredictionOutcome;
    fn propose_next_experiment(
        &self,
        session: &SessionBundle,
        ontology: &WorldOntology,
    ) -> Option<ExperimentProposal>;
}

/// Memorization-only baseline: matches exact previously seen pairs, always abstains on unseen combinations.
pub struct LookupAdapter;

impl InferenceAdapter for LookupAdapter {
    fn adapter_id(&self) -> &str {
        "rust-lookup-baseline-v1"
    }

    fn infer(&self, session: &SessionBundle, _ontology: &WorldOntology) -> InferenceState {
        let active: Vec<&ExchangeEvent> = session
            .events
            .iter()
            .filter(|e| {
                e.superseded_by.is_none()
                    && !matches!(e.partner_feedback, Some(PartnerFeedback::Rejected))
                    && e.world_context.task_succeeded != Some(false)
            })
            .collect();
        let mut hypotheses = Vec::new();
        for ev in &active {
            if let Some((a, o)) = &ev.world_context.demonstrated_pair {
                hypotheses.push(Hypothesis {
                    id: format!("lookup-{}", ev.event_id),
                    description: format!("{} == ({a}, {o})", ev.signal.tokens().join(" ")),
                    status: EpistemicStatus::UnconfirmedModelGuess,
                    posterior_prob: 1.0,
                    log_likelihood: 0.0,
                    supporting_event_ids: vec![ev.event_id],
                    counterexample_event_ids: vec![],
                    depends_on: vec![],
                });
            }
        }
        InferenceState {
            adapter_id: self.adapter_id().into(),
            computed_at_event: session.events.last().map(|e| e.event_id).unwrap_or(0),
            hypotheses,
            equivalence_classes: vec![],
            contradictions: vec![],
            next_proposals: vec![],
        }
    }

    fn interpret_inbound(
        &self,
        session: &SessionBundle,
        _ontology: &WorldOntology,
        signal_tokens: &[String],
    ) -> PredictionOutcome {
        for ev in session.events.iter().rev() {
            if ev.superseded_by.is_some()
                || matches!(ev.partner_feedback, Some(PartnerFeedback::Rejected))
                || ev.world_context.task_succeeded == Some(false)
            {
                continue;
            }
            if ev.signal.tokens() == signal_tokens {
                if let Some((a, o)) = &ev.world_context.demonstrated_pair {
                    return PredictionOutcome::Confident {
                        prediction: format!("{a}:{o}"),
                        posterior: 1.0,
                    };
                }
            }
        }
        PredictionOutcome::Abstain {
            equivalence_class: EquivalenceClass {
                class_id: "unseen-lookup".into(),
                competing_interpretations: vec!["unseen combination".into()],
                combined_posterior: 0.0,
                reason: AbstentionReason::InsufficientContrast,
                distinguishing_experiment: None,
            },
        }
    }

    fn compose_outbound(
        &self,
        session: &SessionBundle,
        _ontology: &WorldOntology,
        action: &str,
        object: &str,
    ) -> PredictionOutcome {
        for ev in session.events.iter().rev() {
            if ev.superseded_by.is_some()
                || matches!(ev.partner_feedback, Some(PartnerFeedback::Rejected))
                || ev.world_context.task_succeeded == Some(false)
            {
                continue;
            }
            if ev
                .world_context
                .demonstrated_pair
                .as_ref()
                .is_some_and(|(a, o)| a == action && o == object)
            {
                return PredictionOutcome::Confident {
                    prediction: ev.signal.tokens().join(" "),
                    posterior: 1.0,
                };
            }
        }
        PredictionOutcome::Abstain {
            equivalence_class: EquivalenceClass {
                class_id: "unseen-outbound".into(),
                competing_interpretations: vec!["unseen combination".into()],
                combined_posterior: 0.0,
                reason: AbstentionReason::InsufficientContrast,
                distinguishing_experiment: None,
            },
        }
    }

    fn propose_next_experiment(
        &self,
        _session: &SessionBundle,
        ontology: &WorldOntology,
    ) -> Option<ExperimentProposal> {
        Some(ExperimentProposal {
            action: ontology.actions.first()?.clone(),
            object: ontology.objects.first()?.clone(),
            expected_information_gain: 0.0,
            rationale: "Lookup baseline does not run active experimental design".into(),
        })
    }
}

/// Exact Factored Bayesian + Sequential BOED (Expected Information Gain) First Contact Adapter.
/// - Infers compositional word order (`AO` vs `OA`) + per-slot lexical posteriors with exact equivalence-class abstention.
/// - Ranks candidate demonstrations using uncertainty, minimal pairs and novelty.
/// - Recovers in 1 turn on partner corrections while leaving unrelated entries undisturbed.
#[derive(Debug, Clone)]
pub struct ExactBoedAdapter {
    pub slip_epsilon: f64,
    pub commit_threshold: f64,
}

impl Default for ExactBoedAdapter {
    fn default() -> Self {
        Self {
            slip_epsilon: 0.03,
            commit_threshold: 0.88,
        }
    }
}

/// Factored posterior over `(word_order, action_lexicon, object_lexicon)`.
struct FactoredBelief {
    order_post: [f64; 2], // [P(AO), P(OA)]
    /// Given order `ord_idx`, posterior distribution `P(signal_tok | concept)` for each action and object,
    /// AND reverse posterior `P(concept | signal_tok)`.
    action_to_tok: [HashMap<String, BTreeMap<String, f64>>; 2],
    object_to_tok: [HashMap<String, BTreeMap<String, f64>>; 2],
    tok_to_action: [HashMap<String, BTreeMap<String, f64>>; 2],
    tok_to_object: [HashMap<String, BTreeMap<String, f64>>; 2],
    contradictions: Vec<Contradiction>,
    _observed_tokens: BTreeSet<String>,
}

impl ExactBoedAdapter {
    fn compute_belief(&self, session: &SessionBundle, ontology: &WorldOntology) -> FactoredBelief {
        let mut contradictions = Vec::new();
        type ActiveObs = (u64, String, String, Vec<String>, Vec<String>, bool);
        let mut active_obs: Vec<ActiveObs> = Vec::new();
        let mut observed_tokens = BTreeSet::new();

        for ev in &session.events {
            if let Some(PartnerFeedback::Corrected {
                replaces_event_id,
                corrected_action,
                corrected_object,
            }) = &ev.partner_feedback
            {
                contradictions.push(Contradiction {
                    event_id: ev.event_id,
                    prior_event_id: *replaces_event_id,
                    description: format!(
                        "Event {} superseded event {} with ({corrected_action}, {corrected_object})",
                        ev.event_id, replaces_event_id
                    ),
                    reopened_tokens: ev.signal.tokens().to_vec(),
                });
            }
            if ev.superseded_by.is_some() {
                continue;
            }
            if matches!(ev.partner_feedback, Some(PartnerFeedback::Rejected))
                || ev.world_context.task_succeeded == Some(false)
            {
                continue;
            }
            let toks = ev.signal.tokens();
            if toks.len() != 2 {
                continue;
            }
            observed_tokens.insert(toks[0].clone());
            observed_tokens.insert(toks[1].clone());

            let (c_acts, c_objs, is_correction) = match &ev.partner_feedback {
                Some(PartnerFeedback::Corrected {
                    corrected_action,
                    corrected_object,
                    ..
                }) => (
                    vec![corrected_action.clone()],
                    vec![corrected_object.clone()],
                    true,
                ),
                _ => {
                    if let Some((a, o)) = &ev.world_context.demonstrated_pair {
                        (vec![a.clone()], vec![o.clone()], false)
                    } else {
                        (
                            ev.world_context.candidate_actions.clone(),
                            ev.world_context.candidate_objects.clone(),
                            false,
                        )
                    }
                }
            };
            if !c_acts.is_empty() && !c_objs.is_empty() {
                active_obs.push((
                    ev.event_id,
                    toks[0].clone(),
                    toks[1].clone(),
                    c_acts,
                    c_objs,
                    is_correction,
                ));
            }
        }

        let eps = self.slip_epsilon.clamp(1e-6, 0.49);
        let mut log_order_ev = [0.0f64; 2];
        let mut action_to_tok: [HashMap<String, BTreeMap<String, f64>>; 2] = Default::default();
        let mut object_to_tok: [HashMap<String, BTreeMap<String, f64>>; 2] = Default::default();
        let mut tok_to_action: [HashMap<String, BTreeMap<String, f64>>; 2] = Default::default();
        let mut tok_to_object: [HashMap<String, BTreeMap<String, f64>>; 2] = Default::default();

        for ord_idx in 0..2 {
            // For AO: slot 0 = action, slot 1 = object. For OA: slot 0 = object, slot 1 = action.
            let mut act_tok_log: HashMap<String, BTreeMap<String, f64>> = HashMap::new();
            let mut obj_tok_log: HashMap<String, BTreeMap<String, f64>> = HashMap::new();

            // Initialize uniform log-priors over observed tokens + UNSEEN sentinel
            let mut tok_vocab: Vec<String> = observed_tokens.iter().cloned().collect();
            tok_vocab.push("__UNSEEN__".into());

            for a in &ontology.actions {
                let m = act_tok_log.entry(a.clone()).or_default();
                for t in &tok_vocab {
                    m.insert(t.clone(), 0.0);
                }
            }
            for o in &ontology.objects {
                let m = obj_tok_log.entry(o.clone()).or_default();
                for t in &tok_vocab {
                    m.insert(t.clone(), 0.0);
                }
            }

            // Evidence accumulation across active observations (Bayesian CSWL + order marginal likelihood)
            let mut order_ll = 0.0f64;
            // Track per-action and per-object consistent token sets to compute exact order evidence!
            let mut act_seen_toks: HashMap<String, Vec<String>> = HashMap::new();
            let mut obj_seen_toks: HashMap<String, Vec<String>> = HashMap::new();

            for (_, t0, t1, c_acts, c_objs, is_corr) in &active_obs {
                let (act_tok, obj_tok) = if ord_idx == 0 { (t0, t1) } else { (t1, t0) };
                let weight = if *is_corr { 2.0 } else { 1.0 };

                if c_acts.len() == 1 {
                    let a = &c_acts[0];
                    let prev = act_seen_toks.entry(a.clone()).or_default();
                    if !prev.is_empty() {
                        let matches_prev = prev.iter().any(|p| p == act_tok);
                        order_ll += if matches_prev {
                            (1.0 - eps).ln()
                        } else {
                            (eps / tok_vocab.len().max(2) as f64).ln()
                        };
                    }
                    prev.push(act_tok.clone());
                }
                if c_objs.len() == 1 {
                    let o = &c_objs[0];
                    let prev = obj_seen_toks.entry(o.clone()).or_default();
                    if !prev.is_empty() {
                        let matches_prev = prev.iter().any(|p| p == obj_tok);
                        order_ll += if matches_prev {
                            (1.0 - eps).ln()
                        } else {
                            (eps / tok_vocab.len().max(2) as f64).ln()
                        };
                    }
                    prev.push(obj_tok.clone());
                }

                // Update concept -> token log likelihoods under scene ambiguity (1/|Z(c)|)
                let act_scale = weight / c_acts.len() as f64;
                for a in c_acts {
                    if let Some(m) = act_tok_log.get_mut(a) {
                        for (t, ll) in m.iter_mut() {
                            if t == act_tok {
                                *ll += act_scale * (1.0 - eps).ln();
                            } else {
                                *ll += act_scale * (eps / tok_vocab.len().max(2) as f64).ln();
                            }
                        }
                    }
                }
                let obj_scale = weight / c_objs.len() as f64;
                for o in c_objs {
                    if let Some(m) = obj_tok_log.get_mut(o) {
                        for (t, ll) in m.iter_mut() {
                            if t == obj_tok {
                                *ll += obj_scale * (1.0 - eps).ln();
                            } else {
                                *ll += obj_scale * (eps / tok_vocab.len().max(2) as f64).ln();
                            }
                        }
                    }
                }
            }

            // Cross-slot mutual-exclusivity bonus for order discrimination:
            // If two distinct actions share the SAME token in slot_act under ord_idx, penalize!
            order_ll -= collision_penalty(&act_seen_toks, eps);
            order_ll -= collision_penalty(&obj_seen_toks, eps);
            log_order_ev[ord_idx] = order_ll;

            // Normalize forward distributions P(tok | concept)
            for (a, log_map) in &act_tok_log {
                action_to_tok[ord_idx].insert(a.clone(), softmax_map(log_map));
            }
            for (o, log_map) in &obj_tok_log {
                object_to_tok[ord_idx].insert(o.clone(), softmax_map(log_map));
            }

            // Compute exact Bayes-inverted P(concept | tok) with uniform prior over concepts
            for tok in &observed_tokens {
                let mut a_post = BTreeMap::new();
                for a in &ontology.actions {
                    let p_t_given_a = action_to_tok[ord_idx]
                        .get(a)
                        .and_then(|m| m.get(tok))
                        .copied()
                        .unwrap_or(1e-9);
                    a_post.insert(a.clone(), p_t_given_a);
                }
                normalize_prob_map(&mut a_post);
                tok_to_action[ord_idx].insert(tok.clone(), a_post);

                let mut o_post = BTreeMap::new();
                for o in &ontology.objects {
                    let p_t_given_o = object_to_tok[ord_idx]
                        .get(o)
                        .and_then(|m| m.get(tok))
                        .copied()
                        .unwrap_or(1e-9);
                    o_post.insert(o.clone(), p_t_given_o);
                }
                normalize_prob_map(&mut o_post);
                tok_to_object[ord_idx].insert(tok.clone(), o_post);
            }
        }

        // Softmax word-order posterior [P(AO), P(OA)]
        let max_ev = log_order_ev[0].max(log_order_ev[1]);
        let e0 = (log_order_ev[0] - max_ev).exp();
        let e1 = (log_order_ev[1] - max_ev).exp();
        let order_post = [e0 / (e0 + e1), e1 / (e0 + e1)];

        FactoredBelief {
            order_post,
            action_to_tok,
            object_to_tok,
            tok_to_action,
            tok_to_object,
            contradictions,
            _observed_tokens: observed_tokens,
        }
    }

    fn belief_entropy(belief: &FactoredBelief, ontology: &WorldOntology) -> f64 {
        let mut h = binary_entropy(belief.order_post[0]);
        for ord_idx in 0..2 {
            let w = belief.order_post[ord_idx];
            if w < 1e-9 {
                continue;
            }
            for a in &ontology.actions {
                if let Some(m) = belief.action_to_tok[ord_idx].get(a) {
                    h += w * map_entropy(m);
                }
            }
            for o in &ontology.objects {
                if let Some(m) = belief.object_to_tok[ord_idx].get(o) {
                    h += w * map_entropy(m);
                }
            }
        }
        h
    }
}

impl InferenceAdapter for ExactBoedAdapter {
    fn adapter_id(&self) -> &str {
        "rust-exact-boed-v1"
    }

    fn infer(&self, session: &SessionBundle, ontology: &WorldOntology) -> InferenceState {
        let belief = self.compute_belief(session, ontology);
        let mut hypotheses = Vec::new();
        let mut eq_classes = Vec::new();

        // Word-order hypotheses
        let ao_p = belief.order_post[0];
        let oa_p = belief.order_post[1];
        if (ao_p - oa_p).abs() < 1e-4 {
            eq_classes.push(EquivalenceClass {
                class_id: "word-order-tie".into(),
                competing_interpretations: vec!["Action-Object".into(), "Object-Action".into()],
                combined_posterior: 1.0,
                reason: AbstentionReason::SymmetricUnobservedFactors,
                distinguishing_experiment: self.propose_next_experiment(session, ontology),
            });
        }
        hypotheses.push(Hypothesis {
            id: "grammar:word_order:AO".into(),
            description: "Compositional order: Action then Object".into(),
            status: if ao_p >= self.commit_threshold {
                EpistemicStatus::SupportedNotUnique
            } else {
                EpistemicStatus::UnconfirmedModelGuess
            },
            posterior_prob: ao_p,
            log_likelihood: ao_p.max(1e-12).ln(),
            supporting_event_ids: session.events.iter().map(|e| e.event_id).collect(),
            counterexample_event_ids: vec![],
            depends_on: vec![],
        });
        hypotheses.push(Hypothesis {
            id: "grammar:word_order:OA".into(),
            description: "Compositional order: Object then Action".into(),
            status: if oa_p >= self.commit_threshold {
                EpistemicStatus::SupportedNotUnique
            } else {
                EpistemicStatus::UnconfirmedModelGuess
            },
            posterior_prob: oa_p,
            log_likelihood: oa_p.max(1e-12).ln(),
            supporting_event_ids: session.events.iter().map(|e| e.event_id).collect(),
            counterexample_event_ids: vec![],
            depends_on: vec![],
        });

        let dom_ord = if ao_p >= oa_p { 0 } else { 1 };
        for a in &ontology.actions {
            if let Some(m) = belief.action_to_tok[dom_ord].get(a) {
                if let Some((best_tok, &p)) = m
                    .iter()
                    .filter(|(k, _)| k.as_str() != "__UNSEEN__")
                    .max_by(|x, y| x.1.total_cmp(y.1))
                {
                    let status = if session
                        .commitments
                        .iter()
                        .any(|c| c.active && c.meaning == *a && c.signal_token == *best_tok)
                    {
                        EpistemicStatus::PartnerConfirmed
                    } else if belief
                        .contradictions
                        .iter()
                        .any(|c| c.reopened_tokens.contains(best_tok))
                    {
                        EpistemicStatus::Reopened
                    } else {
                        EpistemicStatus::UnconfirmedModelGuess
                    };
                    hypotheses.push(Hypothesis {
                        id: format!("lex:action:{a}"),
                        description: format!("action '{a}' <-> signal '{best_tok}'"),
                        status,
                        posterior_prob: p * belief.order_post[dom_ord],
                        log_likelihood: p.max(1e-12).ln(),
                        supporting_event_ids: vec![],
                        counterexample_event_ids: vec![],
                        depends_on: vec![format!(
                            "grammar:word_order:{}",
                            if dom_ord == 0 { "AO" } else { "OA" }
                        )],
                    });
                }
            }
        }

        let next_proposals = self
            .propose_next_experiment(session, ontology)
            .into_iter()
            .collect();

        InferenceState {
            adapter_id: self.adapter_id().into(),
            computed_at_event: session.events.last().map(|e| e.event_id).unwrap_or(0),
            hypotheses,
            equivalence_classes: eq_classes,
            contradictions: belief.contradictions,
            next_proposals,
        }
    }

    fn interpret_inbound(
        &self,
        session: &SessionBundle,
        ontology: &WorldOntology,
        signal_tokens: &[String],
    ) -> PredictionOutcome {
        if signal_tokens.len() != 2 {
            return PredictionOutcome::Abstain {
                equivalence_class: EquivalenceClass {
                    class_id: "arity-mismatch".into(),
                    competing_interpretations: vec!["unexpected token arity".into()],
                    combined_posterior: 0.0,
                    reason: AbstentionReason::InsufficientContrast,
                    distinguishing_experiment: None,
                },
            };
        }
        let belief = self.compute_belief(session, ontology);

        // Compute marginal predictive distribution P(action:object | t0, t1) across both word orders
        let mut pred_dist: BTreeMap<String, f64> = BTreeMap::new();
        for a in &ontology.actions {
            for o in &ontology.objects {
                let mut p_pair = 0.0;
                for ord_idx in 0..2 {
                    let (act_tok, obj_tok) = if ord_idx == 0 {
                        (&signal_tokens[0], &signal_tokens[1])
                    } else {
                        (&signal_tokens[1], &signal_tokens[0])
                    };
                    let pa = belief.tok_to_action[ord_idx]
                        .get(act_tok)
                        .and_then(|m| m.get(a))
                        .copied()
                        .unwrap_or(1.0 / ontology.actions.len().max(1) as f64);
                    let po = belief.tok_to_object[ord_idx]
                        .get(obj_tok)
                        .and_then(|m| m.get(o))
                        .copied()
                        .unwrap_or(1.0 / ontology.objects.len().max(1) as f64);
                    p_pair += belief.order_post[ord_idx] * pa * po;
                }
                pred_dist.insert(format!("{a}:{o}"), p_pair);
            }
        }
        normalize_prob_map(&mut pred_dist);
        decide_with_equivalence_gate(
            &pred_dist,
            self.commit_threshold,
            self.propose_next_experiment(session, ontology),
        )
    }

    fn compose_outbound(
        &self,
        session: &SessionBundle,
        ontology: &WorldOntology,
        action: &str,
        object: &str,
    ) -> PredictionOutcome {
        let belief = self.compute_belief(session, ontology);
        let mut pred_dist: BTreeMap<String, f64> = BTreeMap::new();

        for ord_idx in 0..2 {
            let w = belief.order_post[ord_idx];
            let Some(a_map) = belief.action_to_tok[ord_idx].get(action) else {
                continue;
            };
            let Some(o_map) = belief.object_to_tok[ord_idx].get(object) else {
                continue;
            };
            for (ta, &pa) in a_map {
                if ta == "__UNSEEN__" || pa < 1e-4 {
                    continue;
                }
                for (to, &po) in o_map {
                    if to == "__UNSEEN__" || po < 1e-4 {
                        continue;
                    }
                    let utt = if ord_idx == 0 {
                        format!("{ta} {to}")
                    } else {
                        format!("{to} {ta}")
                    };
                    *pred_dist.entry(utt).or_insert(0.0) += w * pa * po;
                }
            }
        }
        if pred_dist.is_empty() {
            return PredictionOutcome::Abstain {
                equivalence_class: EquivalenceClass {
                    class_id: "ungrounded-outbound".into(),
                    competing_interpretations: vec!["no grounded tokens yet".into()],
                    combined_posterior: 0.0,
                    reason: AbstentionReason::InsufficientContrast,
                    distinguishing_experiment: self.propose_next_experiment(session, ontology),
                },
            };
        }
        // Always preserve probability mass assigned to __UNSEEN__ so renormalization never inflates a sub-threshold candidate!
        let seen_mass: f64 = pred_dist.values().sum();
        if seen_mass < 1.0 - 1e-12 {
            pred_dist.insert("<unobserved-signal>".into(), (1.0 - seen_mass).max(0.0));
        }
        normalize_prob_map(&mut pred_dist);
        decide_with_equivalence_gate(
            &pred_dist,
            self.commit_threshold,
            self.propose_next_experiment(session, ontology),
        )
    }

    fn propose_next_experiment(
        &self,
        session: &SessionBundle,
        ontology: &WorldOntology,
    ) -> Option<ExperimentProposal> {
        self.propose_allowed(session, ontology, |_, _| true)
    }
}

impl ExactBoedAdapter {
    /// Apply eligibility before ranking, so a reserved question cannot bias selection.
    /// The score combines entropy, order contrast and novelty. It is a heuristic.
    pub(crate) fn propose_allowed(
        &self,
        session: &SessionBundle,
        ontology: &WorldOntology,
        eligible: impl Fn(&str, &str) -> bool,
    ) -> Option<ExperimentProposal> {
        let belief = self.compute_belief(session, ontology);
        let cur_h = Self::belief_entropy(&belief, ontology);
        let order_uncertain = binary_entropy(belief.order_post[0]) > 0.1;

        let mut seen_pairs: BTreeSet<(String, String)> = BTreeSet::new();
        let mut seen_actions: BTreeSet<String> = BTreeSet::new();
        let mut seen_objects: BTreeSet<String> = BTreeSet::new();

        for ev in &session.events {
            if ev.superseded_by.is_some()
                || matches!(ev.partner_feedback, Some(PartnerFeedback::Rejected))
                || ev.world_context.task_succeeded == Some(false)
            {
                continue;
            }
            if let Some((a, o)) = &ev.world_context.demonstrated_pair {
                seen_pairs.insert((a.clone(), o.clone()));
                seen_actions.insert(a.clone());
                seen_objects.insert(o.clone());
            }
        }

        let mut best: Option<ExperimentProposal> = None;

        for a in &ontology.actions {
            for o in &ontology.objects {
                if !eligible(a, o) || seen_pairs.contains(&(a.clone(), o.clone())) {
                    continue;
                }
                // Score the remaining questions.
                // 1) Action entropy reduction + Object entropy reduction
                let mut h_a = 0.0;
                let mut h_o = 0.0;
                for ord_idx in 0..2 {
                    let w = belief.order_post[ord_idx];
                    if let Some(m) = belief.action_to_tok[ord_idx].get(a) {
                        h_a += w * map_entropy(m);
                    }
                    if let Some(m) = belief.object_to_tok[ord_idx].get(o) {
                        h_o += w * map_entropy(m);
                    }
                }
                // 2) Order disambiguation gain: a minimal pair sharing ONE previously seen factor
                // (seen action + new object, OR new action + seen object) splits AO vs OA completely!
                let is_minimal_pair = seen_actions.contains(a) ^ seen_objects.contains(o);
                let order_gain = if order_uncertain && is_minimal_pair {
                    binary_entropy(belief.order_post[0]) * 2.5
                } else {
                    0.0
                };
                // Novelty gain for ungrounded concepts
                let novel_bonus = (if !seen_actions.contains(a) { 1.0 } else { 0.0 })
                    + (if !seen_objects.contains(o) { 1.0 } else { 0.0 });
                let eig = (h_a + h_o + order_gain + novel_bonus * 0.5).min(cur_h + 2.0);

                let rationale = if order_gain > 0.0 {
                    format!(
                        "Minimal-pair contrast ({a}, {o}): holds one known factor fixed while varying the other to separate Action-Object vs Object-Action order"
                    )
                } else {
                    "Explore an unfamiliar action or object while uncertainty remains.".into()
                };

                if best
                    .as_ref()
                    .is_none_or(|b| eig > b.expected_information_gain + 1e-9)
                {
                    best = Some(ExperimentProposal {
                        action: a.clone(),
                        object: o.clone(),
                        expected_information_gain: eig,
                        rationale,
                    });
                }
            }
        }
        best
    }
}

/// Formal Equivalence-Class Abstention Gate: NEVER arbitrarily breaks ties between indistinguishable hypotheses!
fn decide_with_equivalence_gate(
    dist: &BTreeMap<String, f64>,
    commit_threshold: f64,
    next_exp: Option<ExperimentProposal>,
) -> PredictionOutcome {
    let mut ranked: Vec<(&String, f64)> = dist.iter().map(|(k, &v)| (k, v)).collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));

    let Some((top_label, top_p)) = ranked.first().copied() else {
        return PredictionOutcome::Abstain {
            equivalence_class: EquivalenceClass {
                class_id: "empty".into(),
                competing_interpretations: vec![],
                combined_posterior: 0.0,
                reason: AbstentionReason::InsufficientContrast,
                distinguishing_experiment: next_exp,
            },
        };
    };

    // Collect all rival interpretations indistinguishable from top within numerical tolerance (1e-4)
    let tied: Vec<String> = ranked
        .iter()
        .filter(|(_, p)| (top_p - *p).abs() < 1e-4 && *p > 1e-6)
        .map(|(k, _)| (*k).clone())
        .collect();

    if tied.len() > 1 {
        let combined: f64 = ranked
            .iter()
            .filter(|(_, p)| (top_p - *p).abs() < 1e-4)
            .map(|(_, p)| *p)
            .sum();
        return PredictionOutcome::Abstain {
            equivalence_class: EquivalenceClass {
                class_id: format!("iso-tie-{}", tied.len()),
                competing_interpretations: tied,
                combined_posterior: combined,
                reason: AbstentionReason::SymmetricUnobservedFactors,
                distinguishing_experiment: next_exp,
            },
        };
    }

    if top_p < commit_threshold || top_label == "<unobserved-signal>" {
        let rivals: Vec<String> = ranked
            .iter()
            .take(3)
            .filter(|(_, p)| *p > 0.05)
            .map(|(k, p)| format!("{k} ({:.0}%)", p * 100.0))
            .collect();
        return PredictionOutcome::Abstain {
            equivalence_class: EquivalenceClass {
                class_id: "low-posterior".into(),
                competing_interpretations: rivals,
                combined_posterior: top_p,
                reason: AbstentionReason::BelowConfidenceThreshold,
                distinguishing_experiment: next_exp,
            },
        };
    }

    PredictionOutcome::Confident {
        prediction: top_label.clone(),
        posterior: top_p,
    }
}

fn collision_penalty(seen_by_concept: &HashMap<String, Vec<String>>, eps: f64) -> f64 {
    let mut tok_owners: HashMap<&str, BTreeSet<&str>> = HashMap::new();
    for (concept, toks) in seen_by_concept {
        for t in toks {
            tok_owners
                .entry(t.as_str())
                .or_default()
                .insert(concept.as_str());
        }
    }
    let mut penalty = 0.0;
    for owners in tok_owners.values() {
        if owners.len() > 1 {
            penalty += ((owners.len() - 1) as f64) * (1.0 / eps.max(1e-4)).ln();
        }
    }
    penalty
}

fn softmax_map(log_map: &BTreeMap<String, f64>) -> BTreeMap<String, f64> {
    let max_v = log_map.values().copied().fold(f64::NEG_INFINITY, f64::max);
    let mut out = BTreeMap::new();
    let mut sum = 0.0;
    for (k, &v) in log_map {
        let e = (v - max_v).exp();
        out.insert(k.clone(), e);
        sum += e;
    }
    if sum > 0.0 {
        for v in out.values_mut() {
            *v /= sum;
        }
    }
    out
}

fn normalize_prob_map(m: &mut BTreeMap<String, f64>) {
    let sum: f64 = m.values().sum();
    if sum > 0.0 {
        for v in m.values_mut() {
            *v /= sum;
        }
    }
}

fn binary_entropy(p: f64) -> f64 {
    let p = p.clamp(1e-12, 1.0 - 1e-12);
    -(p * p.ln() + (1.0 - p) * (1.0 - p).ln())
}

fn map_entropy(m: &BTreeMap<String, f64>) -> f64 {
    let mut h = 0.0;
    for &p in m.values() {
        if p > 1e-12 {
            h -= p * p.ln();
        }
    }
    h
}
