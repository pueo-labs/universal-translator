use serde::{Deserialize, Serialize};
use ut_core::{PromptConfig, TranslationRequest};

/// Newline-delimited JSON IPC messages sent over anonymous stdin/stdout pipes
/// (zero localhost TCP ports, zero firewall prompts, zero CSRF/DNS-rebinding surface).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum WorkerRequest {
    Ping,
    Assist(Box<AssistantRequest>),
    Image {
        png: String,
        from: String,
        to: String,
    },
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
    Answer(AssistantReply),
    Error {
        code: String,
        message: String,
    },
}

/// The model receives only this snapshot. No path, credentials or tool permissions.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    Joke,
    Tutor,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssistantRequest {
    pub purpose: Purpose,
    pub source: String,
    pub target: String,
    pub input: String,
    pub audience: String,
    pub previous: String,
    pub feedback: String,
    pub image: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AssistantReply {
    pub text: String,
    pub steps: Vec<String>,
}
