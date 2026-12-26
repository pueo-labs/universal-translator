pub mod bindings;
pub mod error;
pub mod glossary;
pub mod identify;
pub mod ids;
pub mod index;
pub mod ir;
pub use identify::{Identification, IdentificationStatus, identify_text};
pub mod lang_detect;
pub mod languages;
pub mod preset;
pub mod prompt;
pub mod qa;
pub mod receipt;
pub mod semantic_frame;

pub use error::{UtError, UtResult};
pub use glossary::{
    Glossary, GlossaryConcept, StyleProfile, TermMatchMode, TermMatchOutcome, TermStatus,
    TermVariant,
};
pub use ids::{
    CancelToken, ContentHash, JobId, csprng_hex, fill_os_random, reject_unsafe_raw_path,
    sanitize_terminal_text, sha256_bytes, sha256_file, sha256_reader, sha256_str,
    validate_lang_code,
};
pub use ir::{
    AutofitMode, ContainerRole, InlineTag, InlineTagKind, InlineToken, LayoutBoxSpec, Locator,
    Segment, SegmentIr, TagValidationError,
};
pub use lang_detect::{DetectedLanguage, detect_language};
pub use preset::{ProjectPreset, validate_formality};
pub use prompt::{FathEnvelope, PromptBuilder, PromptConfig, PromptMode, TranslationRequest};
pub use qa::{
    InvariantManifest, QaConfig, QaReport, check_segment_qa, check_typological_underspec,
    verify_polish_invariants,
};
pub use receipt::{
    CollisionPolicy, Coverage, ExitCode, InspectReport, ModelExecutionInfo, SCHEMA_VERSION,
    Severity, TranslationReceipt, Warning, WarningCode,
};
pub use semantic_frame::{
    Clusivity, Evidentiality, HonorificRegister, Modality, Participant, ParticipantRole, Polarity,
    RevisionOrder, SemanticFrame, ShiftDirection, TemporalAnchor, TemporalComparison,
    TemporalGraph, TemporalOrder, TemporalPhaseTag, TemporalRelation, TimeBoundKind,
    UnderSpecAlert, UnderSpecCode, analyze_underspecification, compare_temporal_frames,
    extract_semantic_frame, extract_temporal_graph,
};
