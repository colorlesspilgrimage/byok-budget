//! Core gateway types, shared HTTP transport (cancellation, redirect-disabled client, sanitized errors),
//! and pure request-body builders shared by adapters and Data Egress Preview.

use std::time::Duration;

use async_trait::async_trait;
use reqwest::RequestBuilder;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use super::privacy::untrusted_user_message;
use super::schema::{openai_strict_schema, schema_for_task};
use super::{
    AiError, ChatMessage, ProbeOptions, ProbeResult, StructuredResult, ToolCall, ToolSpec,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatCompletionRequest {
    pub messages: Vec<ChatMessage>,
    pub tools: Vec<ToolSpec>,
    pub max_output_tokens: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatCompletionResponse {
    pub text: Option<String>,
    pub tool_calls: Vec<ToolCall>,
    pub prompt_tokens: Option<u32>,
    pub completion_tokens: Option<u32>,
    pub finish_reason: Option<String>,
}

/// Rich chat turn message for agentic tool loops.
/// role is "user", "assistant", or "tool".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatTurnMessage {
    pub role: String,
    pub content: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ToolCall>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
}

impl ChatTurnMessage {
    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: "user".to_string(),
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: None,
        }
    }

    pub fn assistant_text(content: impl Into<String>) -> Self {
        Self {
            role: "assistant".to_string(),
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: None,
        }
    }

    pub fn assistant_tool_calls(content: impl Into<String>, tool_calls: Vec<ToolCall>) -> Self {
        Self {
            role: "assistant".to_string(),
            content: content.into(),
            tool_calls,
            tool_call_id: None,
        }
    }

    pub fn tool_result(tool_call_id: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: "tool".to_string(),
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: Some(tool_call_id.into()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatRequest {
    pub system: String,
    pub messages: Vec<ChatTurnMessage>,
    pub tools: Vec<ToolSpec>,
    pub max_output_tokens: u32,
    pub stream: bool,
}

pub type ModelToolCall = ToolCall;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatCompletionOut {
    pub text: String,
    pub tool_calls: Vec<ToolCall>,
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    pub finish_reason: Option<String>,
}

#[async_trait]
pub trait InferenceGateway: Send + Sync {
    fn model(&self) -> &str;
    fn provider_kind(&self) -> &str;

    async fn probe(&self, opts: ProbeOptions) -> Result<ProbeResult, AiError>;

    async fn generate_structured(
        &self,
        task: &str,
        system_prompt: &str,
        untrusted_json_payload: &Value,
        max_output_tokens: u32,
        cancel: CancellationToken,
    ) -> Result<StructuredResult, AiError>;

    async fn complete_with_tools(
        &self,
        _request: ChatCompletionRequest,
        _cancel: CancellationToken,
    ) -> Result<ChatCompletionResponse, AiError> {
        Err(AiError::Unsupported(
            "tool completion is not implemented for this gateway".to_string(),
        ))
    }

    /// Agentic chat completion with native tool messages and optional SSE token streaming.
    /// `on_delta` is invoked for each streamed text fragment as it arrives (never for tool JSON args).
    async fn chat_completion(
        &self,
        _req: ChatRequest,
        _on_delta: &(dyn Fn(String) + Send + Sync),
        _cancel: &CancellationToken,
    ) -> Result<ChatCompletionOut, AiError> {
        Err(AiError::Unsupported(
            "chat_completion is not implemented for this gateway".to_string(),
        ))
    }
}

#[derive(Clone)]
pub struct ProviderRuntime {
    pub kind: String,
    pub base_url: String,
    pub model: String,
    pub api_key: Option<String>,
    pub auth_mode: String,
    pub client: reqwest::Client,
    pub is_local: bool,
}

impl std::fmt::Debug for ProviderRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderRuntime")
            .field("kind", &self.kind)
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field(
                "has_api_key",
                &self.api_key.as_ref().is_some_and(|k| !k.is_empty()),
            )
            .field("auth_mode", &self.auth_mode)
            .field("is_local", &self.is_local)
            .finish()
    }
}

pub fn anthropic_v1_base(base: &str) -> String {
    let trimmed = base.trim_end_matches('/');
    if trimmed.ends_with("/v1") {
        trimmed.to_string()
    } else {
        format!("{trimmed}/v1")
    }
}

