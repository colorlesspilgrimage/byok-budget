//! Adapter for ChatGPT Plus/Pro subscription inference via the Codex Responses backend
//! (`https://chatgpt.com/backend-api/codex/responses`).
//!
//! Unlike the public OpenAI `/chat/completions` API, this backend requires:
//! - `stream: true` (SSE) and `store: false`
//! - `ChatGPT-Account-ID`, `originator: codex_cli_rs`, and a current `version` header
//!   (model availability is gated on client `version`)
//! - Responses API input items (`message`, `function_call`, `function_call_output`),
//!   flat function tools, and NO `max_tokens` / `max_output_tokens` / `temperature` / `top_p`.

use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use super::gateway::{
    read_http_body_bounded, ChatCompletionOut, ChatCompletionRequest, ChatCompletionResponse,
    ChatRequest, InferenceGateway, ProviderRuntime, MAX_ERROR_BODY_BYTES,
    MAX_STREAM_ACCUMULATED_BYTES,
};
use super::privacy::untrusted_user_message;
use super::schema::{
    extract_balanced_json_object, openai_strict_schema, schema_for_task,
    validated_structured_result,
};
use super::sse::{parse_openai_sse_data, SseDecoder};
use super::{AiError, ProbeOptions, ProbeResult, StructuredResult, ToolCall};

pub const CODEX_DEFAULT_BASE_URL: &str = "https://chatgpt.com/backend-api/codex";
pub const CODEX_DEFAULT_MODEL: &str = "gpt-6-luna";
pub const CODEX_CLIENT_VERSION: &str = "0.180.0";

const CODEX_ORIGINATOR: &str = "codex_cli_rs";
const STREAM_IDLE_TIMEOUT_SECS: u64 = 120;

pub fn is_codex_oauth(kind: &str, auth_mode: &str) -> bool {
    kind == "openai" && auth_mode == "oauth"
}

pub struct CodexResponsesGateway {
    pub runtime: ProviderRuntime,
    pub account_id: Option<String>,
    session_id: String,
}

