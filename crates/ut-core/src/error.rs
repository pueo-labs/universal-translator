use thiserror::Error;

use crate::receipt::ExitCode;

#[derive(Debug, Error)]
pub enum UtError {
    #[error("usage error: {0}")]
    Usage(String),

    #[error("model not installed: {0}")]
    ModelNotInstalled(String),

    #[error("unsupported or refused input ({code}): {message}")]
    UnsupportedInput { code: String, message: String },

    #[error("output collision: destination already exists at {0}")]
    OutputCollision(String),

    #[error(
        "output file locked by another process: {path} (staged copy preserved at {staged_path})"
    )]
    OutputFileLocked { path: String, staged_path: String },

    #[error("security policy refusal ({code}): {message}")]
    SecurityRefusal { code: String, message: String },

    #[error("quality gate tripped: {0}")]
    QaThresholdTripped(String),

    #[error("job cancelled")]
    Cancelled,

    #[error("worker error: {0}")]
    Worker(String),

    #[error("storage error: {0}")]
    Storage(String),

    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),

    #[error("serialization error: {0}")]
    Serialization(#[from] serde_json::Error),

    #[error("internal error: {0}")]
    Internal(String),
}

impl UtError {
    pub fn exit_code(&self) -> i32 {
        match self {
            Self::Usage(_) => ExitCode::USAGE,
            Self::ModelNotInstalled(_) => ExitCode::MODEL_MISSING,
            Self::UnsupportedInput { .. } | Self::SecurityRefusal { .. } => ExitCode::UNSUPPORTED,
            Self::OutputCollision(_) | Self::OutputFileLocked { .. } => {
                ExitCode::COLLISION_OR_LOCKED
            }
            Self::QaThresholdTripped(_) => ExitCode::QA_THRESHOLD,
            Self::Cancelled => ExitCode::CANCELLED,
            Self::Worker(_)
            | Self::Storage(_)
            | Self::Io(_)
            | Self::Serialization(_)
            | Self::Internal(_) => ExitCode::INTERNAL,
        }
    }
}

pub type UtResult<T> = Result<T, UtError>;
