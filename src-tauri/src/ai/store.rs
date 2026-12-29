//! SQLite persistence for AI providers, settings, and routing, plus safe gateway construction.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{FromRow, SqlitePool};

use crate::commands::core::CommandError;
use crate::jobs::{get_job, list_jobs, JobRow};
use crate::ledger::{new_id, now_iso};
use crate::secrets::SecretStore;
use crate::state::AppState;

use super::anthropic::AnthropicGateway;
use super::categorize::{
    accept_suggestions_tx, list_suggestions, reject_suggestions_tx, reset_dismissals_tx,
    review_counts, AcceptSuggestionsInput, AcceptSuggestionsResult, AiReviewCounts,
    AiSuggestionItem, CategorizeRunOptions,
};
use super::gateway::InferenceGateway;
use super::oauth_refresh::ensure_fresh_oauth_token;
use super::openai::OpenAiGateway;
use super::openai_compat::OpenAiCompatibleGateway;
use super::pricing::{estimate_cost_micros, list_model_prices, lookup_price, ModelPrice};
use super::privacy::{load_privacy_scope, PrivacyScope};
use super::ssrf::{
    build_pinned_client, validate_base_url_syntax, validate_llm_base_url_with_options,
};
use super::{api_key_secret_name, oauth_refresh_token_secret_name, AiError};

