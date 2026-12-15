use serde::{Deserialize, Serialize};
use ut_core::{PromptConfig, TranslationRequest};

/// Newline-delimited JSON IPC messages sent over anonymous stdin/stdout pipes
/// (zero localhost TCP ports, zero firewall prompts, zero CSRF/DNS-rebinding surface).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum WorkerRequest {
    Ping,
    Translate {
        request: Box<TranslationRequest>,
        prompt_config: PromptConfig,
    },
    /// Explicit state flush between documents/projects so hybrid DeltaNet/KV caches never bleed across projects.
    FlushState,
    Shutdown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum WorkerResponse {
    Pong {
        backend_id: String,
        model_id: String,
        execution_mode: String,
    },
    Translated {
        output_wire: String,
        prompt_hash: String,
        elapsed_ms: u64,
    },
    Flushed,
    Error {
        code: String,
        message: String,
    },
}
