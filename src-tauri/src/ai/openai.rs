//! OpenAI Chat Completions adapter with strict `json_schema` structured output.

use std::collections::BTreeMap;

use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use super::gateway::{
    build_structured_body, extract_openai_chat, ProviderRuntime, MAX_STREAM_ACCUMULATED_BYTES,
};
use super::probe::run_models_probe;
use super::schema::{extract_balanced_json_object, schema_for_task, validate_json_against_schema};
use super::sse::{parse_openai_sse_data, stream_sse_events};
use super::{
    AiError, ChatCompletionOut, ChatCompletionRequest, ChatCompletionResponse, ChatRequest,
    ChatTurnMessage, InferenceGateway, ProbeOptions, ProbeResult, StructuredResult, ToolCall,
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
            return Err(AiError::TruncatedOutput {
                prompt_tokens: extracted.prompt_tokens.unwrap_or(0),
                completion_tokens: extracted.completion_tokens.unwrap_or(0),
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

    async fn chat_completion(
        &self,
        req: ChatRequest,
        on_delta: &(dyn Fn(String) + Send + Sync),
        cancel: &CancellationToken,
    ) -> Result<ChatCompletionOut, AiError> {
        openai_style_chat_completion(&self.runtime, req, on_delta, cancel).await
    }
}

pub(crate) fn build_openai_chat_body(model: &str, req: &ChatRequest) -> Value {
    let mut messages: Vec<Value> = Vec::with_capacity(req.messages.len() + 1);
    if !req.system.is_empty() {
        messages.push(json!({ "role": "system", "content": req.system }));
    }
    for m in &req.messages {
        messages.push(openai_turn_message(m));
    }

    let mut body = json!({
        "model": model,
        "max_tokens": req.max_output_tokens.max(64),
        "messages": messages,
        "stream": req.stream,
    });
    if !req.tools.is_empty() {
        body["tools"] = Value::Array(
            req.tools
                .iter()
                .map(|t| {
                    json!({
                        "type": "function",
                        "function": {
                            "name": t.name,
                            "description": t.description,
                            "parameters": t.parameters,
                        }
                    })
                })
                .collect(),
        );
        body["tool_choice"] = json!("auto");
    }
    if req.stream {
        body["stream_options"] = json!({ "include_usage": true });
    }
    body
}

fn openai_turn_message(m: &ChatTurnMessage) -> Value {
    match m.role.as_str() {
        "assistant" if !m.tool_calls.is_empty() => {
            let tool_calls: Vec<Value> = m
                .tool_calls
                .iter()
                .map(|tc| {
                    let arguments =
                        serde_json::to_string(&tc.arguments).unwrap_or_else(|_| "{}".to_string());
                    json!({
                        "id": tc.id,
                        "type": "function",
                        "function": { "name": tc.name, "arguments": arguments },
                    })
                })
                .collect();
            let content = if m.content.is_empty() {
                Value::Null
            } else {
                json!(m.content)
            };
            json!({ "role": "assistant", "content": content, "tool_calls": tool_calls })
        }
        "tool" => json!({
            "role": "tool",
            "tool_call_id": m.tool_call_id.clone().unwrap_or_default(),
            "content": m.content,
        }),
        _ => json!({ "role": m.role, "content": m.content }),
    }
}

fn openai_content_string(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(parts)) => {
            let mut out = String::new();
            for p in parts {
                if let Some(t) = p.get("text").and_then(Value::as_str).or_else(|| p.as_str()) {
                    out.push_str(t);
                }
            }
            out
        }
        _ => String::new(),
    }
}

