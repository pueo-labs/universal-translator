pub mod benchmark;
pub mod boed;
pub mod cognate;
pub mod compositional;
pub mod contrast;
pub mod decipher;
mod encounter;
pub mod heldout;
pub mod phase2;
pub mod robust;
pub mod rsa;
pub mod schema;
pub mod visual_script;
pub use encounter::{FirstContactSessionFile, load_fc_file};
pub use heldout::{
    CorrectionIsolationReport, CrossFoldSummary, DEFAULT_HELDOUT_BUDGET, DEFAULT_HELDOUT_FOLDS,
    DEFAULT_HELDOUT_SEEDS, FoldMetrics, HELDOUT_SCHEMA_VERSION, HeldoutBenchConfig,
    HeldoutBenchReport, HeldoutNegativeControls, HeldoutSplit, InventoryGeneralizationRow,
    MAX_HELDOUT_BUDGET, MAX_HELDOUT_FOLDS, MAX_HELDOUT_SEEDS, RotatedPolicyMetrics,
    RotatedSplitSummary, build_disjoint_teachable_folds, run_heldout_benchmark,
    sample_teachable_split, validate_split,
};
pub use phase2::{
    CATEGORY_OBSERVATION, CATEGORY_POSSIBLE_MEANING, CATEGORY_WE_AGREED, CanonicalForm, CountRule,
    DemonstrationOutcome, GlyphToneInvarianceCheck, HOtherAbstentionCheck, InterpretationStatus,
    MAX_PHASE2_DECLINES, MarkerBoundaryHypothesis, ObservationKind, PHASE2_SCHEMA_VERSION,
    PartnerInterpretation, PartnerSnapshot, Phase2Agreement, Phase2BenchReport, Phase2Observation,
    Phase2Workspace, PlainAgreement, PlainHypothesis, PlainObservation, RawPosteriorDiagnostics,
    RuleDemoProposal, RuleEvaluation, RuleOutcome, SaveReopenRetractionCheck, SceneState,
    SignalForm, SkipNonEvidenceCheck, TwoPartnerControlCheck, WorkbenchView, freq_to_semitone,
    run_phase2_benchmark, semitone_to_freq,
};
pub use robust::{
    DEFAULT_ROBUST_SEEDS, MAX_ROBUST_SEEDS, PolicyScore, ROBUST_SCHEMA_VERSION, RegimeSummary,
    RobustAbstainReason, RobustBenchReport, RobustConfig, RobustOutcome, RobustProposal,
    RobustSession, StressRegime, run_robust_benchmark,
};

pub use benchmark::{
    BenchmarkScorecard, ContaminationReport, PolicyKind, run_contamination_controls,
    run_synthetic_benchmark, synthesize_tone_tap_wav,
};
pub use boed::{
    ExactBoedAdapter, InferenceAdapter, LookupAdapter, PredictionOutcome, WorldOntology,
};
pub use cognate::{
    CognateDecipherConfig, CognateDecipherReport, CognateHypothesis, HARD_MAX_VOCAB,
    KnownCognateEntry, MannerOfArticulation, PhoneticAlignment, PhoneticContext, PhoneticFeatures,
    PlaceOfArticulation, SoundLaw, align_phonetic_words, align_with_sound_laws,
    discover_cognates_and_sound_laws, match_cognates_with_laws, phonetic_features,
    segment_distance, segmentize_word,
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
pub use visual_script::{
    GlyphBox, GlyphSpec, GlyphStroke, GrayImage, HorizontalReadingOrder, InkPolarity, LineMode,
    MAX_IMAGE_DIM, MAX_IMAGE_PIXELS, PgmFormat, RenderSheetConfig, RenderedGlyphTruth,
    RenderedSheet, ScriptClassEstimate, ScriptClassEstimator, ScriptDirection,
    VisualClusteringEval, VisualLine, VisualScriptConfig, VisualScriptReport, VisualWord,
    WordBoundaryEval, analyze_visual_script, default_glyph_inventory, evaluate_visual_clustering,
    evaluate_word_boundaries, render_glyph_sheet,
};
