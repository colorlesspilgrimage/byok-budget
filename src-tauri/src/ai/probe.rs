//! Capability prober for LLM endpoints. Only invoked on explicit user Test Connection requests.

use std::future::Future;
use std::time::Instant;

use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use crate::commands::core::CommandError;
use crate::ledger::now_iso;
use crate::state::AppState;

use super::gateway::{models_request_url, ProviderRuntime};
use super::oauth_refresh::ensure_fresh_oauth_token;
use super::ssrf::validate_llm_base_url_with_options;
use super::store::{build_gateway_with_explicit_key, get_provider_row, load_settings};
use super::{api_key_secret_name, AiError, ProbeOptions, ProbeResult};

pub async fn run_models_probe<F, Fut>(
    rt: &ProviderRuntime,
    run_inference_test: bool,
    ping: F,
) -> ProbeResult
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<(), super::AiError>>,
{
    let start = Instant::now();
    let url = models_request_url(&rt.kind, &rt.base_url);
    let mut models_found = Vec::new();
    let models_status: u16;

    let models_res = tokio::time::timeout(
        std::time::Duration::from_secs(15),
        rt.get_json(&url, CancellationToken::new()),
    )
    .await;

    match models_res {
        Ok(Ok((status, body, _))) if (200..300).contains(&status) => {
            models_status = status;
            if let Some(arr) = body
                .as_ref()
                .and_then(|b| b.get("data"))
                .and_then(Value::as_array)
            {
                for item in arr {
                    if let Some(id) = item.get("id").and_then(Value::as_str) {
                        models_found.push(id.to_string());
                    } else if let Some(id) = item.as_str() {
                        models_found.push(id.to_string());
                    }
                }
            }
            models_found.sort();
            models_found.dedup();
        }
        Ok(Ok((status, _, _detail))) if matches!(status, 401 | 403) => {
            // Subscription OAuth tokens can be scoped for inference only (no /models permission).
            // When an inference ping is requested, verify with a real call before declaring auth failure.
            if run_inference_test {
                return match ping().await {
                    Ok(()) => ProbeResult {
                        reachable: true,
                        models_found: Vec::new(),
                        supports_structured_output: true,
                        supports_tools: true,
                        supports_vision: false,
                        latency_ms: start.elapsed().as_millis() as u64,
                        detail: format!(
                            "/models restricted (HTTP {status}); structured-output inference ping passed."
                        ),
                    },
                    Err(e) => ProbeResult {
                        reachable: false,
                        models_found: Vec::new(),
                        supports_structured_output: false,
                        supports_tools: false,
                        supports_vision: false,
                        latency_ms: start.elapsed().as_millis() as u64,
                        detail: format!(
                            "Authentication failed (HTTP {status} on /models; inference test: {}). Check the API key or subscription token.",
                            rt.sanitize_error_text(&e.to_string(), 140)
                        ),
                    },
                };
            }
            return ProbeResult {
                reachable: false,
                models_found: Vec::new(),
                supports_structured_output: false,
                supports_tools: false,
                supports_vision: false,
                latency_ms: start.elapsed().as_millis() as u64,
                detail: format!(
                    "Authentication failed (HTTP {status}). Check the saved API key or token."
                ),
            };
        }
        Ok(Ok((status, _, detail))) => {
            models_status = status;
            tracing::debug!(provider_kind = %rt.kind, status, detail = %rt.sanitize_error_text(&detail, 80), "LLM /models endpoint non-OK");
        }
        Ok(Err(e)) => {
            let msg = rt.sanitize_error_text(&e.to_string(), 220);
            return ProbeResult {
                reachable: false,
                models_found: Vec::new(),
                supports_structured_output: false,
                supports_tools: false,
                supports_vision: false,
                latency_ms: start.elapsed().as_millis() as u64,
                detail: format!("Could not reach endpoint: {msg}"),
            };
        }
        Err(_) => {
            return ProbeResult {
                reachable: false,
                models_found: Vec::new(),
                supports_structured_output: false,
                supports_tools: false,
                supports_vision: false,
                latency_ms: start.elapsed().as_millis() as u64,
                detail: "Timed out probing /models endpoint".to_string(),
            };
        }
    }

    let supports_structured_output =
        if run_inference_test || matches!(models_status, 400 | 404 | 405 | 422) {
            ping().await.is_ok()
        } else {
            // Without a tiny inference ping, structured support is unknown/false unless /models listed models.
            !models_found.is_empty() || models_status == 200
        };
    let latency_ms = start.elapsed().as_millis() as u64;
    let supports_tools = supports_structured_output;
    let detail = if models_status == 200 {
        format!(
            "Connected; found {} model(s); structured-output ping {}.",
            models_found.len(),
            if run_inference_test {
                if supports_structured_output {
                    "passed"
                } else {
                    "failed"
                }
            } else {
                "not run"
            }
        )
    } else {
        format!(
            "/models returned HTTP {models_status}; tiny structured-output ping {}.",
            if supports_structured_output {
                "succeeded"
            } else {
                "failed"
            }
        )
    };

    let supports_vision = rt.probe_vision_hint(&models_found);
    ProbeResult {
        reachable: true,
        models_found,
        supports_structured_output,
        supports_tools,
        supports_vision,
        latency_ms,
        detail,
    }
}

