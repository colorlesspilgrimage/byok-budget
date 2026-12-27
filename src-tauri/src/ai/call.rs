//! Shared pre-LLM-call policy enforcement: AI master switch, route resolution, SSRF-checked gateway
//! construction, per-provider privacy scopes, per-provider interactive semaphore permits, monthly
//! non-local cost caps, and usage audit logging (never prompt bodies).

use std::sync::Arc;
use std::time::Instant;

use tokio_util::sync::CancellationToken;

use crate::jobs::JobRunner;
use crate::secrets::SecretStore;

use super::categorize::record_usage_event;
use super::gateway::InferenceGateway;
use super::privacy::{load_privacy_scope, PrivacyScope};
use super::store::{
    build_gateway_for_provider, estimate_batch_cost_micros, get_provider_row, load_settings,
    month_non_local_spend_micros, resolve_route, AiSettings,
};
use super::AiError;

#[derive(Clone, Default)]
pub struct AiGatewayContext {
    /// Test/mock gateway override; production callers leave None so store builds the SSRF-checked adapter.
    pub gateway_override: Option<Arc<dyn InferenceGateway>>,
    /// Explicit provider id used for scope/usage lookup and semaphore key (optional override helper).
    pub provider_id: Option<String>,
    /// Overrides loopback/local determination (useful for testing cloud cost caps with mock gateways).
    pub is_local_override: Option<bool>,
    /// When set, LLM calls acquire the shared per-provider concurrency permit with interactive priority.
    pub jobs: Option<JobRunner>,
}

pub struct PreparedCall {
    pub gateway: Arc<dyn InferenceGateway>,
    pub provider_id: String,
    pub model: String,
    pub provider_kind: String,
    pub is_local: bool,
    pub scope: PrivacyScope,
    pub settings: AiSettings,
}

pub async fn prepare_ai_call(
    pool: &sqlx::SqlitePool,
    secrets: &dyn SecretStore,
    task: &str,
    ctx: &AiGatewayContext,
) -> Result<PreparedCall, AiError> {
    let settings = load_settings(pool).await?;
    if !settings.enabled {
        return Err(AiError::Disabled);
    }

    let route = resolve_route(pool, task).await?;
    if let Some(gw) = &ctx.gateway_override {
        let provider_id = ctx
            .provider_id
            .clone()
            .or_else(|| route.as_ref().map(|r| r.provider_id.clone()))
            .unwrap_or_else(|| "override-provider".to_string());
        let prow = get_provider_row(pool, &provider_id).await?;
        let model = prow
            .as_ref()
            .filter(|_| ctx.provider_id.is_none())
            .map(|_| gw.model().to_string())
            .or_else(|| {
                route
                    .as_ref()
                    .filter(|r| r.provider_id == provider_id)
                    .map(|r| r.model.clone())
            })
            .unwrap_or_else(|| gw.model().to_string());
        let provider_kind = prow
            .as_ref()
            .map(|r| r.kind.clone())
            .unwrap_or_else(|| gw.provider_kind().to_string());
        let scope = load_privacy_scope(pool, &provider_id).await?;
        let is_local = ctx.is_local_override.unwrap_or(true);
        return Ok(PreparedCall {
            gateway: Arc::clone(gw),
            provider_id,
            model,
            provider_kind,
            is_local,
            scope,
            settings,
        });
    }

    let route = route.ok_or_else(|| {
        AiError::Config(format!(
            "no model routed for {task}; configure a model in AI Settings"
        ))
    })?;
    let row = get_provider_row(pool, &route.provider_id)
        .await?
        .ok_or_else(|| AiError::Config(format!("provider {} not found", route.provider_id)))?;
    let built = build_gateway_for_provider(pool, secrets, &row, &route.model, true).await?;
    let scope = load_privacy_scope(pool, &row.id).await?;
    let is_local = ctx.is_local_override.unwrap_or(built.is_local);
    Ok(PreparedCall {
        gateway: built.gateway,
        provider_id: row.id,
        model: route.model,
        provider_kind: row.kind,
        is_local,
        scope,
        settings,
    })
}

/// Enforce the monthly cloud estimated-cost budget cap. Loopback/local endpoints are exempt.
pub async fn enforce_cost_cap(
    pool: &sqlx::SqlitePool,
    prep: &PreparedCall,
    est_prompt_tokens: u32,
    est_completion_tokens: u32,
) -> Result<(), AiError> {
    if prep.is_local {
        return Ok(());
    }
    if let Some(cap) = prep.settings.monthly_cost_cap_micros {
        let spend = month_non_local_spend_micros(pool).await?;
        let est_cost = estimate_batch_cost_micros(
            pool,
            &prep.provider_id,
            &prep.provider_kind,
            &prep.model,
            est_prompt_tokens,
            est_completion_tokens,
            false,
        )
        .await?;
        if spend >= cap || spend.saturating_add(est_cost) > cap {
            return Err(AiError::Config(
                "ai_cost_cap_exceeded: monthly non-local AI cost cap reached".to_string(),
            ));
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub async fn log_ai_usage(
    pool: &sqlx::SqlitePool,
    prep: &PreparedCall,
    task: &str,
    prompt_tokens: u32,
    completion_tokens: u32,
    item_count: i64,
    duration_ms: i64,
    status: &str,
) -> Result<i64, AiError> {
    let cost = estimate_batch_cost_micros(
        pool,
        &prep.provider_id,
        &prep.provider_kind,
        &prep.model,
        prompt_tokens,
        completion_tokens,
        prep.is_local,
    )
    .await?;
    record_usage_event(
        pool,
        &prep.provider_id,
        &prep.model,
        task,
        prompt_tokens,
        completion_tokens,
        cost,
        item_count,
        duration_ms,
        status,
        prep.is_local,
    )
    .await?;
    Ok(cost)
}

/// Run a non-streaming or streaming gateway future with cancellation safety and interactive permit.
pub async fn run_with_cancel_and_permit<F, T>(
    prep: &PreparedCall,
    jobs: Option<&JobRunner>,
    cancel: &CancellationToken,
    fut: F,
) -> Result<T, AiError>
where
    F: std::future::Future<Output = Result<T, AiError>>,
{
    let _permit = match jobs {
        Some(j) => Some(
            j.acquire_interactive_permit(&prep.provider_id, &prep.model, prep.is_local, cancel)
                .await?,
        ),
        None => None,
    };
    tokio::select! {
        _ = cancel.cancelled() => Err(AiError::Cancelled),
        r = fut => r,
    }
}

pub struct TimedResult<T> {
    pub result: Result<T, AiError>,
    pub duration_ms: i64,
}

pub async fn time_future<F, T>(fut: F) -> TimedResult<T>
where
    F: std::future::Future<Output = Result<T, AiError>>,
{
    let started = Instant::now();
    let result = fut.await;
    TimedResult {
        result,
        duration_ms: started.elapsed().as_millis() as i64,
    }
}