pub fn endpoint_request_url(kind: &str, base_url: &str) -> String {
    let base = base_url.trim_end_matches('/');
    if base.contains("/backend-api/codex") {
        return format!("{base}/responses");
    }
    match kind {
        "anthropic" => format!("{}/messages", anthropic_v1_base(base)),
        _ => format!("{base}/chat/completions"),
    }
}

pub fn models_request_url(kind: &str, base_url: &str) -> String {
    let base = base_url.trim_end_matches('/');
    match kind {
        "anthropic" => format!("{}/models", anthropic_v1_base(base)),
        _ => format!("{base}/models"),
    }
}

pub fn sanitize_task_name(task: &str) -> String {
    let mut s: String = task
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if s.is_empty() {
        s = "structured_result".to_string();
    }
    s.chars().take(48).collect()
}

/// Pure request body builder shared by live HTTP adapters and preview_ai_egress.
/// Never includes Authorization or x-api-key (headers are applied separately in Rust).
#[allow(clippy::too_many_arguments)]
pub fn build_structured_body(
    kind: &str,
    model: &str,
    task: &str,
    system_prompt: &str,
    untrusted_payload: &Value,
    max_output_tokens: u32,
    response_format_mode: &str,
    include_schema_in_system: bool,
) -> Value {
    let schema = openai_strict_schema(schema_for_task(task));
    let safe_name = sanitize_task_name(task);
    match kind {
        "anthropic" => {
            let tool_name = format!("structured_{safe_name}");
            json!({
                "model": model,
                "max_tokens": max_output_tokens,
                "system": system_prompt,
                "messages": [{ "role": "user", "content": untrusted_user_message(untrusted_payload) }],
                "tools": [{
                    "name": tool_name,
                    "description": "Return the structured result matching input_schema.",
                    "input_schema": schema,
                }],
                "tool_choice": { "type": "tool", "name": tool_name },
            })
        }
        _ => {
            let sys = if include_schema_in_system {
                format!(
                    "{system_prompt}\n\nJSON Schema the output MUST conform to:\n{}",
                    serde_json::to_string_pretty(&schema).unwrap_or_default()
                )
            } else {
                system_prompt.to_string()
            };
            let response_format = if response_format_mode == "json_object" {
                json!({ "type": "json_object" })
            } else {
                json!({
                    "type": "json_schema",
                    "json_schema": {
                        "name": safe_name,
                        "strict": true,
                        "schema": schema,
                    }
                })
            };
            json!({
                "model": model,
                "max_tokens": max_output_tokens,
                "messages": [
                    { "role": "system", "content": sys },
                    { "role": "user", "content": untrusted_user_message(untrusted_payload) },
                ],
                "response_format": response_format,
            })
        }
    }
}

pub const MAX_JSON_RESPONSE_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_ERROR_BODY_BYTES: usize = 1024 * 1024;
pub(crate) const MAX_STREAM_ACCUMULATED_BYTES: usize = 32 * 1024 * 1024;

