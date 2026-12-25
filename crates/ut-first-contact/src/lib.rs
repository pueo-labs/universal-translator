pub mod benchmark;
pub mod boed;
pub mod compositional;
pub mod contrast;
pub mod decipher;
mod encounter;
pub mod rsa;
pub mod schema;
pub use encounter::{FirstContactSessionFile, load_fc_file};

pub use benchmark::{
    BenchmarkScorecard, ContaminationReport, PolicyKind, run_contamination_controls,
    run_synthetic_benchmark, synthesize_tone_tap_wav,
};
pub use boed::{
    ExactBoedAdapter, InferenceAdapter, LookupAdapter, PredictionOutcome, WorldOntology,
};
pub use compositional::{
    ActiveQueryProposal, CcgCategory, CcgCombinator, CcgDerivationNode, CompositionalBeliefState,
    CompositionalConfig, CompositionalGrammar, CompositionalLearner, CompositionalObservation,
    CompositionalOntology, CompositionalOutcome, ConceptKey, GrammarParticle, ModifierPosition,
    Polarity, PolarityPosition, Proposition, SlotRole, WordOrderTypology,
};
pub use decipher::{
    GraphAlignmentReport, GraphAnchor, OtAlignmentConfig, ScriptEntropyProfile, ScriptRegime,
    SignAlignment, SignGraph, align_sign_graphs, analyze_script_profile, log_sinkhorn,
};
pub use rsa::{
    PragmaticOutcome, RepairContext, RsaConfig, RsaEngine, RsaLexicon, RsaMeaning, RsaTurnResult,
    RsaUtterance,
};
pub use schema::{
    AbstentionReason, ConsentManifest, Contradiction, Direction, EpistemicStatus, EquivalenceClass,
    ExchangeEvent, ExperimentProposal, GroundedContext, Hypothesis, InferenceState,
    PartnerCommitment, PartnerFeedback, Provenance, SessionBundle, SignalAnchor,
};
