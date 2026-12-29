use crate::state::AppState;

use super::core::CommandError;

// Domain helpers live in `ai::{store, probe, privacy, activation, insights}`. Re-export the
// functions/types that were historically exposed from `commands::ai` so existing tests keep
// compiling unchanged.
pub use crate::ai::activation::{
    ai_activate_provider_inner, ai_browser_oauth_login_with_inner, ai_get_readiness_inner,
    ai_import_local_subscription_inner, import_subscription_credentials_inner,
    import_subscription_credentials_with_overrides_inner,
};
pub use crate::ai::insights::ai_proactive_insights_inner;
pub use crate::ai::privacy::{ai_preview_egress_inner, EgressPreviewResult, PreviewEgressInput};
pub use crate::ai::probe::ai_probe_provider_inner;
pub use crate::ai::store::{
    ai_accept_suggestions_inner, ai_cancel_job_inner, ai_clear_api_key_inner,
    ai_delete_provider_inner, ai_enqueue_categorize_job_inner, ai_get_job_inner,
    ai_get_privacy_scopes_inner, ai_get_routing_inner, ai_get_settings_inner, ai_list_jobs_inner,
    ai_list_model_prices_inner, ai_list_providers_inner, ai_list_suggestions_inner,
    ai_reject_suggestions_inner, ai_reset_dismissals_inner, ai_review_counts_inner,
    ai_save_api_key_inner, ai_set_model_price_inner, ai_set_privacy_scopes_inner,
    ai_set_routing_inner, ai_update_settings_inner, ai_upsert_provider_inner,
    ai_usage_summary_inner, AiRouteEntry, AiRoutingView, AiUsageSummary, ApiKeyStatus,
    PrivacyScopeView, UpsertProviderInput, UsageEventRow,
};

use crate::ai::activation::AiReadiness;
use crate::ai::categorize::{
    AcceptSuggestionsInput, AcceptSuggestionsResult, AiReviewCounts, AiSuggestionItem,
    CategorizeRunOptions,
};
use crate::ai::insights::ProactiveInsight;
use crate::ai::pricing::ModelPrice;
use crate::ai::store::{AiProviderView, AiSettings, AiSettingsPatch};
use crate::ai::{ProbeOptions, ProbeResult};
use crate::jobs::JobRow;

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
        move |plan| async move {
            crate::ai::oauth_desktop::run_oauth_login_webview(&app, plan).await
        },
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
