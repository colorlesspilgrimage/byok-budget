//! Anthropic Messages adapter using a forced tool (`tool_choice`) for structured output.

use std::collections::BTreeMap;

use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use super::gateway::{build_structured_body, ProviderRuntime, MAX_STREAM_ACCUMULATED_BYTES};
use super::probe::run_models_probe;
use super::schema::schema_for_task;
use super::sse::{parse_openai_sse_data, stream_sse_events};
use super::{
    AiError, ChatCompletionOut, ChatCompletionRequest, ChatCompletionResponse, ChatRequest,
    InferenceGateway, ProbeOptions, ProbeResult, StructuredResult, ToolCall,
};

pub(crate) const CLAUDE_CODE_OAUTH_SYSTEM_IDENTITY: &str =
    "You are Claude Code, Anthropic's official CLI tool for Claude.";

/// Anthropic requires Claude Pro/Max OAuth tokens to present Claude Code's identity block first.
pub(crate) fn apply_anthropic_oauth_system(runtime: &ProviderRuntime, body: &mut Value) {
    if runtime.auth_mode != "oauth" {
        return;
    }
    let identity_block = json!({ "type": "text", "text": CLAUDE_CODE_OAUTH_SYSTEM_IDENTITY });
    let mut blocks = vec![identity_block];
    match body.get("system") {
        Some(Value::String(s)) if !s.trim().is_empty() => {
            blocks.push(json!({ "type": "text", "text": s }));
        }
        Some(Value::Array(arr)) => blocks.extend(arr.iter().cloned()),
        _ => {}
    }
    body["system"] = Value::Array(blocks);
}

pub struct AnthropicGateway {
    pub runtime: ProviderRuntime,
}

impl AnthropicGateway {
    pub fn new(runtime: ProviderRuntime) -> Self {
        Self { runtime }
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
        let mut body = body;
        apply_anthropic_oauth_system(&self.runtime, &mut body);
        let resp = self.runtime.post_json(&body, cancel).await?;
        let parsed = parse_anthropic(&resp.value);
        let truncated = parsed.stop_reason.as_deref() == Some("max_tokens");

        if truncated {
            return Err(AiError::TruncatedOutput {
                prompt_tokens: parsed.prompt_tokens.unwrap_or(0),
                completion_tokens: parsed.completion_tokens.unwrap_or(0),
            });
        }

        let value = parsed
            .tool_input
            .ok_or_else(|| AiError::StructuredOutputFailed {
                detail: "Anthropic response contained no tool_use block".to_string(),
            })?;
        super::schema::validated_structured_result(
            value,
            &schema,
            parsed.prompt_tokens,
            parsed.completion_tokens,
            parsed.stop_reason,
        )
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
        apply_anthropic_oauth_system(&self.runtime, &mut body);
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

    async fn chat_completion(
        &self,
        req: ChatRequest,
        on_delta: &(dyn Fn(String) + Send + Sync),
        cancel: &CancellationToken,
    ) -> Result<ChatCompletionOut, AiError> {
        anthropic_chat_completion(&self.runtime, req, on_delta, cancel).await
    }
}

fn merge_adjacent_roles(messages: Vec<Value>) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::with_capacity(messages.len());
    for msg in messages {
        if let Some(last) = out.last_mut() {
            let same_role = msg.get("role").is_some() && last.get("role") == msg.get("role");
            if same_role {
                if let (Some(dst), Some(src)) = (
                    last.get_mut("content").and_then(Value::as_array_mut),
                    msg.get("content").and_then(Value::as_array),
                ) {
                    dst.extend(src.iter().cloned());
                    continue;
                }
            }
        }
        out.push(msg);
    }
    out
}

fn anthropic_turn_blocks(m: &super::ChatTurnMessage) -> (String, Vec<Value>) {
    match m.role.as_str() {
        "assistant" => {
            let mut blocks = Vec::new();
            if !m.content.is_empty() {
                blocks.push(json!({ "type": "text", "text": m.content }));
            }
            for tc in &m.tool_calls {
                blocks.push(json!({
                    "type": "tool_use",
                    "id": tc.id,
                    "name": tc.name,
                    "input": tc.arguments,
                }));
            }
            ("assistant".to_string(), blocks)
        }
        "tool" => (
            "user".to_string(),
            vec![json!({
                "type": "tool_result",
                "tool_use_id": m.tool_call_id.clone().unwrap_or_default(),
                "content": m.content,
                "is_error": false,
            })],
        ),
        _ => (
            "user".to_string(),
            vec![json!({ "type": "text", "text": m.content })],
        ),
    }
}