/// Reads a response body with a hard byte cap, racing network reads against cancellation.
pub(crate) async fn read_http_body_bounded(
    resp: reqwest::Response,
    cap: usize,
    cancel: &CancellationToken,
    status: u16,
) -> Result<Vec<u8>, AiError> {
    let mut resp = resp;
    let mut out = Vec::new();
    loop {
        let next = tokio::select! {
            _ = cancel.cancelled() => return Err(AiError::Cancelled),
            n = resp.chunk() => n.map_err(map_reqwest_err)?,
        };
        let Some(chunk) = next else { break };
        if out.len().saturating_add(chunk.len()) > cap {
            return Err(AiError::Http {
                status,
                detail: format!(
                    "response body exceeded {} MiB size limit",
                    cap / (1024 * 1024)
                ),
            });
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

impl ProviderRuntime {
    pub fn apply_auth(&self, req: RequestBuilder) -> RequestBuilder {
        let cred = self.api_key.as_deref().filter(|k| !k.is_empty());
        if self.auth_mode == "oauth" {
            let mut r = match self.kind.as_str() {
                "anthropic" => req
                    .header("anthropic-version", "2023-06-01")
                    .header("anthropic-beta", "oauth-2025-04-20")
                    .header("user-agent", "claude-cli/2.1.2 (external, cli)")
                    .header("x-app", "cli"),
                _ => req,
            };
            if let Some(k) = cred {
                r = r.bearer_auth(k);
            }
            return r;
        }
        match self.kind.as_str() {
            "anthropic" => {
                let mut r = req.header("anthropic-version", "2023-06-01");
                if let Some(k) = cred {
                    r = r.header("x-api-key", k);
                }
                r
            }
            _ => {
                if let Some(k) = cred {
                    req.bearer_auth(k)
                } else {
                    req
                }
            }
        }
    }

    pub fn sanitize_error_text(&self, raw: &str, max_chars: usize) -> String {
        let mut s = raw.to_string();
        if let Some(key) = self.api_key.as_deref().filter(|k| k.len() >= 3) {
            if s.contains(key) {
                s = s.replace(key, "[REDACTED_API_KEY]");
            }
        }
        s.chars().take(max_chars).collect()
    }

    pub async fn send(
        &self,
        req: RequestBuilder,
        cancel: CancellationToken,
    ) -> Result<reqwest::Response, AiError> {
        let fut = req.send();
        tokio::select! {
            _ = cancel.cancelled() => Err(AiError::Cancelled),
            res = tokio::time::timeout(Duration::from_secs(310), fut) => {
                match res {
                    Ok(Ok(resp)) => Ok(resp),
                    Ok(Err(e)) => Err(map_reqwest_err(e)),
                    Err(_) => Err(AiError::Timeout),
                }
            }
        }
    }

    pub async fn post_json(
        &self,
        body: &Value,
        cancel: CancellationToken,
    ) -> Result<ProviderHttpResponse, AiError> {
        let url = endpoint_request_url(&self.kind, &self.base_url);
        let req = self.apply_auth(self.client.post(&url).json(body));
        let resp = self.send(req, cancel.clone()).await?;
        let status = resp.status().as_u16();
        if (300..400).contains(&status) {
            return Err(AiError::Http {
                status,
                detail: "redirect responses are refused for LLM endpoints".to_string(),
            });
        }
        let cap = if (200..300).contains(&status) {
            MAX_JSON_RESPONSE_BYTES
        } else {
            MAX_ERROR_BODY_BYTES
        };
        let bytes = read_http_body_bounded(resp, cap, &cancel, status).await?;
        let text = String::from_utf8_lossy(&bytes).into_owned();
        if !(200..300).contains(&status) {
            let detail = self.sanitize_error_text(&text, 500);
            if status == 401 || status == 403 {
                return Err(AiError::Auth(format!("HTTP {status}: {detail}")));
            }
            return Err(AiError::Http { status, detail });
        }
        let value: Value =
            serde_json::from_str(&text).map_err(|_| AiError::StructuredOutputFailed {
                detail: "provider returned a non-JSON HTTP body".to_string(),
            })?;
        Ok(ProviderHttpResponse {
            status,
            value,
            raw_text: text,
        })
    }

    pub async fn get_json(
        &self,
        url: &str,
        cancel: CancellationToken,
    ) -> Result<(u16, Option<Value>, String), AiError> {
        let req = self.apply_auth(self.client.get(url).header("accept", "application/json"));
        let resp = self.send(req, cancel.clone()).await?;
        let status = resp.status().as_u16();
        let cap = if (200..300).contains(&status) {
            MAX_JSON_RESPONSE_BYTES
        } else {
            MAX_ERROR_BODY_BYTES
        };
        let bytes = read_http_body_bounded(resp, cap, &cancel, status).await?;
        let text = String::from_utf8_lossy(&bytes).into_owned();
        if !(200..300).contains(&status) {
            return Ok((status, None, self.sanitize_error_text(&text, 500)));
        }
        Ok((
            status,
            serde_json::from_str(&text).ok(),
            self.sanitize_error_text(&text, 200),
        ))
    }

    pub fn probe_vision_hint(&self, model_ids: &[String]) -> bool {
        model_ids.iter().any(|m| {
            let m = m.to_lowercase();
            m.contains("gpt-4o")
                || m.contains("gpt-4.1")
                || m.contains("claude-3")
                || m.contains("claude-sonnet-4")
                || m.contains("claude-haiku-4")
        }) || {
            let m = self.model.to_lowercase();
            m.contains("gpt-4o") || m.contains("gpt-4.1") || m.contains("claude")
        }
    }
}

pub struct ProviderHttpResponse {
    pub status: u16,
    pub value: Value,
    pub raw_text: String,
}

fn map_reqwest_err(e: reqwest::Error) -> AiError {
    let is_timeout = e.is_timeout();
    let clean = e.without_url().to_string();
    if is_timeout {
        AiError::Timeout
    } else {
        AiError::Network(clean.chars().take(300).collect())
    }
}

pub struct OpenAiChatExtract {
    pub content: String,
    pub finish_reason: Option<String>,
    pub prompt_tokens: Option<u32>,
    pub completion_tokens: Option<u32>,
}

pub fn extract_openai_chat(value: &Value) -> Result<OpenAiChatExtract, AiError> {
    let choice = value
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .ok_or_else(|| AiError::StructuredOutputFailed {
            detail: "OpenAI response missing choices[0]".to_string(),
        })?;
    let finish_reason = choice
        .get("finish_reason")
        .and_then(Value::as_str)
        .map(str::to_string);
    let content_val = choice.get("message").and_then(|m| m.get("content"));
    let content = match content_val {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(|p| p.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join(""),
        _ => String::new(),
    };
    let usage = value.get("usage");
    Ok(OpenAiChatExtract {
        content,
        finish_reason,
        prompt_tokens: usage
            .and_then(|u| u.get("prompt_tokens"))
            .and_then(Value::as_u64)
            .map(|n| n as u32),
        completion_tokens: usage
            .and_then(|u| u.get("completion_tokens"))
            .and_then(Value::as_u64)
            .map(|n| n as u32),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anthropic_base_url_normalization() {
        assert_eq!(
            endpoint_request_url("anthropic", "https://api.anthropic.com"),
            "https://api.anthropic.com/v1/messages"
        );
        assert_eq!(
            endpoint_request_url("anthropic", "https://api.anthropic.com/v1"),
            "https://api.anthropic.com/v1/messages"
        );
        assert_eq!(
            endpoint_request_url("anthropic", "https://api.anthropic.com/v1/"),
            "https://api.anthropic.com/v1/messages"
        );
        assert_eq!(
            endpoint_request_url("openai", "https://api.openai.com/v1"),
            "https://api.openai.com/v1/chat/completions"
        );
    }

    #[test]
    fn debug_does_not_expose_api_key() {
        let rt = ProviderRuntime {
            kind: "openai".into(),
            base_url: "http://127.0.0.1:1234/v1".into(),
            model: "m".into(),
            api_key: Some("super-secret-key-12345".into()),
            client: reqwest::Client::new(),
            is_local: true,
            auth_mode: "api_key".into(),
        };
        assert!(!format!("{rt:?}").contains("super-secret"));
        assert!(!rt
            .sanitize_error_text("err super-secret-key-12345 tail", 500)
            .contains("super-secret"));
    }

    #[tokio::test]
    async fn post_and_get_json_reject_oversized_bodies() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .respond_with(ResponseTemplate::new(200).set_body_raw(
                vec![b'a'; MAX_JSON_RESPONSE_BYTES + 1024],
                "application/json",
            ))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/v1/err"))
            .respond_with(
                ResponseTemplate::new(500)
                    .set_body_raw(vec![b'b'; MAX_ERROR_BODY_BYTES + 1024], "text/plain"),
            )
            .mount(&server)
            .await;
        let rt = ProviderRuntime {
            kind: "openai".into(),
            base_url: format!("{}/v1", server.uri()),
            model: "m".into(),
            api_key: None,
            client: reqwest::Client::new(),
            is_local: true,
            auth_mode: "api_key".into(),
        };
        let err = rt
            .post_json(&serde_json::json!({}), CancellationToken::new())
            .await
            .err()
            .expect("expected oversized post_json error");
        assert!(matches!(err, AiError::Http { status: 200, .. }), "{err:?}");
        assert!(err.to_string().contains("32 MiB"), "{err}");

        let err2 = rt
            .get_json(
                &format!("{}/v1/err", server.uri()),
                CancellationToken::new(),
            )
            .await
            .unwrap_err();
        assert!(
            matches!(err2, AiError::Http { status: 500, .. }),
            "{err2:?}"
        );
        assert!(err2.to_string().contains("1 MiB"), "{err2}");
    }
}