impl CodexResponsesGateway {
    pub fn new(runtime: ProviderRuntime, account_id: Option<String>) -> Self {
        let account_id = account_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| {
                runtime
                    .api_key
                    .as_deref()
                    .and_then(super::oauth_refresh::chatgpt_account_id_from_jwt)
            });
        Self {
            runtime,
            account_id,
            session_id: uuid::Uuid::new_v4().to_string(),
        }
    }

    fn responses_url(&self) -> String {
        format!("{}/responses", self.runtime.base_url.trim_end_matches('/'))
    }

    fn models_url(&self) -> String {
        format!(
            "{}/models?client_version={}",
            self.runtime.base_url.trim_end_matches('/'),
            CODEX_CLIENT_VERSION
        )
    }

    fn apply_codex_headers(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        let ua = format!(
            "{CODEX_ORIGINATOR}/{CODEX_CLIENT_VERSION} ({}; {}) byok-budget",
            std::env::consts::OS,
            std::env::consts::ARCH
        );
        let req = self
            .runtime
            .apply_auth(req)
            .header("originator", CODEX_ORIGINATOR)
            .header("version", CODEX_CLIENT_VERSION)
            .header("user-agent", ua)
            .header("session_id", &self.session_id)
            .header("session-id", &self.session_id);
        match self.account_id.as_deref() {
            Some(acc) => req.header("ChatGPT-Account-ID", acc),
            None => req,
        }
    }

    fn base_body(&self, input: Vec<Value>) -> Value {
        json!({
            "model": self.runtime.model,
            "stream": true,
            "input": input,
            "tools": [],
            "tool_choice": "auto",
            "parallel_tool_calls": false,
            "reasoning": { "effort": "low" },
            "store": false,
            "include": ["reasoning.encrypted_content"],
        })
    }

    /// POST `/responses` with SSE and aggregate the stream via `on_event`.
    async fn stream_responses<F>(
        &self,
        body: &Value,
        cancel: &CancellationToken,
        mut on_event: F,
    ) -> Result<(), AiError>
    where
        F: FnMut(&Value),
    {
        let req = self.apply_codex_headers(
            self.runtime
                .client
                .post(self.responses_url())
                .header("content-type", "application/json")
                .header("accept", "text/event-stream")
                .json(body),
        );
        let resp = self.runtime.send(req, cancel.clone()).await?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            let bytes = read_http_body_bounded(resp, MAX_ERROR_BODY_BYTES, cancel, status).await?;
            let text = String::from_utf8_lossy(&bytes).into_owned();
            let detail = self.runtime.sanitize_error_text(&text, 500);
            if status == 401 || status == 403 {
                return Err(AiError::Auth(
                    "Codex authentication failed (HTTP 401/403)".to_string(),
                ));
            }
            return Err(AiError::Http { status, detail });
        }

        let mut decoder = SseDecoder::new();
        let mut acc_bytes: usize = 0;
        let mut resp_stream = resp;
        loop {
            let next = tokio::select! {
                _ = cancel.cancelled() => return Err(AiError::Cancelled),
                res = tokio::time::timeout(
                    Duration::from_secs(STREAM_IDLE_TIMEOUT_SECS),
                    resp_stream.chunk(),
                ) => res,
            };
            let chunk = match next {
                Ok(Ok(Some(c))) => c,
                Ok(Ok(None)) => break,
                Ok(Err(e)) => return Err(AiError::Network(format!("Codex SSE read error: {e}"))),
                Err(_) => return Err(AiError::Timeout),
            };
            acc_bytes = acc_bytes.saturating_add(chunk.len());
            if acc_bytes > MAX_STREAM_ACCUMULATED_BYTES {
                return Err(AiError::StructuredOutputFailed {
                    detail: "Codex stream exceeded maximum accumulated size".to_string(),
                });
            }
            for ev in decoder.push(&chunk)? {
                if ev.data.trim() == "[DONE]" {
                    return Ok(());
                }
                if let Some(v) = parse_openai_sse_data(&ev.data) {
                    let stop = v.get("type").and_then(Value::as_str) == Some("response.completed");
                    on_event(&v);
                    if stop {
                        return Ok(());
                    }
                }
            }
        }
        let _ = decoder.finish();
        Ok(())
    }

    /// Run a full SSE turn and collect text, tool calls, usage, and terminal status.
    async fn run_turn(
        &self,
        body: &Value,
        on_delta: Option<&(dyn Fn(String) + Send + Sync)>,
        cancel: &CancellationToken,
    ) -> Result<CodexTurnResult, AiError> {
        let mut out = CodexTurnResult::default();
        let mut completed = false;
        let mut failed: Option<String> = None;

        self.stream_responses(body, cancel, |ev| {
            let ty = ev.get("type").and_then(Value::as_str).unwrap_or("");
            match ty {
                "response.output_text.delta" => {
                    if let Some(d) = ev.get("delta").and_then(Value::as_str) {
                        out.text.push_str(d);
                        if let Some(cb) = on_delta {
                            cb(d.to_string());
                        }
                    }
                }
                "response.output_item.done" => {
                    if let Some(item) = ev.get("item") {
                        match item.get("type").and_then(Value::as_str) {
                            Some("function_call") => {
                                let name = item
                                    .get("name")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                let args_str = item
                                    .get("arguments")
                                    .and_then(Value::as_str)
                                    .unwrap_or("{}");
                                let arguments: Value = serde_json::from_str(args_str)
                                    .unwrap_or_else(|_| json!({ "raw_arguments": args_str }));
                                let id = item
                                    .get("call_id")
                                    .or_else(|| item.get("id"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                if !name.is_empty() {
                                    out.tool_calls.push(ToolCall {
                                        id,
                                        name,
                                        arguments,
                                    });
                                }
                            }
                            Some("message") if out.text.is_empty() => {
                                if let Some(content) = item.get("content").and_then(Value::as_array)
                                {
                                    for c in content {
                                        if c.get("type").and_then(Value::as_str)
                                            == Some("output_text")
                                        {
                                            if let Some(t) = c.get("text").and_then(Value::as_str) {
                                                out.text.push_str(t);
                                            }
                                        }
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
                "response.completed" => {
                    completed = true;
                    if let Some(u) = ev.get("response").and_then(|r| r.get("usage")) {
                        out.prompt_tokens = u
                            .get("input_tokens")
                            .and_then(Value::as_u64)
                            .map(|v| v as u32);
                        out.completion_tokens = u
                            .get("output_tokens")
                            .and_then(Value::as_u64)
                            .map(|v| v as u32);
                    }
                    out.finish_reason = Some("stop".to_string());
                }
                "response.incomplete" => {
                    completed = true;
                    out.incomplete = true;
                    if let Some(u) = ev.get("response").and_then(|r| r.get("usage")) {
                        out.prompt_tokens = u
                            .get("input_tokens")
                            .and_then(Value::as_u64)
                            .map(|v| v as u32);
                        out.completion_tokens = u
                            .get("output_tokens")
                            .and_then(Value::as_u64)
                            .map(|v| v as u32);
                    }
                    let reason = ev
                        .get("response")
                        .and_then(|r| r.get("incomplete_details"))
                        .and_then(|d| d.get("reason"))
                        .and_then(Value::as_str)
                        .unwrap_or("incomplete")
                        .to_string();
                    out.finish_reason = Some(reason);
                }
                "response.failed" => {
                    let msg = ev
                        .get("response")
                        .and_then(|r| r.get("error"))
                        .map(|e| self.runtime.sanitize_error_text(&e.to_string(), 300))
                        .unwrap_or_else(|| "Codex response failed".to_string());
                    failed = Some(msg);
                }
                "error" => {
                    let msg = ev
                        .get("error")
                        .or_else(|| ev.get("message"))
                        .map(|e| self.runtime.sanitize_error_text(&e.to_string(), 300))
                        .unwrap_or_else(|| "Codex stream error".to_string());
                    failed = Some(msg);
                }
                _ => {}
            }
        })
        .await?;

        if let Some(msg) = failed {
            return Err(AiError::Http {
                status: 200,
                detail: msg,
            });
        }
        if !completed {
            return Err(AiError::Network(
                "Codex stream closed before response.completed".to_string(),
            ));
        }
        if out.incomplete {
            out.finish_reason = out.finish_reason.or_else(|| Some("length".to_string()));
        } else if !out.tool_calls.is_empty() {
            out.finish_reason = Some("tool_calls".to_string());
        }
        Ok(out)
    }

    async fn generate_structured_with_body(
        &self,
        body: &Value,
        task: &str,
        schema: &Value,
        cancel: CancellationToken,
    ) -> Result<StructuredResult, AiError> {
        let turn = self.run_turn(body, None, &cancel).await?;
        let schema_tool_args = turn
            .tool_calls
            .iter()
            .find(|t| t.name == "return_result")
            .map(|t| t.arguments.clone());
        let value = match schema_tool_args {
            Some(v) => v,
            None => {
                if turn.incomplete {
                    return Err(AiError::TruncatedOutput {
                        prompt_tokens: turn.prompt_tokens.unwrap_or(0),
                        completion_tokens: turn.completion_tokens.unwrap_or(0),
                    });
                }
                serde_json::from_str::<Value>(turn.text.trim())
                    .ok()
                    .or_else(|| extract_balanced_json_object(&turn.text))
                    .ok_or_else(|| AiError::StructuredOutputFailed {
                        detail: format!("Codex task '{task}' returned non-JSON text"),
                    })?
            }
        };
        validated_structured_result(
            value,
            schema,
            turn.prompt_tokens,
            turn.completion_tokens,
            turn.finish_reason,
        )
    }
}

#[derive(Default)]
struct CodexTurnResult {
    text: String,
    tool_calls: Vec<ToolCall>,
    prompt_tokens: Option<u32>,
    completion_tokens: Option<u32>,
    finish_reason: Option<String>,
    incomplete: bool,
}

fn user_message_item(text: &str) -> Value {
    json!({
        "type": "message",
        "role": "user",
        "content": [{ "type": "input_text", "text": text }],
    })
}

fn developer_message_item(text: &str) -> Value {
    json!({
        "type": "message",
        "role": "developer",
        "content": [{ "type": "input_text", "text": text }],
    })
}

fn assistant_message_item(text: &str) -> Value {
    json!({
        "type": "message",
        "role": "assistant",
        "content": [{ "type": "output_text", "text": text }],
    })
}

fn tool_spec_to_codex_tool(t: &super::ToolSpec) -> Value {
    json!({
        "type": "function",
        "name": t.name,
        "description": t.description,
        "parameters": t.parameters,
        "strict": false,
    })
}

fn is_codex_schema_format_rejection(detail: &str) -> bool {
    let d = detail.to_ascii_lowercase();
    (d.contains("text") || d.contains("format") || d.contains("schema"))
        && (d.contains("unsupported") || d.contains("invalid") || d.contains("not supported"))
}

#[async_trait]
impl InferenceGateway for CodexResponsesGateway {
    fn model(&self) -> &str {
        &self.runtime.model
    }

    fn provider_kind(&self) -> &str {
        "openai"
    }

    async fn probe(&self, opts: ProbeOptions) -> Result<ProbeResult, AiError> {
        let started = Instant::now();
        let req = self.apply_codex_headers(
            self.runtime
                .client
                .get(self.models_url())
                .header("accept", "application/json"),
        );
        let models_res = tokio::time::timeout(Duration::from_secs(15), req.send()).await;

        let mut models_found: Vec<String> = Vec::new();
        let mut list_ok = false;
        let mut auth_failed = false;
        if let Ok(Ok(resp)) = models_res {
            let status = resp.status().as_u16();
            if (200..300).contains(&status) {
                if let Ok(bytes) = read_http_body_bounded(
                    resp,
                    super::gateway::MAX_JSON_RESPONSE_BYTES,
                    &CancellationToken::new(),
                    status,
                )
                .await
                {
                    if let Ok(v) = serde_json::from_slice::<Value>(&bytes) {
                        if let Some(arr) = v.get("models").and_then(Value::as_array) {
                            for m in arr {
                                if m.get("visibility").and_then(Value::as_str) == Some("hide") {
                                    continue;
                                }
                                if m.get("supported_in_api").and_then(Value::as_bool) == Some(false)
                                {
                                    continue;
                                }
                                if let Some(slug) = m
                                    .get("slug")
                                    .or_else(|| m.get("id"))
                                    .and_then(Value::as_str)
                                {
                                    models_found.push(slug.to_string());
                                }
                            }
                        } else if let Some(arr) = v.get("data").and_then(Value::as_array) {
                            for m in arr {
                                if let Some(id) = m.get("id").and_then(Value::as_str) {
                                    models_found.push(id.to_string());
                                }
                            }
                        }
                        list_ok = true;
                    }
                }
            } else if status == 401 || status == 403 {
                auth_failed = true;
            }
        }

        if auth_failed && !opts.run_inference_test {
            return Ok(ProbeResult {
                reachable: false,
                models_found,
                supports_structured_output: false,
                supports_tools: false,
                supports_vision: false,
                latency_ms: started.elapsed().as_millis() as u64,
                detail: "Codex authentication failed (HTTP 401/403) — re-connect subscription"
                    .to_string(),
            });
        }

        if opts.run_inference_test {
            let body = {
                let mut b = self.base_body(vec![
                    developer_message_item(
                        "Reply with the JSON object {\"ok\":true} and nothing else.",
                    ),
                    user_message_item("{\"ping\":true}"),
                ]);
                b["text"] = json!({
                    "format": {
                        "type": "json_schema",
                        "strict": false,
                        "name": "codex_output_schema",
                        "schema": { "type": "object", "properties": { "ok": { "type": "boolean" } }, "required": ["ok"], "additionalProperties": false }
                    }
                });
                b
            };
            let turn = self
                .run_turn(&body, None, &CancellationToken::new())
                .await?;
            let ping_ok = serde_json::from_str::<Value>(turn.text.trim())
                .ok()
                .and_then(|v| v.get("ok").and_then(Value::as_bool))
                .unwrap_or(true);
            if !ping_ok && turn.text.trim().is_empty() {
                return Ok(ProbeResult {
                    reachable: true,
                    models_found,
                    supports_structured_output: false,
                    supports_tools: false,
                    supports_vision: false,
                    latency_ms: started.elapsed().as_millis() as u64,
                    detail: "Codex probe returned empty output".to_string(),
                });
            }
        } else if !list_ok && models_found.is_empty() {
            return Ok(ProbeResult {
                reachable: false,
                models_found,
                supports_structured_output: false,
                supports_tools: false,
                supports_vision: false,
                latency_ms: started.elapsed().as_millis() as u64,
                detail: "Could not list Codex models (inference test disabled)".to_string(),
            });
        }

        Ok(ProbeResult {
            reachable: true,
            models_found,
            supports_structured_output: true,
            supports_tools: true,
            supports_vision: true,
            latency_ms: started.elapsed().as_millis() as u64,
            detail: "Codex Responses endpoint reachable".to_string(),
        })
    }

    async fn generate_structured(
        &self,
        task: &str,
        system_prompt: &str,
        untrusted_json_payload: &Value,
        _max_output_tokens: u32,
        cancel: CancellationToken,
    ) -> Result<StructuredResult, AiError> {
        let schema = openai_strict_schema(schema_for_task(task));
        let instr = format!(
            "{system_prompt}\n\nReturn ONLY a single JSON object conforming to the requested output schema."
        );

        let mut body = self.base_body(vec![
            developer_message_item(&instr),
            user_message_item(&untrusted_user_message(untrusted_json_payload)),
        ]);
        body["text"] = json!({
            "format": {
                "type": "json_schema",
                "strict": true,
                "name": "codex_output_schema",
                "schema": schema,
            }
        });

        match self
            .generate_structured_with_body(&body, task, &schema, cancel.clone())
            .await
        {
            Err(AiError::Http {
                status: 400,
                ref detail,
            }) if is_codex_schema_format_rejection(detail) => {
                // Fallback: single function tool for structured output.
                let mut fb = self.base_body(vec![
                    developer_message_item(&format!(
                        "{system_prompt}\n\nCall the `return_result` tool exactly once with the result object."
                    )),
                    user_message_item(&untrusted_user_message(untrusted_json_payload)),
                ]);
                fb["tools"] = json!([{
                    "type": "function",
                    "name": "return_result",
                    "description": format!("Return the {task} structured result"),
                    "parameters": schema,
                    "strict": false,
                }]);
                self.generate_structured_with_body(&fb, task, &schema, cancel)
                    .await
            }
            other => other,
        }
    }

    async fn complete_with_tools(
        &self,
        request: ChatCompletionRequest,
        cancel: CancellationToken,
    ) -> Result<ChatCompletionResponse, AiError> {
        let mut input = Vec::new();
        for m in &request.messages {
            match m.role.as_str() {
                "system" | "developer" => input.push(developer_message_item(&m.content)),
                "assistant" => input.push(assistant_message_item(&m.content)),
                _ => input.push(user_message_item(&m.content)),
            }
        }
        let mut body = self.base_body(input);
        if !request.tools.is_empty() {
            body["tools"] =
                Value::Array(request.tools.iter().map(tool_spec_to_codex_tool).collect());
        }
        let turn = self.run_turn(&body, None, &cancel).await?;
        let finish_reason = turn.finish_reason.clone();
        Ok(ChatCompletionResponse {
            text: if turn.text.is_empty() {
                None
            } else {
                Some(turn.text)
            },
            tool_calls: turn.tool_calls,
            prompt_tokens: turn.prompt_tokens,
            completion_tokens: turn.completion_tokens,
            finish_reason,
        })
    }

    async fn chat_completion(
        &self,
        req: ChatRequest,
        on_delta: &(dyn Fn(String) + Send + Sync),
        cancel: &CancellationToken,
    ) -> Result<ChatCompletionOut, AiError> {
        let mut input = Vec::new();
        if !req.system.trim().is_empty() {
            input.push(developer_message_item(&req.system));
        }
        for m in &req.messages {
            match m.role.as_str() {
                "system" | "developer" => input.push(developer_message_item(&m.content)),
                "assistant" => {
                    if !m.content.is_empty() {
                        input.push(assistant_message_item(&m.content));
                    }
                    for tc in &m.tool_calls {
                        input.push(json!({
                            "type": "function_call",
                            "name": tc.name,
                            "arguments": tc.arguments.to_string(),
                            "call_id": tc.id,
                        }));
                    }
                }
                "tool" => {
                    input.push(json!({
                        "type": "function_call_output",
                        "call_id": m.tool_call_id.clone().unwrap_or_default(),
                        "output": m.content,
                    }));
                }
                _ => input.push(user_message_item(&m.content)),
            }
        }
        let mut body = self.base_body(input);
        if !req.tools.is_empty() {
            body["tools"] = Value::Array(req.tools.iter().map(tool_spec_to_codex_tool).collect());
        }
        // Codex backend requires SSE (`stream: true`) regardless of `req.stream`.
        let delta_cb = if req.stream { Some(on_delta) } else { None };
        let turn = self.run_turn(&body, delta_cb, cancel).await?;
        Ok(ChatCompletionOut {
            text: turn.text,
            tool_calls: turn.tool_calls,
            prompt_tokens: turn.prompt_tokens.unwrap_or(0),
            completion_tokens: turn.completion_tokens.unwrap_or(0),
            finish_reason: turn.finish_reason,
        })
    }
}