// ---------------------------------------------------------------------------
// Test-connection probe (command helper)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Probe (explicit user click allowed even when master switch is OFF)
// ---------------------------------------------------------------------------

pub async fn ai_probe_provider_inner(
    state: &AppState,
    provider_id: &str,
    model: Option<String>,
    opts: Option<ProbeOptions>,
) -> Result<ProbeResult, CommandError> {
    let pool = state.db.pool();
    let row = get_provider_row(pool, provider_id)
        .await?
        .ok_or_else(|| AiError::Config("provider not found".into()))?;
    let opts = opts.unwrap_or_default();
    let probe_model = model
        .filter(|m| !m.trim().is_empty())
        .or_else(|| {
            row.capabilities_json
                .as_deref()
                .and_then(|s| serde_json::from_str::<Value>(s).ok())
                .and_then(|v| {
                    v.get("probeModel")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
        })
        .filter(|m| {
            !(crate::ai::codex_responses::is_codex_oauth(&row.kind, &row.auth_mode)
                && m == "gpt-4o-mini")
        })
        .unwrap_or_else(|| {
            if crate::ai::codex_responses::is_codex_oauth(&row.kind, &row.auth_mode) {
                crate::ai::codex_responses::CODEX_DEFAULT_MODEL.to_string()
            } else {
                match row.kind.as_str() {
                    "openai" => "gpt-4o-mini".to_string(),
                    "anthropic" => "claude-3-5-haiku-latest".to_string(),
                    _ => "llama3.1".to_string(),
                }
            }
        });

    let settings = load_settings(pool).await?;
    let endpoint = validate_llm_base_url_with_options(
        &row.base_url,
        row.allow_private_network != 0,
        settings.local_only_mode,
    )
    .await?;

    if opts
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .is_none()
    {
        // Probe with the current stored credential (refreshing linked OAuth token first if near expiry).
        ensure_fresh_oauth_token(pool, state.secrets.store(), &row, false).await?;
    }
    let stored_key = state
        .secrets
        .store()
        .get_secret(&api_key_secret_name(provider_id))?
        .filter(|k| !k.is_empty());
    let api_key = opts
        .api_key
        .clone()
        .filter(|k| !k.is_empty())
        .or(stored_key);

    // For probe without master switch, construct gateway directly (bypass master switch intentionally).
    let built =
        build_gateway_with_explicit_key(&row, &probe_model, endpoint.clone(), api_key, pool)?;
    let result = built.gateway.probe(opts).await?;
    let mut caps = row
        .capabilities_json
        .as_deref()
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
        .filter(|v| v.is_object())
        .unwrap_or_else(|| json!({}));
    caps["reachable"] = json!(result.reachable);
    caps["supportsStructuredOutput"] = json!(result.supports_structured_output);
    caps["supportsTools"] = json!(result.supports_tools);
    caps["supportsVision"] = json!(result.supports_vision);
    caps["probeModel"] = json!(probe_model);
    caps["modelsFound"] = json!(result.models_found.iter().take(200).collect::<Vec<_>>());
    sqlx::query("UPDATE ai_providers SET capabilities_json = ?1, probed_at = ?2, updated_at = ?3 WHERE id = ?4")
        .bind(caps.to_string())
        .bind(now_iso())
        .bind(now_iso())
        .bind(provider_id)
        .execute(pool)
        .await?;
    Ok(result)
}
