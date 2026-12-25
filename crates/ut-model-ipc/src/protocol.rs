use serde::{Deserialize, Serialize};
use ut_core::{PromptConfig, TranslationRequest};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranslateManyItem {
    pub request: TranslationRequest,
    pub prompt_config: PromptConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranslatedManyItem {
    pub output_wire: String,
    pub prompt_hash: String,
    pub elapsed_ms: u64,
}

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
    TranslateMany {
        items: Vec<TranslateManyItem>,
        max_concurrency: usize,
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
    TranslatedMany {
        items: Vec<TranslatedManyItem>,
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
    Comedy(ComedyFormat),
    Tutor,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ComedyFormat {
    Angles,
    Adapt,
    Dialogue,
    Minute,
    Set,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssistantRequest {
    pub purpose: Purpose,
    pub source: String,
    pub target: String,
    pub input: String,
    pub audience: String,
    #[serde(default)]
    pub keep: String,
    pub previous: String,
    pub feedback: String,
    pub image: Option<String>,
    #[serde(default)]
    pub tools: TutorTools,
}

/// These settings come from the caller. They are never deserialized from a chat response.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TutorTools {
    pub max_calls: u8,
    pub translator: Option<String>,
}

impl Default for TutorTools {
    fn default() -> Self {
        Self {
            max_calls: 4,
            translator: None,
        }
    }
}

impl TutorTools {
    pub fn validate(&self, purpose: Purpose) -> ut_core::UtResult<()> {
        use ut_core::UtError;
        if self.max_calls > 6 || (purpose != Purpose::Tutor && self.max_calls != 4) {
            return Err(UtError::Usage(
                "Choose a tutor tool budget from 0 to 6.".into(),
            ));
        }
        if let Some(name) = &self.translator {
            let installed = name.strip_prefix("ollama:").is_some_and(|s| {
                (1..=160).contains(&s.len())
                    && !s.to_ascii_lowercase().contains("cloud")
                    && s.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"._-:/".contains(&c))
                    && !s.contains("..")
                    && !s.starts_with('/')
                    && !s.contains("//")
            });
            if purpose != Purpose::Tutor
                || self.max_calls == 0
                || !(installed || matches!(name.as_str(), "index:q4" | "index:q6" | "hy-mt3:7b"))
            {
                return Err(UtError::Usage(
                    "Enable tutor tools and choose an installed translation model.".into(),
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AssistantReply {
    pub text: String,
    pub steps: Vec<String>,
}
