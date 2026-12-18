pub mod benchmark;
pub mod boed;
pub mod contrast;
mod encounter;
pub mod schema;
pub use encounter::{FirstContactSessionFile, load_fc_file};

pub use benchmark::{
    BenchmarkScorecard, ContaminationReport, PolicyKind, run_contamination_controls,
    run_synthetic_benchmark, synthesize_tone_tap_wav,
};
pub use boed::{
    ExactBoedAdapter, InferenceAdapter, LookupAdapter, PredictionOutcome, WorldOntology,
};
pub use schema::{
    AbstentionReason, ConsentManifest, Contradiction, Direction, EpistemicStatus, EquivalenceClass,
    ExchangeEvent, ExperimentProposal, GroundedContext, Hypothesis, InferenceState,
    PartnerCommitment, PartnerFeedback, Provenance, SessionBundle, SignalAnchor,
};
