//! OpenAI Chat Completions adapter with strict `json_schema` structured output.

use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use super::gateway::{build_structured_body, extract_openai_chat, ProviderRuntime};
use super::probe::run_models_probe;
use super::schema::{extract_balanced_json_object, schema_for_task, validate_json_against_schema};
use super::{
    AiError, ChatCompletionRequest, ChatCompletionResponse, InferenceGateway, ProbeOptions,
    ProbeResult, StructuredResult, ToolCall,
};

pub struct OpenAiGateway {
    pub runtime: ProviderRuntime,
}

impl OpenAiGateway {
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
            "openai",
            &self.runtime.model,
            task,
            system_prompt,
            payload,
            max_tokens,
            "json_schema",
            false,
        )
    }

    pub fn endpoint_url(&self) -> String {
        super::gateway::endpoint_request_url("openai", &self.runtime.base_url)
    }
}

#[async_trait::async_trait]
impl InferenceGateway for OpenAiGateway {
    fn model(&self) -> &str {
        &self.runtime.model
    }

    fn provider_kind(&self) -> &str {
        "openai"
    }

    async fn probe(&self, opts: ProbeOptions) -> Result<ProbeResult, AiError> {
        let opts_run = opts.run_inference_test;
        let rt_clone = self.runtime.clone();
        Ok(
            run_models_probe(&self.runtime, opts_run, move || async move {
                rt_ping_openai(&rt_clone).await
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
            "openai",
            &self.runtime.model,
            task,
            system_prompt,
            untrusted_json_payload,
            max_output_tokens,
            "json_schema",
            false,
        );
        let resp = self.runtime.post_json(&body, cancel).await?;
        let extracted = extract_openai_chat(&resp.value)?;
        let truncated = extracted.finish_reason.as_deref() == Some("length");
        let parsed = serde_json::from_str::<Value>(&extracted.content)
            .ok()
            .or_else(|| extract_balanced_json_object(&extracted.content));

        if truncated {
            let val = parsed.unwrap_or(Value::Null);
            return Ok(StructuredResult {
                value_json: val,
                prompt_tokens: extracted.prompt_tokens,
                completion_tokens: extracted.completion_tokens,
                finish_reason: extracted.finish_reason,
                truncated: true,
            });
        }

        let value = parsed.ok_or_else(|| AiError::StructuredOutputFailed {
            detail: "OpenAI message content did not contain valid JSON".to_string(),
        })?;
        if let Err(detail) = validate_json_against_schema(&schema, &value) {
            return Err(AiError::StructuredOutputFailed { detail });
        }
        Ok(StructuredResult {
            value_json: value,
            prompt_tokens: extracted.prompt_tokens,
            completion_tokens: extracted.completion_tokens,
            finish_reason: extracted.finish_reason,
            truncated: false,
        })
    }

    async fn complete_with_tools(
        &self,
        request: ChatCompletionRequest,
        cancel: CancellationToken,
    ) -> Result<ChatCompletionResponse, AiError> {
        let messages: Vec<Value> = request
            .messages
            .iter()
            .map(|m| json!({ "role": m.role, "content": m.content }))
            .collect();
        let tools: Vec<Value> = request
            .tools
            .iter()
            .map(|t| json!({
                "type": "function",
                "function": { "name": t.name, "description": t.description, "parameters": t.parameters }
            }))
            .collect();
        let body = json!({
            "model": self.runtime.model,
            "max_tokens": request.max_output_tokens.unwrap_or(1024),
            "messages": messages,
            "tools": tools,
            "tool_choice": "auto",
        });
        let resp = self.runtime.post_json(&body, cancel).await?;
        let choice = resp
            .value
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .ok_or_else(|| AiError::StructuredOutputFailed {
                detail: "missing choices[0]".into(),
            })?;
        let msg = choice.get("message").unwrap_or(&Value::Null);
        let mut tool_calls = Vec::new();
        if let Some(arr) = msg.get("tool_calls").and_then(Value::as_array) {
            for tc in arr {
                let name = tc
                    .pointer("/function/name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let args_str = tc
                    .pointer("/function/arguments")
                    .and_then(Value::as_str)
                    .unwrap_or("{}");
                let arguments =
                    serde_json::from_str::<Value>(args_str).unwrap_or_else(|_| json!({}));
                tool_calls.push(ToolCall {
                    id: tc
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    name,
                    arguments,
                });
            }
        }
        let usage = resp.value.get("usage");
        Ok(ChatCompletionResponse {
            text: msg
                .get("content")
                .and_then(Value::as_str)
                .map(str::to_string),
            tool_calls,
            prompt_tokens: usage
                .and_then(|u| u.get("prompt_tokens"))
                .and_then(Value::as_u64)
                .map(|n| n as u32),
            completion_tokens: usage
                .and_then(|u| u.get("completion_tokens"))
                .and_then(Value::as_u64)
                .map(|n| n as u32),
            finish_reason: choice
                .get("finish_reason")
                .and_then(Value::as_str)
                .map(str::to_string),
        })
    }
}

async fn rt_ping_openai(rt: &ProviderRuntime) -> Result<(), AiError> {
    let gw = OpenAiGateway::new(rt.clone());
    gw.generate_structured(
        "probe_ping",
        "Reply with the JSON object {\"ok\":true} and nothing else.",
        &json!({ "ping": true }),
        64,
        CancellationToken::new(),
    )
    .await
    .map(|_| ())
}