pub(crate) fn build_anthropic_chat_body(model: &str, req: &ChatRequest) -> Value {
    let mut mapped = Vec::with_capacity(req.messages.len());
    for m in &req.messages {
        let (role, content) = anthropic_turn_blocks(m);
        mapped.push(json!({ "role": role, "content": content }));
    }
    let mut body = json!({
        "model": model,
        "max_tokens": req.max_output_tokens.max(64),
        "messages": merge_adjacent_roles(mapped),
        "stream": req.stream,
    });
    if !req.system.is_empty() {
        body["system"] = json!(req.system);
    }
    if !req.tools.is_empty() {
        body["tools"] = Value::Array(
            req.tools
                .iter()
                .map(|t| {
                    json!({
                        "name": t.name,
                        "description": t.description,
                        "input_schema": t.parameters,
                    })
                })
                .collect(),
        );
        body["tool_choice"] = json!({ "type": "auto" });
    }
    body
}

#[derive(Default)]
struct AnthropicToolBlock {
    id: String,
    name: String,
    partial_json: String,
    initial_input: Option<Value>,
}

async fn anthropic_chat_completion(
    runtime: &ProviderRuntime,
    req: ChatRequest,
    on_delta: &(dyn Fn(String) + Send + Sync),
    cancel: &CancellationToken,
) -> Result<ChatCompletionOut, AiError> {
    let mut body = build_anthropic_chat_body(&runtime.model, &req);
    apply_anthropic_oauth_system(runtime, &mut body);
    if !req.stream {
        let resp = runtime.post_json(&body, cancel.clone()).await?;
        let mut text = String::new();
        let mut tool_calls = Vec::new();
        if let Some(blocks) = resp.value.get("content").and_then(Value::as_array) {
            for b in blocks {
                match b.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        if let Some(t) = b
                            .get("text")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                        {
                            text.push_str(t);
                            on_delta(t.to_string());
                        }
                    }
                    Some("tool_use") => tool_calls.push(ToolCall {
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
                    }),
                    _ => {}
                }
            }
        }
        let usage = resp.value.get("usage");
        return Ok(ChatCompletionOut {
            text,
            tool_calls,
            prompt_tokens: usage
                .and_then(|u| u.get("input_tokens"))
                .and_then(Value::as_u64)
                .unwrap_or(0) as u32,
            completion_tokens: usage
                .and_then(|u| u.get("output_tokens"))
                .and_then(Value::as_u64)
                .unwrap_or(0) as u32,
            finish_reason: resp
                .value
                .get("stop_reason")
                .and_then(Value::as_str)
                .map(str::to_string),
        });
    }

    let mut text = String::new();
    let mut prompt_tokens = 0u32;
    let mut completion_tokens = 0u32;
    let mut finish_reason: Option<String> = None;
    let mut tool_blocks: BTreeMap<usize, AnthropicToolBlock> = BTreeMap::new();
    let mut acc_bytes: usize = 0;
    let mut overflow = false;

    stream_sse_events(runtime, &body, cancel, |ev| {
        if ev.data.trim() == "[DONE]" {
            return false;
        }
        let Some(v) = parse_openai_sse_data(&ev.data) else {
            return true;
        };
        let event_type = v
            .get("type")
            .and_then(Value::as_str)
            .or(ev.event.as_deref())
            .unwrap_or("");
        match event_type {
            "message_start" => {
                let usage = v.pointer("/message/usage");
                if let Some(n) = usage
                    .and_then(|u| u.get("input_tokens"))
                    .and_then(Value::as_u64)
                {
                    prompt_tokens = n as u32;
                }
                if let Some(n) = usage
                    .and_then(|u| u.get("output_tokens"))
                    .and_then(Value::as_u64)
                {
                    completion_tokens = n as u32;
                }
            }
            "content_block_start" => {
                let index = v.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                let cb = v.get("content_block").unwrap_or(&Value::Null);
                match cb.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        if let Some(t) = cb
                            .get("text")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                        {
                            acc_bytes = acc_bytes.saturating_add(t.len());
                            text.push_str(t);
                            on_delta(t.to_string());
                        }
                    }
                    Some("tool_use") => {
                        tool_blocks.insert(
                            index,
                            AnthropicToolBlock {
                                id: cb
                                    .get("id")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string(),
                                name: cb
                                    .get("name")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string(),
                                partial_json: String::new(),
                                initial_input: cb
                                    .get("input")
                                    .cloned()
                                    .filter(|input| !input.is_null()),
                            },
                        );
                    }
                    _ => {}
                }
            }
            "content_block_delta" => {
                let index = v.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                let delta = v.get("delta").unwrap_or(&Value::Null);
                match delta.get("type").and_then(Value::as_str) {
                    Some("text_delta") => {
                        if let Some(t) = delta
                            .get("text")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                        {
                            acc_bytes = acc_bytes.saturating_add(t.len());
                            text.push_str(t);
                            on_delta(t.to_string());
                        }
                    }
                    Some("input_json_delta") => {
                        if let Some(partial) = delta.get("partial_json").and_then(Value::as_str) {
                            acc_bytes = acc_bytes.saturating_add(partial.len());
                            tool_blocks
                                .entry(index)
                                .or_default()
                                .partial_json
                                .push_str(partial);
                        }
                    }
                    _ => {}
                }
            }
            "message_delta" => {
                if let Some(sr) = v
                    .pointer("/delta/stop_reason")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    finish_reason = Some(sr.to_string());
                }
                if let Some(n) = v.pointer("/usage/output_tokens").and_then(Value::as_u64) {
                    completion_tokens = n as u32;
                }
            }
            "message_stop" => {
                if acc_bytes > MAX_STREAM_ACCUMULATED_BYTES {
                    overflow = true;
                }
                return false;
            }
            _ => {}
        }
        if acc_bytes > MAX_STREAM_ACCUMULATED_BYTES {
            overflow = true;
            return false;
        }
        true
    })
    .await?;

    if overflow {
        return Err(AiError::StructuredOutputFailed {
            detail: "streamed response exceeded 32 MiB accumulated output limit".to_string(),
        });
    }

    let tool_calls = tool_blocks
        .into_values()
        .map(|block| {
            let arguments = if block.partial_json.trim().is_empty() {
                block.initial_input.unwrap_or_else(|| json!({}))
            } else {
                serde_json::from_str(&block.partial_json).unwrap_or_else(|_| json!({}))
            };
            ToolCall {
                id: block.id,
                name: block.name,
                arguments,
            }
        })
        .collect();

    Ok(ChatCompletionOut {
        text,
        tool_calls,
        prompt_tokens,
        completion_tokens,
        finish_reason,
    })
}

