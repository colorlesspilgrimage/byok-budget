//! Anthropic Messages adapter using a forced tool (`tool_choice`) for structured output.

use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use super::gateway::{build_structured_body, ProviderRuntime};
use super::probe::run_models_probe;
use super::schema::{schema_for_task, validate_json_against_schema};
use super::{
    AiError, ChatCompletionRequest, ChatCompletionResponse, InferenceGateway, ProbeOptions,
    ProbeResult, StructuredResult, ToolCall,
};

pub struct AnthropicGateway {
    pub runtime: ProviderRuntime,
}

impl AnthropicGateway {
    pub fn new(runtime: ProviderRuntime) -> Self {
        Self { runtime }
    }

    pub fn preview_body(
        &self,
        task: &str,
        system_prompt: &str,
        payload: &Value,
        max_tokens: u32,
    ) -> Value {
        build_structured_body(
            "anthropic",
            &self.runtime.model,
            task,
            system_prompt,
            payload,
            max_tokens,
            "tool",
            false,
        )
    }

    pub fn endpoint_url(&self) -> String {
        super::gateway::endpoint_request_url("anthropic", &self.runtime.base_url)
    }
}

struct AnthropicParsed {
    tool_input: Option<Value>,
    prompt_tokens: Option<u32>,
    completion_tokens: Option<u32>,
    stop_reason: Option<String>,
}

fn parse_anthropic(value: &Value) -> AnthropicParsed {
    let content = value.get("content").and_then(Value::as_array);
    let tool_input = content.and_then(|blocks| {
        blocks
            .iter()
            .find(|b| b.get("type").and_then(Value::as_str) == Some("tool_use"))
            .and_then(|b| b.get("input").cloned())
    });
    let usage = value.get("usage");
    AnthropicParsed {
        tool_input,
        prompt_tokens: usage
            .and_then(|u| u.get("input_tokens"))
            .and_then(Value::as_u64)
            .map(|n| n as u32),
        completion_tokens: usage
            .and_then(|u| u.get("output_tokens"))
            .and_then(Value::as_u64)
            .map(|n| n as u32),
        stop_reason: value
            .get("stop_reason")
            .and_then(Value::as_str)
            .map(str::to_string),
    }
}

#[async_trait::async_trait]
impl InferenceGateway for AnthropicGateway {
    fn model(&self) -> &str {
        &self.runtime.model
    }

    fn provider_kind(&self) -> &str {
        "anthropic"
    }

    async fn probe(&self, opts: ProbeOptions) -> Result<ProbeResult, AiError> {
        let opts_run = opts.run_inference_test;
        let rt_clone = self.runtime.clone();
        Ok(
            run_models_probe(&self.runtime, opts_run, move || async move {
                let gw = AnthropicGateway::new(rt_clone);
                gw.generate_structured(
                    "probe_ping",
                    "Return a tool call with ok=true.",
                    &json!({ "ping": true }),
                    64,
                    CancellationToken::new(),
                )
                .await
                .map(|_| ())
            })
            .await,
        )
    }

    async fn generate_structured(
        &self,
        task: &str,
        system_prompt: &str,
        untrusted_json_payload: &Value,
        max_output_tokens: u32,
        cancel: CancellationToken,
    ) -> Result<StructuredResult, AiError> {
        let schema = schema_for_task(task);
        let body = build_structured_body(
            "anthropic",
            &self.runtime.model,
            task,
            system_prompt,
            untrusted_json_payload,
            max_output_tokens,
            "tool",
            false,
        );
        let resp = self.runtime.post_json(&body, cancel).await?;
        let parsed = parse_anthropic(&resp.value);
        let truncated = parsed.stop_reason.as_deref() == Some("max_tokens");

        if truncated {
            if let Some(input) = parsed.tool_input {
                return Ok(StructuredResult {
                    value_json: input,
                    prompt_tokens: parsed.prompt_tokens,
                    completion_tokens: parsed.completion_tokens,
                    finish_reason: parsed.stop_reason,
                    truncated: true,
                });
            }
            return Err(AiError::TruncatedOutput);
        }

        let value = parsed
            .tool_input
            .ok_or_else(|| AiError::StructuredOutputFailed {
                detail: "Anthropic response contained no tool_use block".to_string(),
            })?;
        if let Err(detail) = validate_json_against_schema(&schema, &value) {
            return Err(AiError::StructuredOutputFailed { detail });
        }
        Ok(StructuredResult {
            value_json: value,
            prompt_tokens: parsed.prompt_tokens,
            completion_tokens: parsed.completion_tokens,
            finish_reason: parsed.stop_reason,
            truncated: false,
        })
    }

    async fn complete_with_tools(
        &self,
        request: ChatCompletionRequest,
        cancel: CancellationToken,
    ) -> Result<ChatCompletionResponse, AiError> {
        // Convert simple role messages (M4 can extend with tool_result blocks on this endpoint).
        let messages: Vec<Value> = request
            .messages
            .iter()
            .map(|m| json!({ "role": if m.role == "assistant" { "assistant" } else { "user" }, "content": m.content }))
            .collect();
        let tools: Vec<Value> = request
            .tools
            .iter()
            .map(|t| json!({ "name": t.name, "description": t.description, "input_schema": t.parameters }))
            .collect();
        let mut body = json!({
            "model": self.runtime.model,
            "max_tokens": request.max_output_tokens.unwrap_or(1024),
            "messages": messages,
        });
        if !tools.is_empty() {
            body["tools"] = json!(tools);
            body["tool_choice"] = json!({ "type": "auto" });
        }
        let resp = self.runtime.post_json(&body, cancel).await?;
        let parsed = parse_anthropic(&resp.value);
        let mut texts = Vec::new();
        let mut tool_calls = Vec::new();
        if let Some(blocks) = resp.value.get("content").and_then(Value::as_array) {
            for b in blocks {
                match b.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        if let Some(t) = b.get("text").and_then(Value::as_str) {
                            texts.push(t.to_string());
                        }
                    }
                    Some("tool_use") => {
                        tool_calls.push(ToolCall {
                            id: b
                                .get("id")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string(),
                            name: b
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string(),
                            arguments: b.get("input").cloned().unwrap_or_else(|| json!({})),
                        });
                    }
                    _ => {}
                }
            }
        }
        Ok(ChatCompletionResponse {
            text: if texts.is_empty() {
                None
            } else {
                Some(texts.join(""))
            },
            tool_calls,
            prompt_tokens: parsed.prompt_tokens,
            completion_tokens: parsed.completion_tokens,
            finish_reason: parsed.stop_reason,
        })
    }
}
