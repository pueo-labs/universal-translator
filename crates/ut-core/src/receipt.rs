use serde::{Deserialize, Serialize};

use crate::ids::{ContentHash, JobId};
use crate::ir::Locator;

pub const SCHEMA_VERSION: u32 = 1;

pub struct ExitCode;

impl ExitCode {
    pub const OK: i32 = 0;
    pub const INTERNAL: i32 = 1;
    pub const USAGE: i32 = 2;
    pub const MODEL_MISSING: i32 = 3;
    pub const UNSUPPORTED: i32 = 4;
    pub const COLLISION_OR_LOCKED: i32 = 5;
    pub const QA_THRESHOLD: i32 = 6;
    pub const CANCELLED: i32 = 130;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CollisionPolicy {
    Fail,
    NextAvailable,
    Overwrite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Info,
    Warning,
    Blocking,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum WarningCode {
    OverflowRisk,
    UnmatchedPlaceholder,
    DegradedFormatting,
    ImageTextUnhandled,
    SmartArtSkipped,
    ChartSkipped,
    EquationProtected,
    ContentControlLocked,
    FallbackStale,
    ExternalRelationship,
    MacroDetected,
    DigitalSignature,
    TrackedChanges,
    WriteProtected,
    MasterLayoutSkipped,
    FormulaSkipped,
    SheetTabPreserved,
    FormulaInjectionRisk,
    NumberMismatch,
    CurrencyMutation,
    UnitMutation,
    DateMismatch,
    AmbiguousSlashDate,
    UrlOrCodeMismatch,
    PunctuationImbalance,
    GlossaryMissing,
    GlossaryForbidden,
    PolarityShift,
    BindingMismatch,
    LengthOutlier,
    UntranslatedLeakage,
    PromptInjectionSuspected,
    IllegalXmlCharsStripped,
    InaudibleSpan,
    LowAsrConfidence,
    ReadingSpeedExceeded,
    LineLengthExceeded,
    SpeakerOverlap,
    PolishInvariantBroken,
    StaleSegment,
    PdfFidelityTier,
    LowConfidenceLanguageDetection,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Warning {
    pub code: WarningCode,
    pub severity: Severity,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locator: Option<Locator>,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Coverage {
    pub total_segments: usize,
    pub translated: usize,
    pub reused_ice: usize,
    pub reused_tm: usize,
    pub unchanged: usize,
    pub skipped: usize,
    pub suspicious: usize,
    pub inaccessible: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelExecutionInfo {
    pub backend_id: String,
    pub model_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_sha256: Option<ContentHash>,
    pub execution_mode: String, // "local_offline" | "local_isolated_worker" | "deterministic_fake"
    pub network_egress: String, // "denied"
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InspectReport {
    pub schema_version: u32,
    pub source_path: String,
    pub source_sha256: ContentHash,
    pub format: String,
    pub supported: bool,
    pub translatable_segments: usize,
    pub parts_inspected: usize,
    pub skipped_parts: Vec<String>,
    pub blockers: Vec<Warning>,
    pub warnings: Vec<Warning>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationReceipt {
    pub schema_version: u32,
    pub job_id: JobId,
    pub status: String, // "completed" | "completed_with_warnings" | "partial" | "failed" | "cancelled"
    pub source_path: String,
    pub source_sha256: ContentHash,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_sha256: Option<ContentHash>,
    pub source_lang: String,
    pub target_lang: String,
    pub format: String,
    pub model: ModelExecutionInfo,
    pub coverage: Coverage,
    pub warnings: Vec<Warning>,
    pub elapsed_ms: u64,
}
