//! Custom OpenAI-compatible adapter (Ollama, LM Studio, OpenRouter, vLLM, llama.cpp).
//! Implements the structured-output fallback ladder and one bounded repair retry.

use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use super::gateway::{build_structured_body, extract_openai_chat, ProviderRuntime};
use super::openai::openai_style_chat_completion;
use super::probe::run_models_probe;
use super::schema::{extract_balanced_json_object, schema_for_task, validate_json_against_schema};
use super::{
    AiError, ChatRequest, ChatTurnMessage, InferenceGateway, ProbeOptions, ProbeResult,
    StructuredResult,
};

pub struct OpenAiCompatibleGateway {
    pub runtime: ProviderRuntime,
    pub capabilities_context: Option<(sqlx::SqlitePool, String)>,
}

impl OpenAiCompatibleGateway {
    pub fn new(runtime: ProviderRuntime) -> Self {
        Self {
            runtime,
            capabilities_context: None,
        }
    }

    pub fn with_capability_sink(mut self, pool: sqlx::SqlitePool, provider_id: String) -> Self {
        self.capabilities_context = Some((pool, provider_id));
        self
    }

    async fn record_mode_capability(&self, mode: &str, ok: bool) {
        if let Some((pool, pid)) = &self.capabilities_context {
            let existing: Option<Option<String>> =
                sqlx::query_scalar("SELECT capabilities_json FROM ai_providers WHERE id = ?1")
                    .bind(pid)
                    .fetch_optional(pool)
                    .await
                    .ok()
                    .flatten();
            let mut v = existing
                .flatten()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .filter(|v| v.is_object())
                .unwrap_or_else(|| json!({}));
            v["structuredOutputMode"] = json!(mode);
            v["lastStructuredAttemptOk"] = json!(ok);
            let s = serde_json::to_string(&v).unwrap_or_else(|_| "{}".into());
            let _ = sqlx::query("UPDATE ai_providers SET capabilities_json = ?2 WHERE id = ?1")
                .bind(pid)
                .bind(s)
                .execute(pool)
                .await;
        }
    }

    pub fn preview_body(
        &self,
        task: &str,
        system_prompt: &str,
        payload: &Value,
        max_tokens: u32,
        mode: &str,
        include_schema: bool,
    ) -> Value {
        build_structured_body(
            "openai_compatible",
            &self.runtime.model,
            task,
            system_prompt,
            payload,
            max_tokens,
            mode,
            include_schema,
        )
    }

    pub fn endpoint_url(&self) -> String {
        super::gateway::endpoint_request_url("openai_compatible", &self.runtime.base_url)
    }

    #[allow(clippy::too_many_arguments)]
    async fn send_mode(
        &self,
        task: &str,
        system_prompt: &str,
        payload: &Value,
        max_output_tokens: u32,
        mode: &str,
        include_schema: bool,
        cancel: CancellationToken,
    ) -> Result<super::gateway::ProviderHttpResponse, AiError> {
        let body = build_structured_body(
            "openai_compatible",
            &self.runtime.model,
            task,
            system_prompt,
            payload,
            max_output_tokens,
            mode,
            include_schema,
        );
        self.runtime.post_json(&body, cancel).await
    }

    #[allow(clippy::too_many_arguments)]
    async fn repair_request(
        &self,
        task: &str,
        system_with_schema: &str,
        payload: &Value,
        bad_content: &str,
        validation_error: &str,
        mode: &str,
        max_output_tokens: u32,
        cancel: CancellationToken,
    ) -> Result<super::gateway::ProviderHttpResponse, AiError> {
        let bad_snippet: String = bad_content.chars().take(2048).collect();
        let err_summary: String = validation_error.chars().take(500).collect();
        let response_format = if mode == "json_object" {
            json!({ "type": "json_object" })
        } else {
            let schema = schema_for_task(task);
            json!({
                "type": "json_schema",
                "json_schema": { "name": super::gateway::sanitize_task_name(task), "strict": true, "schema": schema }
            })
        };
        let body = json!({
            "model": self.runtime.model,
            "max_tokens": max_output_tokens,
            "messages": [
                { "role": "system", "content": system_with_schema },
                { "role": "user", "content": super::privacy::untrusted_user_message(payload) },
                { "role": "assistant", "content": bad_snippet },
                { "role": "user", "content": format!(
                    "The previous JSON answer failed validation:\n{err_summary}\n\
                     Return ONLY a corrected JSON object conforming to the schema. No prose or markdown fences."
                ) },
            ],
            "response_format": response_format,
        });
        self.runtime.post_json(&body, cancel).await
    }