#[derive(Debug, Clone)]
pub struct AiProviderRow {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub base_url: String,
    pub allow_private_network: i64,
    pub context_window: i64,
    pub auth_mode: String,
    pub oauth_source: Option<String>,
    pub oauth_expires_at: Option<String>,
    pub oauth_refresh_error: Option<String>,
    pub oauth_account_id: Option<String>,
    pub key_last4: Option<String>,
    pub capabilities_json: Option<String>,
    pub probed_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl<'r> FromRow<'r, sqlx::sqlite::SqliteRow> for AiProviderRow {
    fn from_row(row: &'r sqlx::sqlite::SqliteRow) -> Result<Self, sqlx::Error> {
        use sqlx::Row;
        Ok(Self {
            id: row.try_get("id")?,
            kind: row.try_get("kind")?,
            name: row.try_get("name")?,
            base_url: row.try_get("base_url")?,
            allow_private_network: row.try_get("allow_private_network")?,
            context_window: row.try_get("context_window")?,
            auth_mode: row.try_get("auth_mode")?,
            oauth_source: row.try_get("oauth_source")?,
            oauth_expires_at: row.try_get("oauth_expires_at")?,
            oauth_refresh_error: row.try_get("oauth_refresh_error")?,
            oauth_account_id: row.try_get("oauth_account_id")?,
            key_last4: row.try_get("key_last4")?,
            capabilities_json: row.try_get("capabilities_json")?,
            probed_at: row.try_get("probed_at")?,
            created_at: row.try_get("created_at")?,
            updated_at: row.try_get("updated_at")?,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiProviderView {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub base_url: String,
    pub allow_private_network: bool,
    pub context_window: i64,
    pub auth_mode: String,
    pub has_key: bool,
    pub has_refresh_token: bool,
    pub oauth_source: Option<String>,
    pub oauth_expires_at: Option<String>,
    pub auto_refresh_error: Option<String>,
    pub key_last4: Option<String>,
    pub capabilities: Option<Value>,
    pub probed_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl AiProviderView {
    pub fn from_row(row: &AiProviderRow, has_key: bool, has_refresh_token: bool) -> Self {
        Self {
            has_refresh_token,
            oauth_source: row.oauth_source.clone(),
            oauth_expires_at: row.oauth_expires_at.clone(),
            auto_refresh_error: row.oauth_refresh_error.clone(),
            id: row.id.clone(),
            kind: row.kind.clone(),
            name: row.name.clone(),
            base_url: row.base_url.clone(),
            allow_private_network: row.allow_private_network != 0,
            context_window: row.context_window,
            auth_mode: row.auth_mode.clone(),
            has_key,
            key_last4: row.key_last4.clone(),
            capabilities: row
                .capabilities_json
                .as_deref()
                .and_then(|s| serde_json::from_str::<Value>(s).ok()),
            probed_at: row.probed_at.clone(),
            created_at: row.created_at.clone(),
            updated_at: row.updated_at.clone(),
        }
    }
}

pub const PROVIDER_COLS: &str = "id, kind, name, base_url, allow_private_network, context_window, auth_mode, oauth_source, oauth_expires_at, oauth_refresh_error, oauth_account_id, key_last4, capabilities_json, probed_at, created_at, updated_at";

pub async fn get_provider_row(
    pool: &SqlitePool,
    id: &str,
) -> Result<Option<AiProviderRow>, sqlx::Error> {
    sqlx::query_as::<_, AiProviderRow>(&format!(
        "SELECT {PROVIDER_COLS} FROM ai_providers WHERE id = ?1"
    ))
    .bind(id)
    .fetch_optional(pool)
    .await
}

pub async fn list_provider_rows(pool: &SqlitePool) -> Result<Vec<AiProviderRow>, sqlx::Error> {
    sqlx::query_as::<_, AiProviderRow>(&format!(
        "SELECT {PROVIDER_COLS} FROM ai_providers ORDER BY created_at ASC, id ASC"
    ))
    .fetch_all(pool)
    .await
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiSettings {
    pub enabled: bool,
    pub local_only_mode: bool,
    pub categorize_enabled: bool,
    pub auto_apply_enabled: bool,
    pub auto_apply_threshold: f64,
    pub monthly_cost_cap_micros: Option<i64>,
    pub allow_amount_rounding: bool,
    pub default_max_concurrency_cloud: i64,
    pub default_max_concurrency_local: i64,
    pub default_provider_id: Option<String>,
    pub default_model: Option<String>,
}

#[derive(Debug, Clone, FromRow)]
struct AiSettingsRow {
    enabled: i64,
    local_only_mode: i64,
    categorize_enabled: i64,
    auto_apply_enabled: i64,
    auto_apply_threshold: f64,
    monthly_cost_cap_micros: Option<i64>,
    allow_amount_rounding: i64,
    default_max_concurrency_cloud: i64,
    default_max_concurrency_local: i64,
    default_provider_id: Option<String>,
    default_model: Option<String>,
}

impl From<AiSettingsRow> for AiSettings {
    fn from(r: AiSettingsRow) -> Self {
        Self {
            // Core AI: never toggleable. Stored flag is forced to 1 by migration 0008 and triggers.
            enabled: {
                let _ = r.enabled;
                true
            },
            local_only_mode: r.local_only_mode != 0,
            categorize_enabled: {
                let _ = r.categorize_enabled;
                true
            },
            auto_apply_enabled: r.auto_apply_enabled != 0,
            auto_apply_threshold: r.auto_apply_threshold,
            monthly_cost_cap_micros: r.monthly_cost_cap_micros,
            allow_amount_rounding: r.allow_amount_rounding != 0,
            default_max_concurrency_cloud: r.default_max_concurrency_cloud,
            default_max_concurrency_local: r.default_max_concurrency_local,
            default_provider_id: r.default_provider_id,
            default_model: r.default_model,
        }
    }
}

pub async fn load_settings(pool: &SqlitePool) -> Result<AiSettings, sqlx::Error> {
    let row = sqlx::query_as::<_, AiSettingsRow>(
        "SELECT enabled, local_only_mode, categorize_enabled, auto_apply_enabled, auto_apply_threshold, \
         monthly_cost_cap_micros, allow_amount_rounding, default_max_concurrency_cloud, default_max_concurrency_local, \
         default_provider_id, default_model FROM ai_settings WHERE id = 1",
    )
    .fetch_optional(pool)
    .await?;
    Ok(row.map(AiSettings::from).unwrap_or(AiSettings {
        enabled: true,
        local_only_mode: false,
        categorize_enabled: true,
        auto_apply_enabled: false,
        auto_apply_threshold: 0.90,
        monthly_cost_cap_micros: Some(5_000_000),
        allow_amount_rounding: false,
        default_max_concurrency_cloud: 3,
        default_max_concurrency_local: 1,
        default_provider_id: None,
        default_model: None,
    }))
}

fn deserialize_double_option<'de, D, T>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiSettingsPatch {
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub local_only_mode: Option<bool>,
    #[serde(default)]
    pub categorize_enabled: Option<bool>,
    #[serde(default)]
    pub auto_apply_enabled: Option<bool>,
    #[serde(default)]
    pub auto_apply_threshold: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub monthly_cost_cap_micros: Option<Option<i64>>,
    #[serde(default)]
    pub allow_amount_rounding: Option<bool>,
    #[serde(default)]
    pub default_max_concurrency_cloud: Option<i64>,
    #[serde(default)]
    pub default_max_concurrency_local: Option<i64>,
    #[serde(default)]
    pub default_provider_id: Option<Option<String>>,
    #[serde(default)]
    pub default_model: Option<Option<String>>,
}

pub async fn update_settings(
    pool: &SqlitePool,
    patch: AiSettingsPatch,
) -> Result<AiSettings, AiError> {
    let mut cur = load_settings(pool).await?;
    if patch.enabled == Some(false) || patch.categorize_enabled == Some(false) {
        return Err(AiError::Config(
            "AI is a core feature and cannot be disabled".into(),
        ));
    }
    cur.enabled = true;
    if let Some(v) = patch.local_only_mode {
        cur.local_only_mode = v;
    }
    cur.categorize_enabled = true;
    if let Some(v) = patch.auto_apply_enabled {
        cur.auto_apply_enabled = v;
    }
    if let Some(v) = patch.auto_apply_threshold {
        if !v.is_finite() || !(0.0..=1.0).contains(&v) {
            return Err(AiError::Config(
                "auto_apply_threshold must be between 0 and 1".into(),
            ));
        }
        cur.auto_apply_threshold = v;
    }
    if let Some(v) = patch.monthly_cost_cap_micros {
        if v.is_some_and(|n| n < 0) {
            return Err(AiError::Config(
                "monthly_cost_cap_micros must be >= 0 or null".into(),
            ));
        }
        cur.monthly_cost_cap_micros = v;
    }
    if let Some(v) = patch.allow_amount_rounding {
        cur.allow_amount_rounding = v;
    }
    if let Some(v) = patch.default_max_concurrency_cloud {
        if !(1..=32).contains(&v) {
            return Err(AiError::Config(
                "default_max_concurrency_cloud must be 1..=32".into(),
            ));
        }
        cur.default_max_concurrency_cloud = v;
    }
    if let Some(v) = patch.default_max_concurrency_local {
        if !(1..=32).contains(&v) {
            return Err(AiError::Config(
                "default_max_concurrency_local must be 1..=32".into(),
            ));
        }
        cur.default_max_concurrency_local = v;
    }
    if let Some(v) = patch.default_provider_id {
        if let Some(pid) = &v {
            if get_provider_row(pool, pid).await?.is_none() {
                return Err(AiError::Config(format!("default provider {pid} not found")));
            }
        }
        cur.default_provider_id = v;
    }
    if let Some(v) = patch.default_model {
        cur.default_model = v.and_then(|s| {
            let t = s.trim().to_string();
            if t.is_empty() {
                None
            } else {
                Some(t)
            }
        });
    }

    sqlx::query(
        "UPDATE ai_settings SET enabled=?1, local_only_mode=?2, categorize_enabled=?3, auto_apply_enabled=?4, \
         auto_apply_threshold=?5, monthly_cost_cap_micros=?6, allow_amount_rounding=?7, default_max_concurrency_cloud=?8, \
         default_max_concurrency_local=?9, default_provider_id=?10, default_model=?11, updated_at=?12 WHERE id = 1",
    )
    .bind(i64::from(cur.enabled))
    .bind(i64::from(cur.local_only_mode))
    .bind(i64::from(cur.categorize_enabled))
    .bind(i64::from(cur.auto_apply_enabled))
    .bind(cur.auto_apply_threshold)
    .bind(cur.monthly_cost_cap_micros)
    .bind(i64::from(cur.allow_amount_rounding))
    .bind(cur.default_max_concurrency_cloud)
    .bind(cur.default_max_concurrency_local)
    .bind(&cur.default_provider_id)
    .bind(&cur.default_model)
    .bind(crate::ledger::now_iso())
    .execute(pool)
    .await?;
    Ok(cur)
}

#[derive(Debug, Clone)]
pub struct ResolvedRoute {
    pub provider_id: String,
    pub model: String,
}

pub async fn resolve_route(
    pool: &SqlitePool,
    task: &str,
) -> Result<Option<ResolvedRoute>, sqlx::Error> {
    if let Some((pid, model)) = sqlx::query_as::<_, (String, String)>(
        "SELECT provider_id, model FROM ai_routing WHERE task = ?1",
    )
    .bind(task)
    .fetch_optional(pool)
    .await?
    {
        return Ok(Some(ResolvedRoute {
            provider_id: pid,
            model,
        }));
    }
    let settings = load_settings(pool).await?;
    Ok(settings
        .default_provider_id
        .zip(settings.default_model)
        .map(|(provider_id, model)| ResolvedRoute { provider_id, model }))
}

pub struct BuiltGateway {
    pub gateway: Arc<dyn InferenceGateway>,
    pub is_local: bool,
    pub base_url: String,
    pub endpoint_url: String,
}

pub async fn build_gateway_for_provider(
    pool: &SqlitePool,
    secrets: &dyn SecretStore,
    row: &AiProviderRow,
    model: &str,
) -> Result<BuiltGateway, AiError> {
    let settings = load_settings(pool).await?;
    if model.trim().is_empty() {
        return Err(AiError::Config("model name must not be empty".into()));
    }
    let endpoint = validate_llm_base_url_with_options(
        &row.base_url,
        row.allow_private_network != 0,
        settings.local_only_mode,
    )
    .await?;
    // Refresh linked subscription OAuth tokens automatically before they expire.
    // Terminal refresh failures surface immediately as AiError::Auth (workspace lockout);
    // transient network failures return Ok(None) so the stored token is still attempted.
    ensure_fresh_oauth_token(pool, secrets, row, false).await?;
    let secret_name = api_key_secret_name(&row.id);
    let mut api_key = secrets.get_secret(&secret_name)?.filter(|k| !k.is_empty());
    if api_key.is_none() {
        if endpoint.is_loopback {
            // Local loopback servers (Ollama, LM Studio) accept any bearer token.
            api_key = Some("local-llm".to_string());
        } else {
            return Err(AiError::Auth(
                "AI credential missing — configure an API key or subscription token in Settings"
                    .into(),
            ));
        }
    }

    build_gateway_with_explicit_key(row, model, endpoint, api_key, pool)
}

pub fn build_gateway_with_explicit_key(
    row: &AiProviderRow,
    model: &str,
    endpoint: super::ssrf::ValidatedEndpoint,
    api_key: Option<String>,
    pool: &SqlitePool,
) -> Result<BuiltGateway, AiError> {
    let client = build_pinned_client(&endpoint, endpoint.is_local)?;
    if crate::ai::codex_responses::is_codex_oauth(&row.kind, &row.auth_mode) {
        let runtime = super::gateway::ProviderRuntime {
            kind: row.kind.clone(),
            auth_mode: row.auth_mode.clone(),
            base_url: endpoint.normalized_url.clone(),
            model: model.trim().to_string(),
            api_key,
            client,
            is_local: endpoint.is_local,
        };
        return Ok(BuiltGateway {
            gateway: Arc::new(crate::ai::codex_responses::CodexResponsesGateway::new(
                runtime,
                row.oauth_account_id.clone(),
            )),
            is_local: endpoint.is_local,
            base_url: endpoint.normalized_url.clone(),
            endpoint_url: format!(
                "{}/responses",
                endpoint.normalized_url.trim_end_matches('/')
            ),
        });
    }
    let gateway: Arc<dyn InferenceGateway> = match row.kind.as_str() {
        "openai" => Arc::new(OpenAiGateway::new(super::gateway::ProviderRuntime {
            kind: row.kind.clone(),
            auth_mode: row.auth_mode.clone(),
            base_url: endpoint.normalized_url.clone(),
            model: model.trim().to_string(),
            api_key,
            client,
            is_local: endpoint.is_local,
        })),
        "anthropic" => Arc::new(AnthropicGateway::new(super::gateway::ProviderRuntime {
            kind: row.kind.clone(),
            auth_mode: row.auth_mode.clone(),
            base_url: endpoint.normalized_url.clone(),
            model: model.trim().to_string(),
            api_key,
            client,
            is_local: endpoint.is_local,
        })),
        "openai_compatible" => Arc::new(
            OpenAiCompatibleGateway::new(super::gateway::ProviderRuntime {
                kind: row.kind.clone(),
                auth_mode: row.auth_mode.clone(),
                base_url: endpoint.normalized_url.clone(),
                model: model.trim().to_string(),
                api_key,
                client,
                is_local: endpoint.is_local,
            })
            .with_capability_sink(pool.clone(), row.id.clone()),
        ),
        other => {
            return Err(AiError::Config(format!(
                "unsupported provider kind '{other}'"
            )))
        }
    };
    Ok(BuiltGateway {
        endpoint_url: super::gateway::endpoint_request_url(&row.kind, &endpoint.normalized_url),
        gateway,
        is_local: endpoint.is_local,
        base_url: endpoint.normalized_url,
    })
}

pub fn current_month_utc() -> String {
    chrono::Utc::now().format("%Y-%m").to_string()
}

pub async fn month_non_local_spend_micros(pool: &SqlitePool) -> Result<i64, sqlx::Error> {
    let month = current_month_utc();
    let sum: Option<i64> = sqlx::query_scalar(
        "SELECT SUM(estimated_cost_micros) FROM ai_usage_events WHERE is_local = 0 AND substr(created_at, 1, 7) = ?1",
    )
    .bind(month)
    .fetch_one(pool)
    .await?;
    Ok(sum.unwrap_or(0))
}

pub async fn estimate_batch_cost_micros(
    pool: &SqlitePool,
    provider_id: &str,
    provider_kind: &str,
    model: &str,
    prompt_tokens: u32,
    completion_tokens: u32,
    is_local: bool,
) -> Result<i64, sqlx::Error> {
    if is_local {
        return Ok(0);
    }
    let price = lookup_price(pool, provider_id, provider_kind, model).await?;
    Ok(match price {
        Some((i, o)) => estimate_cost_micros(i, o, prompt_tokens, completion_tokens),
        None => 0,
    })
}

// ---------------------------------------------------------------------------
// Provider/settings/routing/privacy-scope/usage/job command helpers
// ---------------------------------------------------------------------------

pub const ROUTING_TASKS: [&str; 5] = [
    "categorize",
    "merchant_clean",
    "budget_plan",
    "chat",
    "csv_map",
];

fn default_base_url(kind: &str) -> &'static str {
    match kind {
        "openai" => "https://api.openai.com/v1",
        "anthropic" => "https://api.anthropic.com",
        _ => "http://127.0.0.1:11434/v1",
    }
}

fn compute_key_last4(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    let start = chars.len().saturating_sub(4);
    chars[start..].iter().collect()
}

async fn provider_view(state: &AppState, row: &AiProviderRow) -> Result<AiProviderView, AiError> {
    let has_key = state
        .secrets
        .store()
        .has_secret(&api_key_secret_name(&row.id))?
        || row.key_last4.is_some();
    let has_refresh_token = state
        .secrets
        .store()
        .has_secret(&oauth_refresh_token_secret_name(&row.id))
        .unwrap_or(false);
    Ok(AiProviderView::from_row(row, has_key, has_refresh_token))
}
// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

pub async fn ai_get_settings_inner(state: &AppState) -> Result<AiSettings, CommandError> {
    Ok(load_settings(state.db.pool()).await?)
}

pub async fn ai_update_settings_inner(
    state: &AppState,
    patch: AiSettingsPatch,
) -> Result<AiSettings, CommandError> {
    let updated = update_settings(state.db.pool(), patch).await?;
    state.jobs.wake();
    Ok(updated)
}

// ---------------------------------------------------------------------------
// Providers + API keys
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertProviderInput {
    #[serde(default)]
    pub id: Option<String>,
    pub kind: String,
    pub name: String,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub allow_private_network: Option<bool>,
    #[serde(default)]
    pub context_window: Option<i64>,
    #[serde(default)]
    pub auth_mode: Option<String>,
}

pub async fn ai_list_providers_inner(
    state: &AppState,
) -> Result<Vec<AiProviderView>, CommandError> {
    let rows = list_provider_rows(state.db.pool()).await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in &rows {
        out.push(provider_view(state, r).await?);
    }
    Ok(out)
}

pub async fn ai_upsert_provider_inner(
    state: &AppState,
    input: UpsertProviderInput,
) -> Result<AiProviderView, CommandError> {
    if let Some(am) = &input.auth_mode {
        if am != "api_key" && am != "oauth" {
            return Err(AiError::Config("authMode must be api_key or oauth".into()).into());
        }
    }
    if !matches!(
        input.kind.as_str(),
        "openai" | "anthropic" | "openai_compatible"
    ) {
        return Err(
            AiError::Config("kind must be openai, anthropic, or openai_compatible".into()).into(),
        );
    }
    let name = input.name.trim().to_string();
    if name.is_empty() {
        return Err(AiError::Config("provider name must not be empty".into()).into());
    }
    let raw_base = input
        .base_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| default_base_url(&input.kind).to_string());
    let (_, normalized) = validate_base_url_syntax(&raw_base)?;

    let context_window = input
        .context_window
        .unwrap_or(32_768)
        .clamp(1024, 2_000_000);
    let allow_private = i64::from(input.allow_private_network.unwrap_or(false));
    let pool = state.db.pool();
    let now = now_iso();

    let existing_id: Option<String> = match &input.id {
        Some(id) => {
            let found: Option<String> =
                sqlx::query_scalar("SELECT id FROM ai_providers WHERE id = ?1")
                    .bind(id)
                    .fetch_optional(pool)
                    .await?;
            found
        }
        None => None,
    };

    let id = existing_id.clone().unwrap_or_else(new_id);
    let auth_mode: String = match input.auth_mode.clone() {
        Some(m) => m,
        None => match &existing_id {
            Some(eid) => {
                sqlx::query_scalar::<_, String>("SELECT auth_mode FROM ai_providers WHERE id = ?1")
                    .bind(eid)
                    .fetch_one(pool)
                    .await?
            }
            None => "api_key".to_string(),
        },
    };
    if input.id.is_some() && existing_id.is_none() {
        // Insert with explicit ID (tests or deterministic setup).
        sqlx::query(
            "INSERT INTO ai_providers (id, kind, name, base_url, allow_private_network, context_window, auth_mode, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
        )
        .bind(&id)
        .bind(&input.kind)
        .bind(&name)
        .bind(&normalized)
        .bind(allow_private)
        .bind(context_window)
        .bind(&auth_mode)
        .bind(&now)
        .execute(pool)
        .await?;
    } else if existing_id.is_some() {
        sqlx::query(
            "UPDATE ai_providers SET kind = ?2, name = ?3, base_url = ?4, allow_private_network = ?5, context_window = ?6, auth_mode = ?7, updated_at = ?8 WHERE id = ?1",
        )
        .bind(&id)
        .bind(&input.kind)
        .bind(&name)
        .bind(&normalized)
        .bind(allow_private)
        .bind(context_window)
        .bind(&auth_mode)
        .bind(&now)
        .execute(pool)
        .await?;
    } else {
        sqlx::query(
            "INSERT INTO ai_providers (id, kind, name, base_url, allow_private_network, context_window, auth_mode, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
        )
        .bind(&id)
        .bind(&input.kind)
        .bind(&name)
        .bind(&normalized)
        .bind(allow_private)
        .bind(context_window)
        .bind(&auth_mode)
        .bind(&now)
        .execute(pool)
        .await?;
    }

    if auth_mode != "oauth" {
        let _ = state
            .secrets
            .store()
            .delete_secret(&oauth_refresh_token_secret_name(&id));
        sqlx::query(
            "UPDATE ai_providers SET oauth_source = NULL, oauth_expires_at = NULL, oauth_refresh_error = NULL, oauth_account_id = NULL WHERE id = ?1",
        )
        .bind(&id)
        .execute(pool)
        .await?;
    }

    let row = get_provider_row(pool, &id)
        .await?
        .expect("provider just written");
    Ok(provider_view(state, &row).await?)
}

pub async fn ai_delete_provider_inner(
    state: &AppState,
    provider_id: &str,
) -> Result<(), CommandError> {
    let _ = state
        .secrets
        .store()
        .delete_secret(&api_key_secret_name(provider_id));
    let _ = state
        .secrets
        .store()
        .delete_secret(&oauth_refresh_token_secret_name(provider_id));
    let mut tx = state.db.pool().begin().await?;
    sqlx::query("DELETE FROM ai_routing WHERE provider_id = ?1")
        .bind(provider_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM ai_privacy_scopes WHERE provider_id = ?1")
        .bind(provider_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE ai_settings SET default_provider_id = NULL WHERE default_provider_id = ?1")
        .bind(provider_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM ai_providers WHERE id = ?1")
        .bind(provider_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiKeyStatus {
    pub has_key: bool,
    pub key_last4: Option<String>,
}

pub async fn ai_save_api_key_inner(
    state: &AppState,
    provider_id: &str,
    api_key: &str,
) -> Result<ApiKeyStatus, CommandError> {
    let pool = state.db.pool();
    let _row = get_provider_row(pool, provider_id)
        .await?
        .ok_or_else(|| AiError::Config("provider not found".into()))?;
    let trimmed = api_key.trim();

    if trimmed.is_empty() {
        return Err(AiError::Config(
            "an API key or subscription token is required — AI cannot be unconfigured".into(),
        )
        .into());
    }

    if trimmed.len() > 16 * 1024 {
        return Err(AiError::Config("API key exceeds 16 KiB limit".into()).into());
    }
    state
        .secrets
        .store()
        .set_secret(&api_key_secret_name(provider_id), trimmed)?;
    // A manually saved key replaces any linked subscription session — drop its refresh token so a
    // stale session cannot silently overwrite the user's new credential.
    let _ = state
        .secrets
        .store()
        .delete_secret(&oauth_refresh_token_secret_name(provider_id));
    let last4 = compute_key_last4(trimmed);
    sqlx::query("UPDATE ai_providers SET key_last4 = ?1, oauth_source = NULL, oauth_expires_at = NULL, oauth_refresh_error = NULL, oauth_account_id = NULL, updated_at = ?2 WHERE id = ?3")
        .bind(&last4)
        .bind(now_iso())
        .bind(provider_id)
        .execute(pool)
        .await?;
    Ok(ApiKeyStatus {
        has_key: true,
        key_last4: Some(last4),
    })
}

pub async fn ai_clear_api_key_inner(
    state: &AppState,
    provider_id: &str,
) -> Result<ApiKeyStatus, CommandError> {
    state
        .secrets
        .store()
        .delete_secret(&api_key_secret_name(provider_id))?;
    state
        .secrets
        .store()
        .delete_secret(&oauth_refresh_token_secret_name(provider_id))?;
    sqlx::query("UPDATE ai_providers SET key_last4 = NULL, oauth_source = NULL, oauth_expires_at = NULL, oauth_refresh_error = NULL, oauth_account_id = NULL, updated_at = ?1 WHERE id = ?2")
        .bind(now_iso())
        .bind(provider_id)
        .execute(state.db.pool())
        .await?;
    Ok(ApiKeyStatus {
        has_key: false,
        key_last4: None,
    })
}
// ---------------------------------------------------------------------------
// Routing
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiRouteEntry {
    pub task: String,
    pub provider_id: Option<String>,
    pub model: Option<String>,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiRoutingView {
    pub default_provider_id: Option<String>,
    pub default_model: Option<String>,
    pub routes: Vec<AiRouteEntry>,
}

pub async fn ai_get_routing_inner(state: &AppState) -> Result<AiRoutingView, CommandError> {
    let pool = state.db.pool();
    let settings = load_settings(pool).await?;
    let mut routes = Vec::with_capacity(ROUTING_TASKS.len());
    for task in ROUTING_TASKS {
        let explicit: Option<(String, String)> =
            sqlx::query_as("SELECT provider_id, model FROM ai_routing WHERE task = ?1")
                .bind(task)
                .fetch_optional(pool)
                .await?;
        if let Some((pid, model)) = explicit {
            routes.push(AiRouteEntry {
                task: task.to_string(),
                provider_id: Some(pid),
                model: Some(model),
                source: "override".to_string(),
            });
        } else if let (Some(pid), Some(model)) =
            (&settings.default_provider_id, &settings.default_model)
        {
            routes.push(AiRouteEntry {
                task: task.to_string(),
                provider_id: Some(pid.clone()),
                model: Some(model.clone()),
                source: "default".to_string(),
            });
        } else {
            routes.push(AiRouteEntry {
                task: task.to_string(),
                provider_id: None,
                model: None,
                source: "unrouted".to_string(),
            });
        }
    }
    Ok(AiRoutingView {
        default_provider_id: settings.default_provider_id,
        default_model: settings.default_model,
        routes,
    })
}

pub async fn ai_set_routing_inner(
    state: &AppState,
    task: &str,
    provider_id: Option<String>,
    model: Option<String>,
) -> Result<AiRoutingView, CommandError> {
    if !ROUTING_TASKS.contains(&task) {
        return Err(AiError::Config(format!("invalid routing task '{task}'")).into());
    }
    let pool = state.db.pool();
    match provider_id {
        Some(pid) => {
            if get_provider_row(pool, &pid).await?.is_none() {
                return Err(AiError::Config(format!("provider {pid} not found")).into());
            }
            let m = model.unwrap_or_default().trim().to_string();
            if m.is_empty() {
                return Err(AiError::Config("route model must not be empty".into()).into());
            }
            sqlx::query(
                "INSERT INTO ai_routing (task, provider_id, model, updated_at) VALUES (?1, ?2, ?3, ?4) \
                 ON CONFLICT(task) DO UPDATE SET provider_id = excluded.provider_id, model = excluded.model, updated_at = excluded.updated_at",
            )
            .bind(task)
            .bind(pid)
            .bind(m)
            .bind(now_iso())
            .execute(pool)
            .await?;
        }
        None => {
            sqlx::query("DELETE FROM ai_routing WHERE task = ?1")
                .bind(task)
                .execute(pool)
                .await?;
        }
    }
    ai_get_routing_inner(state).await
}

// ---------------------------------------------------------------------------
// Privacy scopes + egress preview
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrivacyScopeView {
    pub provider_id: String,
    pub excluded_account_ids: Vec<String>,
    pub include_real_merchants: bool,
    pub include_memos_categorize: bool,
    #[serde(default)]
    pub include_memos_chat: bool,
    pub round_amounts: bool,
}

pub async fn ai_get_privacy_scopes_inner(
    state: &AppState,
    provider_id: &str,
) -> Result<PrivacyScopeView, CommandError> {
    let scope = load_privacy_scope(state.db.pool(), provider_id).await?;
    Ok(scope_to_view(provider_id, &scope))
}

fn scope_to_view(provider_id: &str, scope: &PrivacyScope) -> PrivacyScopeView {
    PrivacyScopeView {
        provider_id: provider_id.to_string(),
        excluded_account_ids: scope.excluded_account_ids.clone(),
        include_real_merchants: scope.include_real_merchants,
        include_memos_categorize: scope.include_memos_categorize,
        include_memos_chat: scope.include_memos_chat,
        round_amounts: scope.round_amounts,
    }
}

pub async fn ai_set_privacy_scopes_inner(
    state: &AppState,
    scope: PrivacyScopeView,
) -> Result<PrivacyScopeView, CommandError> {
    if get_provider_row(state.db.pool(), &scope.provider_id)
        .await?
        .is_none()
    {
        return Err(AiError::Config("provider not found".into()).into());
    }
    let ex_json =
        serde_json::to_string(&scope.excluded_account_ids).unwrap_or_else(|_| "[]".into());
    sqlx::query(
        "INSERT INTO ai_privacy_scopes (provider_id, excluded_account_ids_json, include_real_merchants, include_memos_categorize, include_memos_chat, round_amounts) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
         ON CONFLICT(provider_id) DO UPDATE SET excluded_account_ids_json = excluded.excluded_account_ids_json, \
         include_real_merchants = excluded.include_real_merchants, include_memos_categorize = excluded.include_memos_categorize, \
         include_memos_chat = excluded.include_memos_chat, \
         round_amounts = excluded.round_amounts",
    )
    .bind(&scope.provider_id)
    .bind(ex_json)
    .bind(i64::from(scope.include_real_merchants))
    .bind(i64::from(scope.include_memos_categorize))
    .bind(i64::from(scope.include_memos_chat))
    .bind(i64::from(scope.round_amounts))
    .execute(state.db.pool())
    .await?;
    Ok(scope)
}
// ---------------------------------------------------------------------------
// Jobs
// ---------------------------------------------------------------------------

pub async fn ai_enqueue_categorize_job_inner(
    state: &AppState,
    budget_id: &str,
    options: Option<CategorizeRunOptions>,
) -> Result<JobRow, CommandError> {
    let opts = options.unwrap_or_default();
    let lane = opts
        .lane
        .clone()
        .unwrap_or_else(|| crate::jobs::LANE_INTERACTIVE.to_string());
    let payload = serde_json::to_value(&opts).unwrap_or_else(|_| json!({}));
    state
        .jobs
        .enqueue(
            crate::jobs::JOB_KIND_CATEGORIZE,
            Some(budget_id),
            &lane,
            payload,
        )
        .await
        .map_err(CommandError::from)
}

pub async fn ai_list_jobs_inner(
    state: &AppState,
    budget_id: Option<String>,
    limit: Option<i64>,
) -> Result<Vec<JobRow>, CommandError> {
    Ok(list_jobs(state.db.pool(), budget_id.as_deref(), limit.unwrap_or(50)).await?)
}

pub async fn ai_get_job_inner(state: &AppState, job_id: &str) -> Result<JobRow, CommandError> {
    Ok(get_job(state.db.pool(), job_id).await?)
}

pub async fn ai_cancel_job_inner(state: &AppState, job_id: &str) -> Result<JobRow, CommandError> {
    Ok(state.jobs.cancel(job_id).await?)
}

// ---------------------------------------------------------------------------
// Suggestions + accept/reject
// ---------------------------------------------------------------------------

pub async fn ai_list_suggestions_inner(
    state: &AppState,
    budget_id: &str,
    limit: Option<i64>,
) -> Result<Vec<AiSuggestionItem>, CommandError> {
    Ok(list_suggestions(state.db.pool(), budget_id, limit.unwrap_or(200)).await?)
}

pub async fn ai_review_counts_inner(
    state: &AppState,
    budget_id: &str,
) -> Result<AiReviewCounts, CommandError> {
    let target = crate::ai::categorize::resolve_categorize_target(state.db.pool()).await?;
    Ok(review_counts(
        state.db.pool(),
        budget_id,
        target.as_ref().map(|t| t.0.as_str()),
    )
    .await?)
}

pub async fn ai_accept_suggestions_inner(
    state: &AppState,
    input: AcceptSuggestionsInput,
) -> Result<AcceptSuggestionsResult, CommandError> {
    Ok(accept_suggestions_tx(state.db.pool(), &input).await?)
}

pub async fn ai_reject_suggestions_inner(
    state: &AppState,
    budget_id: &str,
    transaction_ids: Vec<String>,
) -> Result<i64, CommandError> {
    Ok(reject_suggestions_tx(state.db.pool(), budget_id, &transaction_ids).await?)
}

pub async fn ai_reset_dismissals_inner(
    state: &AppState,
    budget_id: &str,
) -> Result<i64, CommandError> {
    Ok(reset_dismissals_tx(state.db.pool(), budget_id).await?)
}

// ---------------------------------------------------------------------------
// Usage summary + model prices
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct UsageEventRow {
    pub id: String,
    pub provider_id: Option<String>,
    pub model: String,
    pub task: String,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub estimated_cost_micros: i64,
    pub item_count: i64,
    pub duration_ms: i64,
    pub status: String,
    pub is_local: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiUsageSummary {
    pub month_spend_micros: i64,
    pub monthly_cost_cap_micros: Option<i64>,
    pub recent: Vec<UsageEventRow>,
}

pub async fn ai_usage_summary_inner(state: &AppState) -> Result<AiUsageSummary, CommandError> {
    let pool = state.db.pool();
    let settings = load_settings(pool).await?;
    let recent = sqlx::query_as::<_, UsageEventRow>(
        "SELECT id, provider_id, model, task, prompt_tokens, completion_tokens, estimated_cost_micros, item_count, duration_ms, status, is_local, created_at \
         FROM ai_usage_events ORDER BY created_at DESC LIMIT 50",
    )
    .fetch_all(pool)
    .await?;
    Ok(AiUsageSummary {
        month_spend_micros: month_non_local_spend_micros(pool).await?,
        monthly_cost_cap_micros: settings.monthly_cost_cap_micros,
        recent,
    })
}

pub async fn ai_list_model_prices_inner(
    state: &AppState,
    provider_id: Option<String>,
) -> Result<Vec<ModelPrice>, CommandError> {
    Ok(list_model_prices(state.db.pool(), provider_id.as_deref()).await?)
}

pub async fn ai_set_model_price_inner(
    state: &AppState,
    provider_id: &str,
    model: &str,
    input_per_million_micros: i64,
    output_per_million_micros: i64,
) -> Result<ModelPrice, CommandError> {
    if provider_id.trim().is_empty() || model.trim().is_empty() {
        return Err(AiError::Config("provider_id and model are required".into()).into());
    }
    if input_per_million_micros < 0 || output_per_million_micros < 0 {
        return Err(AiError::Config("prices must be >= 0".into()).into());
    }
    sqlx::query(
        "INSERT INTO model_prices (provider_id, model, input_per_million_micros, output_per_million_micros, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5) \
         ON CONFLICT(provider_id, model) DO UPDATE SET input_per_million_micros = excluded.input_per_million_micros, \
         output_per_million_micros = excluded.output_per_million_micros, updated_at = excluded.updated_at",
    )
    .bind(provider_id.trim())
    .bind(model.trim())
    .bind(input_per_million_micros)
    .bind(output_per_million_micros)
    .bind(now_iso())
    .execute(state.db.pool())
    .await?;
    let row = list_model_prices(state.db.pool(), Some(provider_id.trim()))
        .await?
        .into_iter()
        .find(|r| r.model == model.trim())
        .expect("price just upserted");
    Ok(row)
}
