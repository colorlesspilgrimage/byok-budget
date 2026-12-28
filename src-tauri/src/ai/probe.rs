//! Capability prober for LLM endpoints. Only invoked on explicit user Test Connection requests.

use std::future::Future;
use std::time::Instant;

use serde_json::Value;
use tokio_util::sync::CancellationToken;

use super::gateway::{models_request_url, ProviderRuntime};
use super::ProbeResult;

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
