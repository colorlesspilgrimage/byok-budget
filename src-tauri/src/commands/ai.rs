use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::ai::activation::{
    compute_ai_readiness, credential_sha256, provider_default_model,
    read_local_subscription_credentials, write_activation_record, ActivationRecord, AiReadiness,
};
use crate::ai::categorize::{
    accept_suggestions_tx, list_suggestions, reject_suggestions_tx, reset_dismissals_tx,
    review_counts, AcceptSuggestionsInput, AcceptSuggestionsResult, AiReviewCounts,
    AiSuggestionItem, CategorizeRunOptions,
};
use crate::ai::oauth_refresh::{ensure_fresh_oauth_token, is_expiring_soon};
use crate::ai::pricing::{list_model_prices, ModelPrice};
use crate::ai::privacy::{
    build_categorization_prompt, load_category_prompt_entries, load_privacy_scope, AccountAliasRow,
    PrivacyScope,
};
use crate::ai::ssrf::{validate_base_url_syntax, validate_llm_base_url_with_options};
use crate::ai::store::{
    build_gateway_with_explicit_key, estimate_batch_cost_micros, get_provider_row,
    list_provider_rows, load_settings, month_non_local_spend_micros, resolve_route,
    update_settings, AiProviderRow, AiProviderView, AiSettings, AiSettingsPatch,
};
use crate::ai::{
    api_key_secret_name, oauth_refresh_token_secret_name, AiError, ProbeOptions, ProbeResult,
};
use crate::jobs::{get_job, list_jobs, JobRow};
use crate::ledger::{new_id, now_iso};
use crate::state::AppState;

use super::core::CommandError;