#[cfg(test)]
mod chat_tests {
    use super::*;
    use crate::ai::{ChatTurnMessage, ToolSpec};

    #[test]
    fn merges_adjacent_tool_results_into_single_user_message() {
        let req = ChatRequest {
            system: String::new(),
            messages: vec![
                ChatTurnMessage::assistant_tool_calls(
                    "",
                    vec![
                        ToolCall {
                            id: "t1".into(),
                            name: "a".into(),
                            arguments: json!({}),
                        },
                        ToolCall {
                            id: "t2".into(),
                            name: "b".into(),
                            arguments: json!({}),
                        },
                    ],
                ),
                ChatTurnMessage::tool_result("t1", "first"),
                ChatTurnMessage::tool_result("t2", "second"),
                ChatTurnMessage::user("next"),
            ],
            tools: vec![ToolSpec {
                name: "a".into(),
                description: "A".into(),
                parameters: json!({ "type": "object" }),
            }],
            max_output_tokens: 10,
            stream: false,
        };
        let body = build_anthropic_chat_body("claude-test", &req);
        assert_eq!(body["max_tokens"], 64);
        assert!(body.get("system").is_none());
        let msgs = body["messages"].as_array().unwrap();
        // tool, tool, and trailing user all share role "user", so they merge together.
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[1]["role"], "user");
        assert_eq!(msgs[1]["content"].as_array().unwrap().len(), 3);
        assert_eq!(msgs[1]["content"][0]["type"], "tool_result");
        assert_eq!(msgs[1]["content"][1]["tool_use_id"], "t2");
        assert_eq!(msgs[1]["content"][2]["type"], "text");
        assert_eq!(body["tool_choice"]["type"], "auto");
    }

    #[test]
    fn merge_only_combines_matching_roles() {
        let merged = merge_adjacent_roles(vec![
            json!({"role":"user","content":[{"type":"text","text":"a"}]}),
            json!({"role":"assistant","content":[{"type":"text","text":"b"}]}),
            json!({"role":"user","content":[{"type":"text","text":"c"}]}),
        ]);
        assert_eq!(merged.len(), 3);
    }
}