    fn extract_and_validate(&self, content: &str, schema: &Value) -> Result<Value, String> {
        let value = serde_json::from_str::<Value>(content.trim())
            .ok()
            .or_else(|| extract_balanced_json_object(content))
            .ok_or_else(|| "response text did not contain a JSON object".to_string())?;
        validate_json_against_schema(schema, &value).map(|_| value)
    }
}

#[async_trait::async_trait]
impl InferenceGateway for OpenAiCompatibleGateway {
    fn model(&self) -> &str {
        &self.runtime.model
    }

    fn provider_kind(&self) -> &str {
        "openai_compatible"
    }

    async fn probe(&self, opts: ProbeOptions) -> Result<ProbeResult, AiError> {
        let opts_run = opts.run_inference_test;
        let rt_clone = self.runtime.clone();
        Ok(
            run_models_probe(&self.runtime, opts_run, move || async move {
                let gw = OpenAiCompatibleGateway::new(rt_clone);
                gw.generate_structured(
                    "probe_ping",
                    "Reply with {\"ok\":true} only.",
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

        // Ladder 1: strict json_schema response_format.
        let first = self
            .send_mode(
                task,
                system_prompt,
                untrusted_json_payload,
                max_output_tokens,
                "json_schema",
                false,
                cancel.clone(),
            )
            .await;

        let mut active_mode = "json_schema".to_string();

        let first_resp = match first {
            Ok(r) => Some(r),
            Err(e) => {
                let unsupported = match &e {
                    AiError::Http { status, detail } => {
                        let d = detail.to_lowercase();
                        matches!(*status, 400 | 404 | 422)
                            && (d.contains("response_format")
                                || d.contains("response format")
                                || d.contains("schema")
                                || d.contains("unsupported")
                                || d.contains("unknown parameter")
                                || matches!(*status, 404 | 422))
                    }
                    _ => false,
                };
                if !unsupported {
                    return Err(e);
                }
                // Ladder 2: json_object + schema in system prompt.
                active_mode = "json_object".to_string();
                None
            }
        };

        let resp = match first_resp {
            Some(r) => r,
            None => {
                self.send_mode(
                    task,
                    system_prompt,
                    untrusted_json_payload,
                    max_output_tokens,
                    "json_object",
                    true,
                    cancel.clone(),
                )
                .await?
            }
        };

        let mut ext = extract_openai_chat(&resp.value)?;
        if ext.finish_reason.as_deref() == Some("length") {
            return Err(AiError::TruncatedOutput {
                prompt_tokens: ext.prompt_tokens.unwrap_or(0),
                completion_tokens: ext.completion_tokens.unwrap_or(0),
            });
        }
        if let Ok(value) = self.extract_and_validate(&ext.content, &schema) {
            self.record_mode_capability(&active_mode, true).await;
            return Ok(StructuredResult {
                value_json: value,
                prompt_tokens: ext.prompt_tokens,
                completion_tokens: ext.completion_tokens,
                finish_reason: ext.finish_reason.clone(),
                truncated: false,
            });
        }

        // Invalid (non-truncated) response on json_schema: step down to json_object + schema prompt once.
        if active_mode != "json_object" {
            active_mode = "json_object".to_string();
            let sys_with_schema = format!(
                "{system_prompt}\n\nJSON Schema the output MUST conform to:\n{}",
                serde_json::to_string(&schema).unwrap_or_default()
            );
            let r2 = self
                .send_mode(
                    task,
                    &sys_with_schema,
                    untrusted_json_payload,
                    max_output_tokens,
                    "json_object",
                    true,
                    cancel.clone(),
                )
                .await?;
            let ext2 = extract_openai_chat(&r2.value)?;
            if ext2.finish_reason.as_deref() == Some("length") {
                return Err(AiError::TruncatedOutput {
                    prompt_tokens: ext2.prompt_tokens.unwrap_or(0),
                    completion_tokens: ext2.completion_tokens.unwrap_or(0),
                });
            }
            if let Ok(value) = self.extract_and_validate(&ext2.content, &schema) {
                self.record_mode_capability(&active_mode, true).await;
                return Ok(StructuredResult {
                    value_json: value,
                    prompt_tokens: ext2.prompt_tokens,
                    completion_tokens: ext2.completion_tokens,
                    finish_reason: ext2.finish_reason.clone(),
                    truncated: false,
                });
            }
            ext = ext2;
        }

        // Length-truncated invalid JSON is not fixable by JSON repair without smaller batch context.
        if ext.finish_reason.as_deref() == Some("length") {
            return Err(AiError::TruncatedOutput {
                prompt_tokens: ext.prompt_tokens.unwrap_or(0),
                completion_tokens: ext.completion_tokens.unwrap_or(0),
            });
        }

        let system_with_schema = format!(
            "{system_prompt}\n\nJSON Schema the output MUST conform to:\n{}",
            serde_json::to_string(&schema).unwrap_or_default()
        );
        let first_err = self
            .extract_and_validate(&ext.content, &schema)
            .err()
            .unwrap_or_else(|| "invalid output".to_string());

        // Ladder 4: exactly ONE repair retry with validation summary + bounded bad snippet.
        let repair_resp = self
            .repair_request(
                task,
                &system_with_schema,
                untrusted_json_payload,
                &ext.content,
                &first_err,
                &active_mode,
                max_output_tokens,
                cancel,
            )
            .await
            .map_err(|e| AiError::StructuredOutputFailed {
                detail: format!(
                    "repair request failed: {}",
                    self.runtime.sanitize_error_text(&e.to_string(), 300)
                ),
            })?;
        let repair_ext = extract_openai_chat(&repair_resp.value)?;
        if repair_ext.finish_reason.as_deref() == Some("length") {
            return Err(AiError::TruncatedOutput {
                prompt_tokens: ext
                    .prompt_tokens
                    .unwrap_or(0)
                    .saturating_add(repair_ext.prompt_tokens.unwrap_or(0)),
                completion_tokens: ext
                    .completion_tokens
                    .unwrap_or(0)
                    .saturating_add(repair_ext.completion_tokens.unwrap_or(0)),
            });
        }
        match self.extract_and_validate(&repair_ext.content, &schema) {
            Ok(value) => {
                self.record_mode_capability(&active_mode, true).await;
                Ok(StructuredResult {
                    value_json: value,
                    prompt_tokens: ext
                        .prompt_tokens
                        .and_then(|a| repair_ext.prompt_tokens.map(|b| a.saturating_add(b))),
                    completion_tokens: ext
                        .completion_tokens
                        .and_then(|a| repair_ext.completion_tokens.map(|b| a.saturating_add(b))),
                    finish_reason: repair_ext.finish_reason,
                    truncated: false,
                })
            }
            Err(second_err) => {
                self.record_mode_capability(&active_mode, false).await;
                Err(AiError::StructuredOutputFailed {
                    detail: format!(
                        "after json_schema -> json_object -> repair ladder: first error [{first_err}], repair error [{second_err}]"
                    ),
                })
            }
        }
    }

    async fn complete_with_tools(
        &self,
        request: super::ChatCompletionRequest,
        cancel: CancellationToken,
    ) -> Result<super::ChatCompletionResponse, AiError> {
        let mut system_parts = Vec::new();
        let mut messages = Vec::with_capacity(request.messages.len());
        for m in request.messages {
            if m.role == "system" {
                system_parts.push(m.content);
            } else {
                messages.push(ChatTurnMessage {
                    role: m.role,
                    content: m.content,
                    tool_calls: Vec::new(),
                    tool_call_id: None,
                });
            }
        }
        let out = self
            .chat_completion(
                ChatRequest {
                    system: system_parts.join("\n"),
                    messages,
                    tools: request.tools,
                    max_output_tokens: request.max_output_tokens.unwrap_or(1024),
                    stream: false,
                },
                &|_| {},
                &cancel,
            )
            .await?;
        Ok(super::ChatCompletionResponse {
            text: if out.text.is_empty() {
                None
            } else {
                Some(out.text)
            },
            tool_calls: out.tool_calls,
            prompt_tokens: Some(out.prompt_tokens),
            completion_tokens: Some(out.completion_tokens),
            finish_reason: out.finish_reason,
        })
    }

    async fn chat_completion(
        &self,
        req: ChatRequest,
        on_delta: &(dyn Fn(String) + Send + Sync),
        cancel: &CancellationToken,
    ) -> Result<super::ChatCompletionOut, AiError> {
        openai_style_chat_completion(&self.runtime, req, on_delta, cancel).await
    }
}
