//! SQLite persistence for AI providers, settings, and routing, plus safe gateway construction.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{FromRow, SqlitePool};

use crate::secrets::SecretStore;

use super::anthropic::AnthropicGateway;
use super::gateway::InferenceGateway;
use super::oauth_refresh::ensure_fresh_oauth_token;
use super::openai::OpenAiGateway;
use super::openai_compat::OpenAiCompatibleGateway;
use super::pricing::{estimate_cost_micros, lookup_price};
use super::ssrf::{build_pinned_client, validate_llm_base_url_with_options};
use super::{api_key_secret_name, AiError};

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
