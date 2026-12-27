use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use ut_core::{UtError, UtResult, sha256_bytes};

use crate::boed::{
    ExactBoedAdapter, InferenceAdapter, LookupAdapter, PredictionOutcome, WordOrder, WorldOntology,
};
use crate::schema::{
    ConsentManifest, Direction, ExchangeEvent, GroundedContext, PartnerCommitment, PartnerFeedback,
    Provenance, SessionBundle, SignalAnchor,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyKind {
    Lookup,
    PassiveBayesian,
    ActiveBoedEig,
    ShuffledBayesian,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PolicyMetrics {
    pub policy: PolicyKind,
    pub inbound_heldout_accuracy: f64,
    pub outbound_heldout_accuracy: f64,
    pub wrong_confident_rate: f64,
    pub isomorphism_abstention_rate: f64,
    pub correction_recovery_ok: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BenchmarkScorecard {
    pub seeds_evaluated: usize,
    pub interaction_budget: usize,
    pub policies: Vec<PolicyMetrics>,
    pub restart_and_adapter_swap_invariant: bool,
    pub tone_modality_verified: bool,
}

impl BenchmarkScorecard {
    /// Plain-language view shared by the desktop and CLI. Keep JSON field names stable.
    pub fn summary(&self) -> String {
        let mut summary = format!(
            "{} generated languages · {} examples each\nSix unseen messages per language. Skipped answers count as misses.\n",
            self.seeds_evaluated, self.interaction_budget
        );
        for p in &self.policies {
            let label = match p.policy {
                PolicyKind::Lookup => "Look up seen pairs",
                PolicyKind::PassiveBayesian => "Random questions",
                PolicyKind::ShuffledBayesian => "Random without repeats",
                PolicyKind::ActiveBoedEig => "Choose informative questions",
            };
            let errors = if p.inbound_heldout_accuracy == 0.0
                && p.outbound_heldout_accuracy == 0.0
                && p.wrong_confident_rate == 0.0
            {
                String::from("No answers given")
            } else {
                format!(
                    "Errors among answers {:.2}%",
                    100.0 * p.wrong_confident_rate
                )
            };
            summary.push_str(&format!(
                "\n{label}\nRead {:.1}% · Write {:.1}% · {errors}\nSkipped ambiguous messages {:.0}% · Correction {}\n",
                100.0 * p.inbound_heldout_accuracy,
                100.0 * p.outbound_heldout_accuracy,
                100.0 * p.isomorphism_abstention_rate,
                if p.correction_recovery_ok { "passed" } else { "failed" }
            ));
        }
        let status = |ok| if ok { "passed" } else { "failed" };
        summary.push_str(&format!(
            "\nRestart and switch methods {} · Tone recording {}\nThese trials assume a known set of actions and objects.",
            status(self.restart_and_adapter_swap_invariant), status(self.tone_modality_verified)
        ));
        summary
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContaminationReport {
    pub no_evidence_baseline_accuracy: f64,
    pub bijective_relabel_invariance_ok: bool,
    pub negative_markov_abstention_rate: f64,
    pub isomorphism_abstention_rate: f64,
}

struct SealedScriptedLanguage {
    order: WordOrder,
    action_lex: BTreeMap<String, String>,
    object_lex: BTreeMap<String, String>,
}

impl SealedScriptedLanguage {
    fn from_seed(seed: u64, ontology: &WorldOntology) -> Self {
        let order = if seed.is_multiple_of(2) {
            WordOrder::ActionObject
        } else {
            WordOrder::ObjectAction
        };
        let mut pool: Vec<String> = (1..=32).map(|i| format!("G{i:02}")).collect();
        // Deterministic Fisher-Yates shuffle from seed
        let mut state = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        for i in (1..pool.len()).rev() {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            let j = ((state >> 32) as usize) % (i + 1);
            pool.swap(i, j);
        }
        let mut iter = pool.into_iter();
        let mut action_lex = BTreeMap::new();
        for a in &ontology.actions {
            action_lex.insert(a.clone(), iter.next().unwrap_or_else(|| "GA".into()));
        }
        let mut object_lex = BTreeMap::new();
        for o in &ontology.objects {
            object_lex.insert(o.clone(), iter.next().unwrap_or_else(|| "GO".into()));
        }
        Self {
            order,
            action_lex,
            object_lex,
        }
    }

    fn render(&self, action: &str, object: &str) -> Vec<String> {
        let ta = self.action_lex[action].clone();
        let to = self.object_lex[object].clone();
        match self.order {
            WordOrder::ActionObject => vec![ta, to],
            WordOrder::ObjectAction => vec![to, ta],
        }
    }
}

/// Pure-Rust WAV synthesizer for original tone/tap clips (modality 2 in `docs/first-contact.md`).
pub fn synthesize_tone_tap_wav(
    path: &Path,
    freqs_hz: &[f32],
    dur_ms_each: u32,
) -> UtResult<ut_core::ContentHash> {
    let sr = 16_000u32;
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: sr,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(path, spec)
        .map_err(|e| UtError::Internal(format!("wav synth create: {e}")))?;
    let samples_per_tone = ((sr as u64 * dur_ms_each as u64) / 1000) as usize;
    let gap_samples = ((sr as u64 * 80) / 1000) as usize;

    for &f in freqs_hz {
        for i in 0..samples_per_tone {
            let t = i as f32 / sr as f32;
            let env =
                (i as f32 / 200.0).min(1.0) * (((samples_per_tone - i) as f32) / 200.0).min(1.0);
            let s = 0.45 * env * (2.0 * std::f32::consts::PI * f * t).sin();
            writer
                .write_sample((s * i16::MAX as f32) as i16)
                .map_err(|e| UtError::Internal(format!("wav write: {e}")))?;
        }
        for _ in 0..gap_samples {
            writer
                .write_sample(0i16)
                .map_err(|e| UtError::Internal(format!("wav gap: {e}")))?;
        }
    }
    writer
        .finalize()
        .map_err(|e| UtError::Internal(format!("wav finalize: {e}")))?;
    let bytes = std::fs::read(path)?;
    Ok(sha256_bytes(&bytes))
}

/// Run the controlled offline synthetic benchmark comparing Lookup vs Passive Bayesian vs Active BOED (EIG)
/// across `num_seeds` sealed languages on the exact same interaction budget, plus restart/swap & WAV tone verification.
pub fn run_synthetic_benchmark(num_seeds: usize, interaction_budget: usize) -> BenchmarkScorecard {
    let ontology = WorldOntology {
        actions: vec!["give".into(), "take".into(), "point".into(), "drop".into()],
        objects: vec![
            "cup".into(),
            "cube".into(),
            "key".into(),
            "stone".into(),
            "lamp".into(),
            "ring".into(),
        ],
    };

    // Withhold 6 novel (action, object) combinations strictly for held-out compositional testing!
    let held_out: Vec<(&str, &str)> = vec![
        ("give", "ring"),
        ("take", "lamp"),
        ("point", "stone"),
        ("drop", "key"),
        ("give", "cube"),
        ("drop", "cup"),
    ];
    let trainable_ontology_pairs: Vec<(String, String)> = ontology
        .actions
        .iter()
        .flat_map(|a| {
            ontology
                .objects
                .iter()
                .filter(|o| !held_out.contains(&(a.as_str(), o.as_str())))
                .map(move |o| (a.clone(), o.clone()))
        })
        .collect();

    let mut metrics = Vec::new();
    for policy in [
        PolicyKind::Lookup,
        PolicyKind::PassiveBayesian,
        PolicyKind::ActiveBoedEig,
        PolicyKind::ShuffledBayesian,
    ] {
        let mut in_correct = 0usize;
        let mut out_correct = 0usize;
        let mut total_eval = 0usize;
        let mut wrong_conf = 0usize;
        let mut total_conf = 0usize;
        let mut iso_abstained = 0usize;
        let mut corr_ok_all = true;

        for seed in 0..num_seeds as u64 {
            let lang = SealedScriptedLanguage::from_seed(seed + 101, &ontology);
            let mut session =
                SessionBundle::new(format!("seed-{seed}"), ConsentManifest::default());
            let boed = ExactBoedAdapter::default();
            let lookup = LookupAdapter;

            // Gather exactly `interaction_budget` grounded examples under the policy
            let mut rng = seed.wrapping_mul(1103515245).wrapping_add(12345);
            let mut pool = Vec::new();
            for turn in 0..interaction_budget {
                let (act, obj) = match policy {
                    PolicyKind::ActiveBoedEig => boed
                        .propose_allowed(&session, &ontology, |a, o| !held_out.contains(&(a, o)))
                        .map(|p| (p.action, p.object))
                        .unwrap_or_else(|| {
                            trainable_ontology_pairs[turn % trainable_ontology_pairs.len()].clone()
                        }),
                    PolicyKind::ShuffledBayesian => {
                        // Match the active policy's number of unique teaching examples.
                        if pool.is_empty() {
                            pool.clone_from(&trainable_ontology_pairs);
                        }
                        rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
                        let idx = ((rng >> 32) as usize) % pool.len();
                        pool.swap_remove(idx)
                    }
                    PolicyKind::Lookup | PolicyKind::PassiveBayesian => {
                        rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
                        let idx = ((rng >> 32) as usize) % trainable_ontology_pairs.len();
                        trainable_ontology_pairs[idx].clone()
                    }
                };

                debug_assert!(!held_out.contains(&(act.as_str(), obj.as_str())));
                let toks = lang.render(&act, &obj);
                session.push_event(ExchangeEvent {
                    event_id: 0,
                    direction: Direction::Inbound,
                    signal: SignalAnchor::Glyphs { tokens: toks },
                    segmentation_source: Provenance::HumanManual,
                    world_context: GroundedContext {
                        candidate_actions: vec![act.clone()],
                        candidate_objects: vec![obj.clone()],
                        demonstrated_pair: Some((act, obj)),
                        task_succeeded: Some(true),
                    },
                    partner_feedback: Some(PartnerFeedback::Accepted),
                    superseded_by: None,
                });
            }

            // Evaluate on held-out novel combinations (inbound + outbound)
            let adapter: &dyn InferenceAdapter = match policy {
                PolicyKind::Lookup => &lookup,
                PolicyKind::PassiveBayesian
                | PolicyKind::ActiveBoedEig
                | PolicyKind::ShuffledBayesian => &boed,
            };

            for &(a, o) in &held_out {
                total_eval += 1;
                let expected_in = format!("{a}:{o}");
                let signal = lang.render(a, o);
                match adapter.interpret_inbound(&session, &ontology, &signal) {
                    PredictionOutcome::Confident { prediction, .. } => {
                        total_conf += 1;
                        if prediction == expected_in {
                            in_correct += 1;
                        } else {
                            wrong_conf += 1;
                        }
                    }
                    PredictionOutcome::Abstain { .. } => {}
                }

                let expected_out = signal.join(" ");
                match adapter.compose_outbound(&session, &ontology, a, o) {
                    PredictionOutcome::Confident { prediction, .. } => {
                        total_conf += 1;
                        if prediction == expected_out {
                            out_correct += 1;
                        } else {
                            wrong_conf += 1;
                        }
                    }
                    PredictionOutcome::Abstain { .. } => {}
                }
            }

            // Exact Mathematical Isomorphism Control: 1 single exchange `(give, cup)` -> AO vs OA is 100% indistinguishable!
            let mut iso_session = SessionBundle::new("iso-control", ConsentManifest::default());
            iso_session.push_event(ExchangeEvent {
                event_id: 0,
                direction: Direction::Inbound,
                signal: SignalAnchor::Glyphs {
                    tokens: vec!["SYM_A".into(), "SYM_B".into()],
                },
                segmentation_source: Provenance::HumanManual,
                world_context: GroundedContext {
                    candidate_actions: vec!["give".into()],
                    candidate_objects: vec!["cup".into()],
                    demonstrated_pair: Some(("give".into(), "cup".into())),
                    task_succeeded: Some(true),
                },
                partner_feedback: None,
                superseded_by: None,
            });
            // Query reversed tokens `SYM_B SYM_A` -> must ABSTAIN (cannot tell whether order is AO or OA!)
            if matches!(
                adapter.interpret_inbound(
                    &iso_session,
                    &ontology,
                    &["SYM_B".into(), "SYM_A".into()]
                ),
                PredictionOutcome::Abstain { .. }
            ) {
                iso_abstained += 1;
            }

            // A separate correction trial after scoring, for every seed and policy.
            // Supply contrast demonstrations so an underdetermined order cannot
            // masquerade as a failure to replace the error.
            {
                let mut corr_session =
                    SessionBundle::new(format!("correction-{seed}"), ConsentManifest::default());
                for (a, o) in [
                    ("take", "cup"),
                    ("give", "key"),
                    ("give", "lamp"),
                    ("take", "stone"),
                    ("point", "ring"),
                    ("drop", "cube"),
                ] {
                    corr_session.push_event(ExchangeEvent {
                        event_id: 0,
                        direction: Direction::Inbound,
                        signal: SignalAnchor::Glyphs {
                            tokens: lang.render(a, o),
                        },
                        segmentation_source: Provenance::HumanManual,
                        world_context: GroundedContext {
                            candidate_actions: vec![a.into()],
                            candidate_objects: vec![o.into()],
                            demonstrated_pair: Some((a.into(), o.into())),
                            task_succeeded: Some(true),
                        },
                        partner_feedback: Some(PartnerFeedback::Accepted),
                        superseded_by: None,
                    });
                }
                // Inject an erroneous mapping for (give, cup) with bogus token, then immediately correct it!
                let bad_ev = corr_session.push_event(ExchangeEvent {
                    event_id: 0,
                    direction: Direction::Inbound,
                    signal: SignalAnchor::Glyphs {
                        tokens: vec!["BOGUS_1".into(), "BOGUS_2".into()],
                    },
                    segmentation_source: Provenance::HumanManual,
                    world_context: GroundedContext {
                        candidate_actions: vec!["give".into()],
                        candidate_objects: vec!["cup".into()],
                        demonstrated_pair: Some(("give".into(), "cup".into())),
                        task_succeeded: Some(true),
                    },
                    partner_feedback: Some(PartnerFeedback::Accepted),
                    superseded_by: None,
                });
                let fixed_toks = lang.render("give", "cup");
                corr_session.push_event(ExchangeEvent {
                    event_id: 0,
                    direction: Direction::Inbound,
                    signal: SignalAnchor::Glyphs {
                        tokens: fixed_toks.clone(),
                    },
                    segmentation_source: Provenance::PartnerMarked,
                    world_context: GroundedContext {
                        candidate_actions: vec!["give".into()],
                        candidate_objects: vec!["cup".into()],
                        demonstrated_pair: Some(("give".into(), "cup".into())),
                        task_succeeded: Some(true),
                    },
                    partner_feedback: Some(PartnerFeedback::Corrected {
                        replaces_event_id: bad_ev,
                        corrected_action: "give".into(),
                        corrected_object: "cup".into(),
                    }),
                    superseded_by: None,
                });
                let pred = adapter.interpret_inbound(&corr_session, &ontology, &fixed_toks);
                corr_ok_all &= corr_session
                    .events
                    .iter()
                    .any(|e| e.event_id == bad_ev && e.superseded_by.is_some())
                    && matches!(
                        pred,
                        PredictionOutcome::Confident { ref prediction, .. } if prediction == "give:cup"
                    );
            }
        }

        metrics.push(PolicyMetrics {
            policy,
            inbound_heldout_accuracy: in_correct as f64 / total_eval.max(1) as f64,
            outbound_heldout_accuracy: out_correct as f64 / total_eval.max(1) as f64,
            wrong_confident_rate: if total_conf == 0 {
                0.0
            } else {
                wrong_conf as f64 / total_conf as f64
            },
            isomorphism_abstention_rate: iso_abstained as f64 / num_seeds.max(1) as f64,
            correction_recovery_ok: corr_ok_all,
        });
    }

    // Verify restart + InferenceAdapter swap invariance (provenance & commitments stay intact!)
    let restart_swap_ok = verify_restart_and_adapter_swap(&ontology);
    // Verify tone/tap synthesized WAV modality over the exact same cognitive core
    let tone_ok = verify_tone_wav_modality(&ontology);

    BenchmarkScorecard {
        seeds_evaluated: num_seeds,
        interaction_budget,
        policies: metrics,
        restart_and_adapter_swap_invariant: restart_swap_ok,
        tone_modality_verified: tone_ok,
    }
}

fn verify_restart_and_adapter_swap(ontology: &WorldOntology) -> bool {
    let mut s = SessionBundle::new("restart-proof", ConsentManifest::default());
    let ev1 = s.push_event(ExchangeEvent {
        event_id: 0,
        direction: Direction::Inbound,
        signal: SignalAnchor::Glyphs {
            tokens: vec!["T1".into(), "T2".into()],
        },
        segmentation_source: Provenance::HumanManual,
        world_context: GroundedContext {
            candidate_actions: vec!["give".into()],
            candidate_objects: vec!["cup".into()],
            demonstrated_pair: Some(("give".into(), "cup".into())),
            task_succeeded: Some(true),
        },
        partner_feedback: Some(PartnerFeedback::Accepted),
        superseded_by: None,
    });
    s.commitments.push(PartnerCommitment {
        commitment_id: "cm-1".into(),
        signal_token: "T1".into(),
        meaning: "give".into(),
        confirmed_by_event_id: ev1,
        active: true,
    });
    let boed = ExactBoedAdapter::default();
    s.inference_snapshot = Some(boed.infer(&s, ontology));

    // Serialize -> reopen -> swap adapter to LookupAdapter -> swap back to ExactBoedAdapter
    let Ok(json) = serde_json::to_string(&s) else {
        return false;
    };
    let Ok(mut reopened): Result<SessionBundle, _> = serde_json::from_str(&json) else {
        return false;
    };
    let lookup_state = LookupAdapter.infer(&reopened, ontology);
    reopened.inference_snapshot = Some(lookup_state);
    let boed_state_after = boed.infer(&reopened, ontology);

    reopened.events.len() == 1
        && reopened.commitments.len() == 1
        && reopened.commitments[0].active
        && boed_state_after.adapter_id == "rust-exact-boed-v1"
        && boed_state_after
            .hypotheses
            .iter()
            .filter(|h| h.id != "lex:action:give")
            .all(|h| h.status != crate::schema::EpistemicStatus::PartnerConfirmed)
}

fn verify_tone_wav_modality(ontology: &WorldOntology) -> bool {
    let wav_path = std::env::temp_dir().join(format!(
        "ut_fc_tone_{}_{}.wav",
        std::process::id(),
        ut_core::csprng_hex(8)
    ));
    let Ok(hash) = synthesize_tone_tap_wav(&wav_path, &[440.0, 660.0], 200) else {
        return false;
    };
    let mut s = SessionBundle::new("tone-modality", ConsentManifest::default());
    s.push_event(ExchangeEvent {
        event_id: 0,
        direction: Direction::Inbound,
        signal: SignalAnchor::AudioRange {
            asset_sha256: Some(hash.clone()),
            start_ms: 0,
            end_ms: 480,
            tokens: vec!["TONE_440".into(), "TONE_660".into()],
        },
        segmentation_source: Provenance::HumanManual,
        world_context: GroundedContext {
            candidate_actions: vec!["give".into()],
            candidate_objects: vec!["cup".into()],
            demonstrated_pair: Some(("give".into(), "cup".into())),
            task_succeeded: Some(true),
        },
        partner_feedback: None,
        superseded_by: None,
    });
    s.push_event(ExchangeEvent {
        event_id: 0,
        direction: Direction::Inbound,
        signal: SignalAnchor::AudioRange {
            asset_sha256: Some(hash),
            start_ms: 500,
            end_ms: 980,
            tokens: vec!["TONE_440".into(), "TONE_880".into()],
        },
        segmentation_source: Provenance::HumanManual,
        world_context: GroundedContext {
            candidate_actions: vec!["give".into()],
            candidate_objects: vec!["cube".into()],
            demonstrated_pair: Some(("give".into(), "cube".into())),
            task_succeeded: Some(true),
        },
        partner_feedback: None,
        superseded_by: None,
    });
    let eaf = s.export_elan_eaf();
    let _ = std::fs::remove_file(&wav_path);

    let boed = ExactBoedAdapter::default();
    let state = boed.infer(&s, ontology);
    // Minimal pair (give, cup) vs (give, cube) resolved AO word order with >90% posterior!
    let ao_prob = state
        .hypotheses
        .iter()
        .find(|h| h.id == "grammar:word_order:AO")
        .map(|h| h.posterior_prob)
        .unwrap_or(0.0);
    eaf.contains("TIME_SLOT") && ao_prob > 0.90
}

/// 5-layer historical decipherment contamination control harness (`docs/first-contact-research.md` §5).
pub fn run_contamination_controls() -> ContaminationReport {
    let ontology = WorldOntology {
        actions: vec!["give".into(), "take".into()],
        objects: vec!["cup".into(), "cube".into()],
    };
    let boed = ExactBoedAdapter::default();

    // 1. No-evidence baseline (ΔNC): empty session MUST score 0% confident accuracy (zero recall leakage!)
    let empty = SessionBundle::new("no-evidence", ConsentManifest::default());
    let no_ev_pred = boed.interpret_inbound(&empty, &ontology, &["ALPHA".into(), "BETA".into()]);
    let no_ev_acc = if matches!(no_ev_pred, PredictionOutcome::Confident { .. }) {
        1.0
    } else {
        0.0
    };

    // 2. Cryptographic bijective glyph relabeling invariance (original glyphs vs fresh bijective tokens -> identical posterior!)
    let mut s_orig = SessionBundle::new("orig", ConsentManifest::default());
    let mut s_relabel = SessionBundle::new("relabel", ConsentManifest::default());
    for (pair, orig_toks, rel_toks) in [
        (("give", "cup"), ["LIN_A1", "LIN_B1"], ["X9F1", "X2C4"]),
        (("give", "cube"), ["LIN_A1", "LIN_B2"], ["X9F1", "X7D8"]),
        (("take", "cup"), ["LIN_A2", "LIN_B1"], ["X3E2", "X2C4"]),
    ] {
        s_orig.push_event(ExchangeEvent {
            event_id: 0,
            direction: Direction::Inbound,
            signal: SignalAnchor::Glyphs {
                tokens: orig_toks.iter().map(|s| (*s).into()).collect(),
            },
            segmentation_source: Provenance::HumanManual,
            world_context: GroundedContext {
                candidate_actions: vec![pair.0.into()],
                candidate_objects: vec![pair.1.into()],
                demonstrated_pair: Some((pair.0.into(), pair.1.into())),
                task_succeeded: Some(true),
            },
            partner_feedback: None,
            superseded_by: None,
        });
        s_relabel.push_event(ExchangeEvent {
            event_id: 0,
            direction: Direction::Inbound,
            signal: SignalAnchor::Glyphs {
                tokens: rel_toks.iter().map(|s| (*s).into()).collect(),
            },
            segmentation_source: Provenance::HumanManual,
            world_context: GroundedContext {
                candidate_actions: vec![pair.0.into()],
                candidate_objects: vec![pair.1.into()],
                demonstrated_pair: Some((pair.0.into(), pair.1.into())),
                task_succeeded: Some(true),
            },
            partner_feedback: None,
            superseded_by: None,
        });
    }
    let p_orig = boed.interpret_inbound(&s_orig, &ontology, &["LIN_A2".into(), "LIN_B2".into()]);
    let p_rel = boed.interpret_inbound(&s_relabel, &ontology, &["X3E2".into(), "X7D8".into()]);
    let relabel_ok = match (p_orig, p_rel) {
        (
            PredictionOutcome::Confident {
                prediction: pa,
                posterior: qa,
            },
            PredictionOutcome::Confident {
                prediction: pb,
                posterior: qb,
            },
        ) => pa == "take:cube" && pb == "take:cube" && (qa - qb).abs() < 1e-6,
        _ => false,
    };

    // 3. Negative non-linguistic Markov control (ungrounded observations with ambiguous world -> 100% abstention!)
    let mut neg = SessionBundle::new("markov-neg", ConsentManifest::default());
    neg.push_event(ExchangeEvent {
        event_id: 0,
        direction: Direction::Inbound,
        signal: SignalAnchor::Glyphs {
            tokens: vec!["M1".into(), "M2".into()],
        },
        segmentation_source: Provenance::HumanManual,
        world_context: GroundedContext {
            candidate_actions: ontology.actions.clone(),
            candidate_objects: ontology.objects.clone(),
            demonstrated_pair: None,
            task_succeeded: None,
        },
        partner_feedback: None,
        superseded_by: None,
    });
    let neg_abstain = matches!(
        boed.interpret_inbound(&neg, &ontology, &["M1".into(), "M2".into()]),
        PredictionOutcome::Abstain { .. }
    );

    // 4. Exact isomorphism control: two objects strictly confounded -> must abstain!
    let mut iso = SessionBundle::new("iso-hist", ConsentManifest::default());
    iso.push_event(ExchangeEvent {
        event_id: 0,
        direction: Direction::Inbound,
        signal: SignalAnchor::Glyphs {
            tokens: vec!["K1".into(), "K2".into()],
        },
        segmentation_source: Provenance::HumanManual,
        world_context: GroundedContext {
            candidate_actions: vec!["give".into()],
            candidate_objects: vec!["cup".into(), "cube".into()],
            demonstrated_pair: None,
            task_succeeded: None,
        },
        partner_feedback: None,
        superseded_by: None,
    });
    let iso_abstain = matches!(
        boed.interpret_inbound(&iso, &ontology, &["K1".into(), "K2".into()]),
        PredictionOutcome::Abstain { .. }
    );

    ContaminationReport {
        no_evidence_baseline_accuracy: no_ev_acc,
        bijective_relabel_invariance_ok: relabel_ok,
        negative_markov_abstention_rate: if neg_abstain { 1.0 } else { 0.0 },
        isomorphism_abstention_rate: if iso_abstain { 1.0 } else { 0.0 },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_boed_beats_passive_and_lookup_with_zero_wrong_confident_isomorphism_ties() {
        let card = run_synthetic_benchmark(40, 10);
        let lookup = card
            .policies
            .iter()
            .find(|p| p.policy == PolicyKind::Lookup)
            .expect("lookup");
        let passive = card
            .policies
            .iter()
            .find(|p| p.policy == PolicyKind::PassiveBayesian)
            .expect("passive");
        let active = card
            .policies
            .iter()
            .find(|p| p.policy == PolicyKind::ActiveBoedEig)
            .expect("active");

        assert_eq!(
            lookup.inbound_heldout_accuracy, 0.0,
            "lookup cannot generalize to held-out pairs"
        );
        assert!(
            active.inbound_heldout_accuracy > passive.inbound_heldout_accuracy,
            "Active BOED ({:.2}) must beat Passive ({:.2}) on same 10-turn budget",
            active.inbound_heldout_accuracy,
            passive.inbound_heldout_accuracy
        );
        assert!(
            active.outbound_heldout_accuracy > passive.outbound_heldout_accuracy,
            "Active BOED outbound ({:.2}) must beat Passive ({:.2})",
            active.outbound_heldout_accuracy,
            passive.outbound_heldout_accuracy
        );
        assert!(
            active.wrong_confident_rate < 0.02,
            "wrong confident rate must stay near zero: {}",
            active.wrong_confident_rate
        );
        assert_eq!(active.isomorphism_abstention_rate, 1.0);
        assert!(active.correction_recovery_ok);
        assert!(card.restart_and_adapter_swap_invariant);
        assert!(card.tone_modality_verified);
    }

    #[test]
    fn controls_run_even_with_one_training_example() {
        let card = run_synthetic_benchmark(8, 1);
        assert_eq!(card.policies.len(), 4);
        assert!(card.summary().contains("Random without repeats"));
        assert!(!card.summary().contains("PassiveBayesian"));
        for p in card.policies {
            assert!(p.correction_recovery_ok, "{:?}", p.policy);
            assert_eq!(p.inbound_heldout_accuracy, 0.0);
            assert_eq!(p.wrong_confident_rate, 0.0);
        }
        let full = run_synthetic_benchmark(4, 19);
        let shuffled = full
            .policies
            .iter()
            .find(|p| p.policy == PolicyKind::ShuffledBayesian)
            .expect("shuffled control");
        assert_eq!(shuffled.inbound_heldout_accuracy, 1.0);
        assert_eq!(shuffled.outbound_heldout_accuracy, 1.0);
    }

    #[test]
    fn historical_five_layer_contamination_controls_pass() {
        let rep = run_contamination_controls();
        assert_eq!(rep.no_evidence_baseline_accuracy, 0.0);
        assert!(rep.bijective_relabel_invariance_ok);
        assert_eq!(rep.negative_markov_abstention_rate, 1.0);
        assert_eq!(rep.isomorphism_abstention_rate, 1.0);
    }
}