fn emit_openai_content(
    value: Option<&Value>,
    text: &mut String,
    on_delta: &(dyn Fn(String) + Send + Sync),
) {
    match value {
        Some(Value::String(s)) if !s.is_empty() => {
            text.push_str(s);
            on_delta(s.clone());
        }
        Some(Value::Array(parts)) => {
            for p in parts {
                if let Some(t) = p
                    .get("text")
                    .and_then(Value::as_str)
                    .or_else(|| p.as_str())
                    .filter(|s| !s.is_empty())
                {
                    text.push_str(t);
                    on_delta(t.to_string());
                }
            }
        }
        _ => {}
    }
}

fn parse_openai_tool_calls(message: &Value) -> Vec<ToolCall> {
    message
        .get("tool_calls")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|tc| {
                    let args_str = tc
                        .pointer("/function/arguments")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let arguments = if args_str.trim().is_empty() {
                        json!({})
                    } else {
                        serde_json::from_str(args_str).unwrap_or_else(|_| json!({}))
                    };
                    ToolCall {
                        id: tc
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        name: tc
                            .pointer("/function/name")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        arguments,
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) async fn openai_style_chat_completion(
    runtime: &ProviderRuntime,
    req: ChatRequest,
    on_delta: &(dyn Fn(String) + Send + Sync),
    cancel: &CancellationToken,
) -> Result<ChatCompletionOut, AiError> {
    let body = build_openai_chat_body(&runtime.model, &req);
    if !req.stream {
        let resp = runtime.post_json(&body, cancel.clone()).await?;
        let choice = resp
            .value
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .ok_or_else(|| AiError::StructuredOutputFailed {
                detail: "OpenAI response missing choices[0]".to_string(),
            })?;
        let msg = choice.get("message").unwrap_or(&Value::Null);
        let usage = resp.value.get("usage");
        return Ok(ChatCompletionOut {
            text: openai_content_string(msg.get("content")),
            tool_calls: parse_openai_tool_calls(msg),
            prompt_tokens: usage
                .and_then(|u| u.get("prompt_tokens"))
                .and_then(Value::as_u64)
                .unwrap_or(0) as u32,
            completion_tokens: usage
                .and_then(|u| u.get("completion_tokens"))
                .and_then(Value::as_u64)
                .unwrap_or(0) as u32,
            finish_reason: choice
                .get("finish_reason")
                .and_then(Value::as_str)
                .map(str::to_string),
        });
    }

    let mut text = String::new();
    // index -> (id, name, accumulated JSON arguments string)
    let mut tool_acc: BTreeMap<usize, (String, String, String)> = BTreeMap::new();
    let mut prompt_tokens = 0u32;
    let mut completion_tokens = 0u32;
    let mut finish_reason: Option<String> = None;
    let mut acc_bytes: usize = 0;
    let mut overflow = false;

    stream_sse_events(runtime, &body, cancel, |ev| {
        if ev.data.trim() == "[DONE]" {
            return false;
        }
        let Some(v) = parse_openai_sse_data(&ev.data) else {
            return true;
        };
        if let Some(u) = v.get("usage") {
            if let Some(n) = u.get("prompt_tokens").and_then(Value::as_u64) {
                prompt_tokens = n as u32;
            }
            if let Some(n) = u.get("completion_tokens").and_then(Value::as_u64) {
                completion_tokens = n as u32;
            }
        }
        let Some(choice) = v
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
        else {
            return true;
        };
        if let Some(fr) = choice
            .get("finish_reason")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            finish_reason = Some(fr.to_string());
        }
        let Some(delta) = choice.get("delta") else {
            return true;
        };
        let before_len = text.len();
        emit_openai_content(delta.get("content"), &mut text, on_delta);
        acc_bytes = acc_bytes.saturating_add(text.len() - before_len);
        if let Some(calls) = delta.get("tool_calls").and_then(Value::as_array) {
            for (pos, tc) in calls.iter().enumerate() {
                let index = tc
                    .get("index")
                    .and_then(Value::as_u64)
                    .map(|n| n as usize)
                    .unwrap_or(pos);
                let entry = tool_acc.entry(index).or_default();
                if let Some(id) = tc
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    entry.0 = id.to_string();
                }
                if let Some(name) = tc
                    .pointer("/function/name")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    acc_bytes = acc_bytes.saturating_add(name.len());
                    entry.1.push_str(name);
                }
                if let Some(args) = tc.pointer("/function/arguments") {
                    if let Some(s) = args.as_str() {
                        acc_bytes = acc_bytes.saturating_add(s.len());
                        entry.2.push_str(s);
                    } else if !args.is_null() {
                        if let Ok(s) = serde_json::to_string(args) {
                            acc_bytes = acc_bytes.saturating_add(s.len());
                            entry.2.push_str(&s);
                        }
                    }
                }
            }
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

    let tool_calls = tool_acc
        .into_iter()
        .map(|(index, (id, name, args))| ToolCall {
            id: if id.is_empty() {
                format!("call_{index}")
            } else {
                id
            },
            name,
            arguments: if args.trim().is_empty() {
                json!({})
            } else {
                serde_json::from_str(&args).unwrap_or_else(|_| json!({}))
            },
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

#[cfg(test)]
mod chat_tests {
    use super::*;
    use crate::ai::{ChatTurnMessage, ToolSpec};

    #[test]
    fn openai_body_omits_empty_system_and_empty_tools_and_serializes_args() {
        let req = ChatRequest {
            system: String::new(),
            messages: vec![ChatTurnMessage::assistant_tool_calls(
                "",
                vec![ToolCall {
                    id: "c1".into(),
                    name: "f".into(),
                    arguments: json!({"k": "v"}),
                }],
            )],
            tools: Vec::new(),
            max_output_tokens: 1,
            stream: true,
        };
        let body = build_openai_chat_body("m", &req);
        assert_eq!(body["max_tokens"], 64);
        assert_eq!(body["stream"], true);
        assert!(body.get("tools").is_none());
        assert!(body.get("tool_choice").is_none());
        assert_eq!(body["messages"].as_array().unwrap().len(), 1);
        assert_eq!(
            body["messages"][0]["tool_calls"][0]["function"]["arguments"],
            "{\"k\":\"v\"}"
        );

        let with_tools = ChatRequest {
            tools: vec![ToolSpec {
                name: "f".into(),
                description: "desc".into(),
                parameters: json!({"type": "object"}),
            }],
            ..req
        };
        let body2 = build_openai_chat_body("m", &with_tools);
        assert_eq!(body2["tool_choice"], "auto");
        assert_eq!(body2["tools"].as_array().unwrap().len(), 1);
    }
}

#[cfg(test)]
mod stream_size_tests {
    use super::*;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn cumulative_stream_text_over_32_mib_is_aborted_with_error() {
        let server = MockServer::start().await;
        let piece = "a".repeat(7 * 1024 * 1024);
        let one = format!(
            "data: {{\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"{piece}\"}}}}]}}\n\n"
        );
        let mut body = Vec::with_capacity(one.len() * 5 + 20);
        for _ in 0..5 {
            body.extend_from_slice(one.as_bytes());
        }
        body.extend_from_slice(b"data: [DONE]\n\n");
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .respond_with(ResponseTemplate::new(200).set_body_raw(body, "text/event-stream"))
            .mount(&server)
            .await;
        let rt = ProviderRuntime {
            kind: "openai".into(),
            base_url: format!("{}/v1", server.uri()),
            model: "m".into(),
            api_key: None,
            client: reqwest::Client::new(),
            is_local: true,
        };
        let req = ChatRequest {
            system: "sys".into(),
            messages: vec![ChatTurnMessage::user("hi")],
            tools: vec![],
            max_output_tokens: 100,
            stream: true,
        };
        let err = openai_style_chat_completion(&rt, req, &|_| {}, &CancellationToken::new())
            .await
            .expect_err("expected cumulative stream size error");
        assert!(err.to_string().contains("32 MiB"), "{err}");
    }
}
