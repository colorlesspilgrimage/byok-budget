pub mod anthropic;
pub mod budget_plan;
pub mod call;
pub mod categorize;
pub mod chat;
pub mod gateway;
pub mod openai;
pub mod openai_compat;
pub mod pricing;
pub mod privacy;
pub mod probe;
pub mod proposals;
pub mod recurring;
pub mod schema;
pub mod sse;
pub mod ssrf;
pub mod store;
pub mod tools;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

pub use gateway::{
    ChatCompletionOut, ChatCompletionRequest, ChatCompletionResponse, ChatRequest, ChatToolSpec,
    ChatTurnMessage, InferenceGateway, ModelToolCall,
};

pub fn api_key_secret_name(provider_id: &str) -> String {
    format!("ai:{provider_id}:api_key")
}

#[derive(Debug, Error)]
pub enum AiError {
    #[error("AI features are disabled")]
    Disabled,
    #[error("AI configuration error: {0}")]
    Config(String),
    #[error("endpoint blocked by network safety policy: {0}")]
    SsrfBlocked(String),
    #[error("provider authentication failed: {0}")]
    Auth(String),
    #[error("provider HTTP error {status}: {detail}")]
    Http { status: u16, detail: String },
    #[error("provider network error: {0}")]
    Network(String),
    #[error("provider request timed out")]
    Timeout,
    #[error("provider output hit token limit before valid JSON")]
    TruncatedOutput {
        prompt_tokens: u32,
        completion_tokens: u32,
    },
    #[error("structured output failed validation: {detail}")]
    StructuredOutputFailed { detail: String },
    #[error("request cancelled")]
    Cancelled,
    #[error("provider circuit breaker open; retry in {retry_after_secs}s")]
    CircuitOpen { retry_after_secs: u64 },
    #[error("unsupported operation: {0}")]
    Unsupported(String),
    #[error("database error: {0}")]
    Database(#[from] sqlx::Error),
    #[error("secret store error: {0}")]
    Secret(#[from] crate::secrets::SecretError),
}

impl AiError {
    pub fn is_transient(&self) -> bool {
        match self {
            Self::Http { status, .. } => *status == 429 || (500..600).contains(status),
            Self::Network(_) | Self::Timeout => true,
            _ => false,
        }
    }

    pub fn is_circuit_trip(&self) -> bool {
        match self {
            Self::Http { status, .. } => (500..600).contains(status),
            Self::Network(_) | Self::Timeout => true,
            _ => false,
        }
    }
}

impl From<crate::ledger::LedgerError> for AiError {
    fn from(e: crate::ledger::LedgerError) -> Self {
        match e {
            crate::ledger::LedgerError::Sqlx(err) => Self::Database(err),
            other => Self::Config(other.to_string()),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeOptions {
    /// Explicit user-initiated Test Connection runs a tiny structured-output call.
    #[serde(default)]
    pub run_inference_test: bool,
    /// Optional unsaved API key override (used in memory only; never persisted here).
    #[serde(default, skip_serializing)]
    pub api_key: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeResult {
    pub reachable: bool,
    pub models_found: Vec<String>,
    pub supports_structured_output: bool,
    pub supports_tools: bool,
    pub supports_vision: bool,
    pub latency_ms: u64,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StructuredResult {
    pub value_json: Value,
    pub prompt_tokens: Option<u32>,
    pub completion_tokens: Option<u32>,
    pub finish_reason: Option<String>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Value,
}

#[derive(Debug, Clone, Default)]
pub struct GatewaySettings {
    pub context_window: u32,
    pub allow_private_network: bool,
    pub local_only_mode: bool,
}