const ROUTING_TASKS: [&str; 5] = [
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

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewEgressInput {
    pub provider_id: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub budget_id: Option<String>,
    #[serde(default)]
    pub transaction_ids: Option<Vec<String>>,
    #[serde(default)]
    pub limit: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EgressPreviewResult {
    pub endpoint: String,
    pub method: String,
    pub model: String,
    pub body_json: String,
    pub estimated_prompt_tokens: u32,
    pub estimated_completion_tokens: u32,
    pub estimated_cost_micros: i64,
    pub included_transaction_count: usize,
    pub is_local: bool,
}

pub async fn ai_preview_egress_inner(
    state: &AppState,
    input: PreviewEgressInput,
) -> Result<EgressPreviewResult, CommandError> {
    let pool = state.db.pool();
    let row = get_provider_row(pool, &input.provider_id)
        .await?
        .ok_or_else(|| AiError::Config("provider not found".into()))?;
    let settings = load_settings(pool).await?;
    let route = resolve_route(pool, "categorize").await?;
    let model = input
        .model
        .filter(|m| !m.trim().is_empty())
        .or_else(|| {
            route.as_ref().and_then(|r| {
                if r.provider_id == row.id {
                    Some(r.model.clone())
                } else {
                    None
                }
            })
        })
        .unwrap_or_else(|| "gpt-4o-mini".to_string());

    // Validate endpoint (no HTTP request is sent).
    let endpoint = validate_llm_base_url_with_options(
        &row.base_url,
        row.allow_private_network != 0,
        settings.local_only_mode,
    )
    .await?;

    let budget_id = match input.budget_id {
        Some(b) => b,
        None => sqlx::query_scalar::<_, String>(
            "SELECT id FROM budgets ORDER BY created_at ASC LIMIT 1",
        )
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| AiError::Config("no budget exists to preview".into()))?,
    };

    let scope = load_privacy_scope(pool, &row.id).await?;
    let uncat = crate::ledger::categories::find_uncategorized_category_id(pool, &budget_id).await?;

    let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(crate::ai::categorize::CANDIDATE_SELECT);
    crate::ai::categorize::candidate_filter_sql(
        &mut qb,
        &budget_id,
        uncat.as_deref(),
        &scope,
        input.transaction_ids.as_deref(),
    )?;
    qb.push(" ORDER BY t.posted_date ASC, t.id ASC LIMIT ");
    qb.push_bind(input.limit.unwrap_or(10).clamp(1, 25));
    let rows = qb
        .build_query_as::<crate::ai::privacy::CandidateBatchRow>()
        .fetch_all(pool)
        .await?;

    let accounts = sqlx::query_as::<_, AccountAliasRow>(
        "SELECT id, is_closed FROM accounts WHERE budget_id = ?1 ORDER BY id ASC",
    )
    .bind(&budget_id)
    .fetch_all(pool)
    .await?;
    let categories = load_category_prompt_entries(pool, &budget_id).await?;
    let built = build_categorization_prompt(
        &rows,
        &accounts,
        &categories,
        &scope,
        settings.allow_amount_rounding,
    );

    let (body, full_endpoint) = match row.kind.as_str() {
        "anthropic" => {
            let schema = crate::ai::schema::categorization_schema();
            let tool_name = "structured_categorize";
            let b = json!({
                "model": model,
                "max_tokens": 2048,
                "system": built.system_prompt,
                "messages": [{ "role": "user", "content": crate::ai::privacy::untrusted_user_message(&built.untrusted_payload) }],
                "tools": [{ "name": tool_name, "description": "Return structured categories", "input_schema": schema }],
                "tool_choice": { "type": "tool", "name": tool_name }
            });
            (
                b,
                format!(
                    "{}/messages",
                    crate::ai::gateway::anthropic_v1_base(&endpoint.normalized_url)
                ),
            )
        }
        _ => {
            let strict = row.kind == "openai";
            let body = crate::ai::gateway::build_structured_body(
                &row.kind,
                &model,
                "categorize",
                &built.system_prompt,
                &built.untrusted_payload,
                2048,
                if strict { "json_schema" } else { "json_object" },
                !strict,
            );
            (
                body,
                format!(
                    "{}/chat/completions",
                    endpoint.normalized_url.trim_end_matches('/')
                ),
            )
        }
    };

    let pretty = serde_json::to_string_pretty(&body).unwrap_or_else(|_| "{}".to_string());
    // Safety guarantee: egress preview never leaks the stored API key in body/endpoint.
    if let Some(key) = state
        .secrets
        .store()
        .get_secret(&api_key_secret_name(&row.id))?
        .filter(|k| !k.is_empty())
    {
        if pretty.contains(&key) || full_endpoint.contains(&key) {
            return Err(AiError::Config(
                "internal error: API key leaked into egress preview".into(),
            )
            .into());
        }
    }

    let est_comp = (built.included_row_ids.len() as u32).saturating_mul(80);
    let est_cost = estimate_batch_cost_micros(
        pool,
        &row.id,
        &row.kind,
        &model,
        built.estimated_prompt_tokens,
        est_comp,
        endpoint.is_local,
    )
    .await?;

    Ok(EgressPreviewResult {
        endpoint: full_endpoint,
        method: "POST".to_string(),
        model,
        body_json: pretty,
        estimated_prompt_tokens: built.estimated_prompt_tokens,
        estimated_completion_tokens: est_comp,
        estimated_cost_micros: est_cost,
        included_transaction_count: built.included_row_ids.len(),
        is_local: endpoint.is_local,
    })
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

// ---------------------------------------------------------------------------
// Tauri command handlers (thin wrappers)
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn ai_get_settings(
    state: tauri::State<'_, AppState>,
) -> Result<AiSettings, CommandError> {
    ai_get_settings_inner(&state).await
}

#[tauri::command]
pub async fn ai_update_settings(
    patch: AiSettingsPatch,
    state: tauri::State<'_, AppState>,
) -> Result<AiSettings, CommandError> {
    ai_update_settings_inner(&state, patch).await
}

#[tauri::command]
pub async fn ai_list_providers(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<AiProviderView>, CommandError> {
    ai_list_providers_inner(&state).await
}

#[tauri::command]
pub async fn ai_upsert_provider(
    input: UpsertProviderInput,
    state: tauri::State<'_, AppState>,
) -> Result<AiProviderView, CommandError> {
    ai_upsert_provider_inner(&state, input).await
}

#[tauri::command]
pub async fn ai_delete_provider(
    provider_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), CommandError> {
    ai_delete_provider_inner(&state, &provider_id).await
}

#[tauri::command]
pub async fn ai_save_api_key(
    provider_id: String,
    api_key: String,
    state: tauri::State<'_, AppState>,
) -> Result<ApiKeyStatus, CommandError> {
    ai_save_api_key_inner(&state, &provider_id, &api_key).await
}

#[tauri::command]
pub async fn ai_clear_api_key(
    provider_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<ApiKeyStatus, CommandError> {
    ai_clear_api_key_inner(&state, &provider_id).await
}

#[tauri::command]
pub async fn ai_probe_provider(
    provider_id: String,
    model: Option<String>,
    opts: Option<ProbeOptions>,
    state: tauri::State<'_, AppState>,
) -> Result<ProbeResult, CommandError> {
    ai_probe_provider_inner(&state, &provider_id, model, opts).await
}

#[tauri::command]
pub async fn ai_get_routing(
    state: tauri::State<'_, AppState>,
) -> Result<AiRoutingView, CommandError> {
    ai_get_routing_inner(&state).await
}

#[tauri::command]
pub async fn ai_set_routing(
    task: String,
    provider_id: Option<String>,
    model: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<AiRoutingView, CommandError> {
    ai_set_routing_inner(&state, &task, provider_id, model).await
}

#[tauri::command]
pub async fn ai_get_privacy_scopes(
    provider_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<PrivacyScopeView, CommandError> {
    ai_get_privacy_scopes_inner(&state, &provider_id).await
}

#[tauri::command]
pub async fn ai_set_privacy_scopes(
    scope: PrivacyScopeView,
    state: tauri::State<'_, AppState>,
) -> Result<PrivacyScopeView, CommandError> {
    ai_set_privacy_scopes_inner(&state, scope).await
}

#[tauri::command]
pub async fn ai_preview_egress(
    input: PreviewEgressInput,
    state: tauri::State<'_, AppState>,
) -> Result<EgressPreviewResult, CommandError> {
    ai_preview_egress_inner(&state, input).await
}

#[tauri::command]
pub async fn ai_enqueue_categorize_job(
    budget_id: String,
    options: Option<CategorizeRunOptions>,
    state: tauri::State<'_, AppState>,
) -> Result<JobRow, CommandError> {
    ai_enqueue_categorize_job_inner(&state, &budget_id, options).await
}

#[tauri::command]
pub async fn ai_list_jobs(
    budget_id: Option<String>,
    limit: Option<i64>,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<JobRow>, CommandError> {
    ai_list_jobs_inner(&state, budget_id, limit).await
}

#[tauri::command]
pub async fn ai_get_job(
    job_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<JobRow, CommandError> {
    ai_get_job_inner(&state, &job_id).await
}

#[tauri::command]
pub async fn ai_cancel_job(
    job_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<JobRow, CommandError> {
    ai_cancel_job_inner(&state, &job_id).await
}

#[tauri::command]
pub async fn ai_list_suggestions(
    budget_id: String,
    limit: Option<i64>,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<AiSuggestionItem>, CommandError> {
    ai_list_suggestions_inner(&state, &budget_id, limit).await
}

#[tauri::command]
pub async fn ai_review_counts(
    budget_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<AiReviewCounts, CommandError> {
    ai_review_counts_inner(&state, &budget_id).await
}

#[tauri::command]
pub async fn ai_accept_suggestions(
    input: AcceptSuggestionsInput,
    state: tauri::State<'_, AppState>,
) -> Result<AcceptSuggestionsResult, CommandError> {
    ai_accept_suggestions_inner(&state, input).await
}

#[tauri::command]
pub async fn ai_reject_suggestions(
    budget_id: String,
    transaction_ids: Vec<String>,
    state: tauri::State<'_, AppState>,
) -> Result<i64, CommandError> {
    ai_reject_suggestions_inner(&state, &budget_id, transaction_ids).await
}

#[tauri::command]
pub async fn ai_reset_dismissals(
    budget_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<i64, CommandError> {
    ai_reset_dismissals_inner(&state, &budget_id).await
}

#[tauri::command]
pub async fn ai_usage_summary(
    state: tauri::State<'_, AppState>,
) -> Result<AiUsageSummary, CommandError> {
    ai_usage_summary_inner(&state).await
}

#[tauri::command]
pub async fn ai_list_model_prices(
    provider_id: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<ModelPrice>, CommandError> {
    ai_list_model_prices_inner(&state, provider_id).await
}

#[tauri::command]
pub async fn ai_set_model_price(
    provider_id: String,
    model: String,
    input_per_million_micros: i64,
    output_per_million_micros: i64,
    state: tauri::State<'_, AppState>,
) -> Result<ModelPrice, CommandError> {
    ai_set_model_price_inner(
        &state,
        &provider_id,
        &model,
        input_per_million_micros,
        output_per_million_micros,
    )
    .await
}

// ---------------------------------------------------------------------------
// Core AI readiness, activation, subscription token import, proactive insights
// ---------------------------------------------------------------------------

use crate::ai::insights::{compute_proactive_insights, ProactiveInsight};

pub async fn ai_get_readiness_inner(state: &AppState) -> Result<AiReadiness, CommandError> {
    let pool = state.db.pool();
    let secrets = state.secrets.store();
    let r = compute_ai_readiness(pool, secrets).await?;
    if let Some(pid) = r.provider_id.clone() {
        if let Some(row) = get_provider_row(pool, &pid).await? {
            if row.oauth_refresh_error.is_none()
                && matches!(
                    ensure_fresh_oauth_token(pool, secrets, &row, false).await,
                    Ok(Some(_))
                )
            {
                return Ok(compute_ai_readiness(pool, secrets).await?);
            }
        }
    }
    Ok(r)
}

pub async fn ai_activate_provider_inner(
    state: &AppState,
    provider_id: &str,
    model: Option<String>,
    api_key: Option<String>,
) -> Result<AiReadiness, CommandError> {
    let pool = state.db.pool();
    let row = get_provider_row(pool, provider_id)
        .await?
        .ok_or_else(|| AiError::Config("provider not found".into()))?;

    if let Some(k) = api_key.as_deref().map(str::trim).filter(|k| !k.is_empty()) {
        ai_save_api_key_inner(state, provider_id, k).await?;
    }

    let stored = state
        .secrets
        .store()
        .get_secret(&api_key_secret_name(provider_id))?
        .filter(|k| !k.trim().is_empty())
        .ok_or_else(|| {
            AiError::Auth("Enter an API key or subscription token before activating".into())
        })?;

    let model = model
        .filter(|m| !m.trim().is_empty())
        .map(|m| m.trim().to_string())
        .filter(|m| {
            !(crate::ai::codex_responses::is_codex_oauth(&row.kind, &row.auth_mode)
                && m == "gpt-4o-mini")
        })
        .unwrap_or_else(|| provider_default_model(&row));

    // Live verification: probe /models plus a tiny structured-output inference ping.
    let probe = ai_probe_provider_inner(
        state,
        provider_id,
        Some(model.clone()),
        Some(ProbeOptions {
            run_inference_test: true,
            api_key: None,
        }),
    )
    .await?;

    if !probe.reachable {
        return Err(if probe.detail.contains("Authentication failed") {
            AiError::Auth(probe.detail).into()
        } else {
            AiError::Network(probe.detail).into()
        });
    }
    if !probe.supports_structured_output {
        return Err(AiError::Config(format!(
            "Provider connected, but the structured-output capability test failed: {}",
            probe.detail
        ))
        .into());
    }

    update_settings(
        pool,
        AiSettingsPatch {
            enabled: Some(true),
            categorize_enabled: Some(true),
            default_provider_id: Some(Some(provider_id.to_string())),
            default_model: Some(Some(model.clone())),
            ..Default::default()
        },
    )
    .await?;

    // Route every built-in AI task to the verified provider/model by default.
    for task in ROUTING_TASKS {
        sqlx::query(
            "INSERT INTO ai_routing (task, provider_id, model, updated_at) VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT(task) DO UPDATE SET provider_id = excluded.provider_id, model = excluded.model, updated_at = excluded.updated_at",
        )
        .bind(task)
        .bind(provider_id)
        .bind(&model)
        .bind(now_iso())
        .execute(pool)
        .await?;
    }

    sqlx::query("UPDATE plaid_settings SET auto_ai_on_sync = 1, updated_at = ?1 WHERE id = 1")
        .bind(now_iso())
        .execute(pool)
        .await?;

    // Re-read the secret AFTER probing because the probe may have refreshed a near-expiry OAuth token.
    let current_secret = state
        .secrets
        .store()
        .get_secret(&api_key_secret_name(provider_id))?
        .filter(|k| !k.trim().is_empty())
        .unwrap_or(stored);
    sqlx::query(
        "UPDATE ai_providers SET oauth_refresh_error = NULL, updated_at = ?1 WHERE id = ?2",
    )
    .bind(now_iso())
    .bind(provider_id)
    .execute(pool)
    .await?;
    write_activation_record(
        pool,
        &ActivationRecord {
            provider_id: provider_id.to_string(),
            model,
            credential_sha256: credential_sha256(&current_secret),
            verified_at: now_iso(),
        },
    )
    .await?;

    state.jobs.wake();
    ai_get_readiness_inner(state).await
}

static OAUTH_LOGIN_WINDOW_MUTEX: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Open an isolated in-app browser window for subscription OAuth and intercept the loopback redirect
/// via `on_navigation` before any HTTP request is made to the redirect URI.
async fn run_oauth_login_webview(
    app: &tauri::AppHandle,
    plan: crate::ai::oauth_browser::BrowserOauthPlan,
) -> Result<String, AiError> {
    use tauri::Manager;
    let _guard = OAUTH_LOGIN_WINDOW_MUTEX.lock().await;

    let label = "subscription-oauth-login";
    if let Some(existing) = app.get_webview_window(label) {
        let _ = existing.close();
    }

    let authorize_url = tauri::Url::parse(&plan.authorize_url)
        .map_err(|e| AiError::Config(format!("invalid authorize URL: {e}")))?;
    let (tx, mut rx) = tokio::sync::oneshot::channel::<Result<String, AiError>>();
    let tx = std::sync::Arc::new(std::sync::Mutex::new(Some(tx)));

    let expected_redirect = plan.redirect_uri.clone();
    let expected_state = plan.state.clone();
    let app_for_nav = app.clone();

    let title = match plan.source {
        "codex_cli" => "Sign in to ChatGPT — byok-budget",
        _ => "Sign in to Claude — byok-budget",
    };

    let window =
        tauri::WebviewWindowBuilder::new(app, label, tauri::WebviewUrl::External(authorize_url))
            .title(title)
            .inner_size(520.0, 780.0)
            .center()
            .on_navigation(move |url| {
                if let Some(res) = crate::ai::oauth_browser::extract_loopback_callback(
                    url,
                    &expected_redirect,
                    &expected_state,
                ) {
                    if let Ok(mut guard) = tx.lock() {
                        if let Some(sender) = guard.take() {
                            let _ = sender.send(res);
                        }
                    }
                    let app_c = app_for_nav.clone();
                    tauri::async_runtime::spawn(async move {
                        if let Some(w) = app_c.get_webview_window("subscription-oauth-login") {
                            let _ = w.close();
                        }
                    });
                    return false;
                }
                // Only allow normal HTTPS pages (never file:/javascript:/intent: top-level navigation).
                url.scheme() == "https"
            })
            .build()
            .map_err(|e| {
                AiError::Config(format!("could not open subscription sign-in window: {e}"))
            })?;

    let _ = window.set_focus();

    let result = tokio::select! {
        r = &mut rx => r.unwrap_or(Err(AiError::Cancelled)),
        _ = async {
            loop {
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                if app.get_webview_window(label).is_none() {
                    break;
                }
            }
        } => Err(AiError::Auth(
            "Sign-in window was closed before login completed".to_string(),
        )),
        _ = tokio::time::sleep(std::time::Duration::from_secs(300)) => {
            Err(AiError::Config(
                "Subscription sign-in timed out after 5 minutes".to_string(),
            ))
        }
    };

    if let Some(w) = app.get_webview_window(label) {
        let _ = w.close();
    }
    result
}

/// Browser OAuth login orchestration decoupled from window creation so tests can drive the callback
/// through a mock `obtain_code` without opening a GUI window.
pub async fn ai_browser_oauth_login_with_inner<F, Fut>(
    state: &AppState,
    source: &str,
    provider_id: &str,
    token_url_override: Option<&str>,
    obtain_code: F,
) -> Result<ApiKeyStatus, CommandError>
where
    F: FnOnce(crate::ai::oauth_browser::BrowserOauthPlan) -> Fut,
    Fut: std::future::Future<Output = Result<String, AiError>>,
{
    let row = get_provider_row(state.db.pool(), provider_id)
        .await?
        .ok_or_else(|| AiError::Config("provider not found".into()))?;
    match source {
        "claude_code" if row.kind == "anthropic" => {}
        "codex_cli" if row.kind == "openai" => {}
        "claude_code" => {
            return Err(AiError::Config(
                "Claude browser sign-in requires an Anthropic provider".to_string(),
            )
            .into());
        }
        "codex_cli" => {
            return Err(AiError::Config(
                "ChatGPT browser sign-in requires an OpenAI provider".to_string(),
            )
            .into());
        }
        other => {
            return Err(
                AiError::Config(format!("unsupported browser OAuth source '{other}'")).into(),
            );
        }
    }

    let plan = crate::ai::oauth_browser::create_browser_oauth_plan(source)?;
    let code = obtain_code(plan.clone()).await?;
    let token_url = token_url_override.unwrap_or(plan.token_url);
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| AiError::Network(format!("HTTP client init failed: {e}")))?;
    let creds = crate::ai::oauth_browser::exchange_authorization_code(
        &client,
        token_url,
        source,
        &code,
        &plan.redirect_uri,
        &plan.verifier,
        &plan.state,
    )
    .await?;

    import_subscription_credentials_with_overrides_inner(
        state,
        source,
        provider_id,
        creds,
        token_url_override,
    )
    .await
}

pub async fn ai_import_local_subscription_inner(
    state: &AppState,
    source: &str,
    provider_id: &str,
) -> Result<ApiKeyStatus, CommandError> {
    let source_owned = source.to_string();
    let creds =
        tokio::task::spawn_blocking(move || read_local_subscription_credentials(&source_owned))
            .await
            .map_err(|e| AiError::Config(format!("subscription import task failed: {e}")))??;
    import_subscription_credentials_with_overrides_inner(state, source, provider_id, creds, None)
        .await
}

async fn row_base_is_openai_api(
    pool: &sqlx::SqlitePool,
    provider_id: &str,
) -> Result<bool, sqlx::Error> {
    let b: Option<String> = sqlx::query_scalar("SELECT base_url FROM ai_providers WHERE id = ?1")
        .bind(provider_id)
        .fetch_optional(pool)
        .await?;
    Ok(b.as_deref() == Some("https://api.openai.com/v1"))
}

pub async fn import_subscription_credentials_inner(
    state: &AppState,
    source: &str,
    provider_id: &str,
    creds: crate::ai::activation::CliSubscriptionCredentials,
) -> Result<ApiKeyStatus, CommandError> {
    import_subscription_credentials_with_overrides_inner(state, source, provider_id, creds, None)
        .await
}

/// Store parsed CLI OAuth credentials (access + refresh tokens) in the secret store and link
/// auto-refresh metadata on the provider row. The raw tokens never enter the webview.
pub async fn import_subscription_credentials_with_overrides_inner(
    state: &AppState,
    source: &str,
    provider_id: &str,
    creds: crate::ai::activation::CliSubscriptionCredentials,
    token_url_override: Option<&str>,
) -> Result<ApiKeyStatus, CommandError> {
    let pool = state.db.pool();
    let _row = get_provider_row(pool, provider_id)
        .await?
        .ok_or_else(|| AiError::Config("provider not found".into()))?;
    let expires_iso = creds
        .expires_at_ms
        .and_then(chrono::DateTime::from_timestamp_millis)
        .map(|dt| dt.to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
    let has_refresh = creds
        .refresh_token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_some();

    if is_expiring_soon(expires_iso.as_deref(), 300) && !has_refresh {
        return Err(AiError::Auth(
            "Subscription access token is expired (or expires in under 5 minutes) and no refresh token is present — sign in to the CLI again to refresh it".into(),
        )
        .into());
    }

    // Save access token via the standard path (clears any previous refresh-token linkage), then
    // attach the new refresh token and OAuth metadata directly in Rust.
    ai_save_api_key_inner(state, provider_id, &creds.access_token).await?;

    let now = now_iso();
    if let Some(rt) = creds
        .refresh_token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        state
            .secrets
            .store()
            .set_secret(&oauth_refresh_token_secret_name(provider_id), rt)?;
    }

    // Point Codex subscription providers at ChatGPT's Codex backend unless a custom non-OpenAI base URL is set.
    if source == "codex_cli"
        && (row_base_is_openai_api(pool, provider_id).await?
            || _row.base_url.contains("chatgpt.com"))
    {
        sqlx::query("UPDATE ai_providers SET base_url = ?1 WHERE id = ?2")
            .bind(crate::ai::codex_responses::CODEX_DEFAULT_BASE_URL)
            .bind(provider_id)
            .execute(pool)
            .await?;
    }

    sqlx::query(
        "UPDATE ai_providers SET auth_mode = 'oauth', oauth_source = ?1, oauth_expires_at = ?2, oauth_refresh_error = NULL, oauth_account_id = ?3, updated_at = ?4 WHERE id = ?5",
    )
    .bind(source)
    .bind(&expires_iso)
    .bind(&creds.account_id)
    .bind(&now)
    .bind(provider_id)
    .execute(pool)
    .await?;

    // If the imported access token is already expired or expiring soon, exchange the refresh token
    // immediately so the subsequent activation probe uses a live access token.
    if has_refresh && is_expiring_soon(expires_iso.as_deref(), 300) {
        if let Some(row) = get_provider_row(pool, provider_id).await? {
            crate::ai::oauth_refresh::ensure_fresh_oauth_token_with_overrides(
                pool,
                state.secrets.store(),
                &row,
                false,
                token_url_override,
                None,
            )
            .await?;
        }
    }

    let row = get_provider_row(pool, provider_id)
        .await?
        .ok_or_else(|| AiError::Config("provider not found".into()))?;
    Ok(ApiKeyStatus {
        has_key: true,
        key_last4: row.key_last4,
    })
}

pub async fn ai_proactive_insights_inner(
    state: &AppState,
    budget_id: &str,
    month: Option<&str>,
) -> Result<Vec<ProactiveInsight>, CommandError> {
    Ok(compute_proactive_insights(state.db.pool(), budget_id, month).await?)
}

#[tauri::command]
pub async fn ai_get_readiness(
    state: tauri::State<'_, AppState>,
) -> Result<AiReadiness, CommandError> {
    ai_get_readiness_inner(&state).await
}

#[tauri::command]
pub async fn ai_activate_provider(
    provider_id: String,
    model: Option<String>,
    api_key: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<AiReadiness, CommandError> {
    ai_activate_provider_inner(&state, &provider_id, model, api_key).await
}

#[tauri::command]
pub async fn ai_browser_oauth_login(
    source: String,
    provider_id: String,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<ApiKeyStatus, CommandError> {
    ai_browser_oauth_login_with_inner(
        &state,
        &source,
        &provider_id,
        None,
        move |plan| async move { run_oauth_login_webview(&app, plan).await },
    )
    .await
}

#[tauri::command]
pub async fn ai_import_local_subscription(
    source: String,
    provider_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<ApiKeyStatus, CommandError> {
    ai_import_local_subscription_inner(&state, &source, &provider_id).await
}

#[tauri::command]
pub async fn ai_proactive_insights(
    budget_id: String,
    month: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<ProactiveInsight>, CommandError> {
    ai_proactive_insights_inner(&state, &budget_id, month.as_deref()).await
}
