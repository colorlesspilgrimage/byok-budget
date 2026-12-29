// Convention: `*_inner` functions are the single CommandError-normalizing seam and the
// integration-test entry points; the `#[tauri::command]` wrappers only forward to them.

use std::collections::HashSet;

use serde::Serialize;
use tauri::State;

use crate::ai::recurring::{detect_recurring_bills, RecurringBill};
use crate::plaid::types::*;
use crate::plaid::PlaidError;
use crate::state::AppState;

use super::core::CommandError;

// ---------------------------------------------------------------------------
// Inner testable functions (no Tauri runtime required)
// ---------------------------------------------------------------------------

pub async fn plaid_get_config_inner(state: &AppState) -> Result<PlaidConfigView, CommandError> {
    Ok(state.plaid_service().get_config().await?)
}

pub async fn plaid_save_config_inner(
    state: &AppState,
    patch: PlaidConfigPatch,
) -> Result<PlaidConfigView, CommandError> {
    Ok(state.plaid_service().save_config(patch).await?)
}

pub async fn plaid_save_secret_inner(
    state: &AppState,
    secret: String,
) -> Result<PlaidSecretStatus, CommandError> {
    Ok(state.plaid_service().save_secret(secret).await?)
}

pub async fn plaid_clear_secret_inner(state: &AppState) -> Result<PlaidSecretStatus, CommandError> {
    Ok(state.plaid_service().clear_secret().await?)
}

pub async fn plaid_test_credentials_inner(
    state: &AppState,
) -> Result<PlaidTestCredentialsResult, CommandError> {
    Ok(state.plaid_service().test_credentials().await?)
}

pub async fn plaid_start_link_inner(
    state: &AppState,
) -> Result<PlaidStartLinkResult, CommandError> {
    let svc = state.plaid_service();
    let res = svc.start_link().await?;
    svc.spawn_session_poller(res.session_id.clone());
    Ok(res)
}

pub async fn plaid_get_link_session_inner(
    state: &AppState,
    session_id: &str,
) -> Result<PlaidLinkSessionStatus, CommandError> {
    let svc = state.plaid_service();
    let current = svc.get_link_session(session_id).await?;
    if current.status == "waiting" {
        // Single-flight poll so UI polls never race public_token exchange with the background poller.
        let claimed = {
            let mut set = state
                .plaid_runtime
                .polling_link_sessions
                .lock()
                .map_err(|_| CommandError::new("internal_error", "poll lock poisoned"))?;
            if set.contains(session_id) {
                false
            } else {
                set.insert(session_id.to_string());
                true
            }
        };
        if claimed {
            let _ = svc.poll_link_session_once(session_id).await;
            if let Ok(mut set) = state.plaid_runtime.polling_link_sessions.lock() {
                set.remove(session_id);
            }
        }
    }
    Ok(svc.get_link_session(session_id).await?)
}

pub async fn plaid_cancel_link_session_inner(
    state: &AppState,
    session_id: &str,
) -> Result<PlaidLinkSessionStatus, CommandError> {
    Ok(state
        .plaid_service()
        .cancel_link_session(session_id)
        .await?)
}

pub async fn plaid_start_update_mode_inner(
    state: &AppState,
    item_id: &str,
) -> Result<PlaidStartLinkResult, CommandError> {
    let svc = state.plaid_service();
    let res = svc.start_update_mode(item_id).await?;
    svc.spawn_session_poller(res.session_id.clone());
    Ok(res)
}

pub async fn plaid_list_account_mapping_inner(
    state: &AppState,
    item_id: &str,
    budget_id: Option<&str>,
) -> Result<Vec<PlaidAccountMappingRow>, CommandError> {
    Ok(state
        .plaid_service()
        .list_account_mapping(item_id, budget_id)
        .await?)
}

pub async fn plaid_confirm_account_mapping_inner(
    state: &AppState,
    item_id: &str,
    decisions: Vec<PlaidMappingDecision>,
    budget_id: Option<&str>,
) -> Result<PlaidSyncSummary, CommandError> {
    Ok(state
        .plaid_service()
        .confirm_account_mapping(item_id, decisions, budget_id)
        .await?)
}

pub async fn plaid_list_items_inner(state: &AppState) -> Result<Vec<PlaidItemView>, CommandError> {
    Ok(state.plaid_service().list_items().await?)
}

pub async fn plaid_sync_now_inner(
    state: &AppState,
    item_id: Option<&str>,
) -> Result<Vec<PlaidSyncSummary>, CommandError> {
    Ok(state.plaid_service().sync_now(item_id).await?)
}

pub async fn plaid_force_refresh_inner(
    state: &AppState,
    item_id: &str,
) -> Result<String, CommandError> {
    Ok(state.plaid_service().force_refresh(item_id).await?)
}

pub async fn plaid_disconnect_item_inner(
    state: &AppState,
    item_id: &str,
    mode: &str,
) -> Result<PlaidDisconnectResult, CommandError> {
    Ok(state.plaid_service().disconnect_item(item_id, mode).await?)
}

pub async fn plaid_list_removed_transactions_inner(
    state: &AppState,
    budget_id: &str,
) -> Result<Vec<RemovedTransactionView>, CommandError> {
    Ok(state
        .plaid_service()
        .list_removed_transactions(budget_id)
        .await?)
}

pub async fn plaid_keep_removed_transactions_inner(
    state: &AppState,
    ids: &[String],
) -> Result<i64, CommandError> {
    Ok(state.plaid_service().keep_removed_transactions(ids).await?)
}

pub async fn plaid_confirm_remove_transactions_inner(
    state: &AppState,
    budget_id: &str,
    ids: &[String],
) -> Result<ConfirmRemoveResult, CommandError> {
    Ok(state
        .plaid_service()
        .confirm_remove_transactions(budget_id, ids)
        .await?)
}

pub async fn plaid_sandbox_create_test_item_inner(
    state: &AppState,
) -> Result<PlaidSandboxItemResult, CommandError> {
    Ok(state.plaid_service().sandbox_create_test_item().await?)
}

pub async fn plaid_sandbox_reset_login_inner(
    state: &AppState,
    item_id: &str,
) -> Result<(), CommandError> {
    let svc = state.plaid_service();
    svc.sandbox_reset_login(item_id).await?;
    // Immediately check /item/get so UI reflects needs_reauth right away.
    svc.refresh_item_metadata_best_effort_pub(item_id).await;
    Ok(())
}

pub async fn plaid_list_pfc_mappings_inner(
    state: &AppState,
    budget_id: &str,
) -> Result<PlaidPfcMappingsOverview, CommandError> {
    Ok(state.plaid_service().list_pfc_mappings(budget_id).await?)
}

pub async fn plaid_set_pfc_mapping_inner(
    state: &AppState,
    pfc_primary: &str,
    pfc_detailed: Option<&str>,
    category_id: &str,
) -> Result<(), CommandError> {
    Ok(state
        .plaid_service()
        .set_pfc_mapping(pfc_primary, pfc_detailed, category_id)
        .await?)
}

pub async fn plaid_delete_pfc_mapping_inner(
    state: &AppState,
    pfc_primary: &str,
    pfc_detailed: Option<&str>,
) -> Result<(), CommandError> {
    Ok(state
        .plaid_service()
        .delete_pfc_mapping(pfc_primary, pfc_detailed)
        .await?)
}

pub async fn plaid_learn_pfc_mapping_inner(
    state: &AppState,
    transaction_id: &str,
) -> Result<bool, CommandError> {
    Ok(state
        .plaid_service()
        .learn_from_categorization(transaction_id)
        .await?)
}

pub async fn plaid_get_recurring_preview_inner(
    state: &AppState,
    item_id: &str,
) -> Result<PlaidRecurringPreview, CommandError> {
    Ok(state
        .plaid_service()
        .get_plaid_recurring_preview(item_id)
        .await?)
}

pub async fn get_recurring_bills_inner(
    state: &AppState,
    budget_id: &str,
    days_ahead: Option<u32>,
) -> Result<Vec<RecurringBill>, CommandError> {
    let days = days_ahead.unwrap_or(30).clamp(1, 180);
    let excluded: HashSet<String> = HashSet::new();
    Ok(detect_recurring_bills(state.db.pool(), budget_id, days, &excluded).await?)
}

/// Host allowlist for the generic external URL opener (never arbitrary schemes/hosts).
pub fn is_allowed_external_url(url: &str) -> bool {
    if !url.starts_with("https://") {
        return false;
    }
    let rest = &url["https://".len()..];
    let host = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .split('@')
        .next_back()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    host == "plaid.com" || host.ends_with(".plaid.com")
}

pub fn open_external_https_url_inner(state: &AppState, url: &str) -> Result<(), CommandError> {
    if !is_allowed_external_url(url) {
        return Err(PlaidError::InvalidInput(
            "URL must be https:// on plaid.com (or a subdomain of plaid.com)".into(),
        )
        .into());
    }
    state
        .plaid_runtime
        .opener
        .open(url)
        .map_err(PlaidError::BrowserOpen)?;
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenExternalUrlResult {
    pub opened: bool,
}

// ---------------------------------------------------------------------------
// Tauri IPC wrappers (access_token / secret / public_token NEVER accepted from IPC)
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn plaid_get_config(state: State<'_, AppState>) -> Result<PlaidConfigView, CommandError> {
    plaid_get_config_inner(&state).await
}

#[tauri::command]
pub async fn plaid_save_config(
    patch: PlaidConfigPatch,
    state: State<'_, AppState>,
) -> Result<PlaidConfigView, CommandError> {
    plaid_save_config_inner(&state, patch).await
}

#[tauri::command]
pub async fn plaid_save_secret(
    secret: String,
    state: State<'_, AppState>,
) -> Result<PlaidSecretStatus, CommandError> {
    plaid_save_secret_inner(&state, secret).await
}

#[tauri::command]
pub async fn plaid_clear_secret(
    state: State<'_, AppState>,
) -> Result<PlaidSecretStatus, CommandError> {
    plaid_clear_secret_inner(&state).await
}

#[tauri::command]
pub async fn plaid_test_credentials(
    state: State<'_, AppState>,
) -> Result<PlaidTestCredentialsResult, CommandError> {
    plaid_test_credentials_inner(&state).await
}

#[tauri::command]
pub async fn plaid_start_link(
    state: State<'_, AppState>,
) -> Result<PlaidStartLinkResult, CommandError> {
    plaid_start_link_inner(&state).await
}

#[tauri::command]
pub async fn plaid_get_link_session(
    session_id: String,
    state: State<'_, AppState>,
) -> Result<PlaidLinkSessionStatus, CommandError> {
    plaid_get_link_session_inner(&state, &session_id).await
}

#[tauri::command]
pub async fn plaid_cancel_link_session(
    session_id: String,
    state: State<'_, AppState>,
) -> Result<PlaidLinkSessionStatus, CommandError> {
    plaid_cancel_link_session_inner(&state, &session_id).await
}

#[tauri::command]
pub async fn plaid_start_update_mode(
    item_id: String,
    state: State<'_, AppState>,
) -> Result<PlaidStartLinkResult, CommandError> {
    plaid_start_update_mode_inner(&state, &item_id).await
}

#[tauri::command]
pub async fn plaid_list_account_mapping(
    item_id: String,
    budget_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<Vec<PlaidAccountMappingRow>, CommandError> {
    plaid_list_account_mapping_inner(&state, &item_id, budget_id.as_deref()).await
}

#[tauri::command]
pub async fn plaid_confirm_account_mapping(
    item_id: String,
    decisions: Vec<PlaidMappingDecision>,
    budget_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<PlaidSyncSummary, CommandError> {
    plaid_confirm_account_mapping_inner(&state, &item_id, decisions, budget_id.as_deref()).await
}

#[tauri::command]
pub async fn plaid_list_items(
    state: State<'_, AppState>,
) -> Result<Vec<PlaidItemView>, CommandError> {
    plaid_list_items_inner(&state).await
}

#[tauri::command]
pub async fn plaid_sync_now(
    item_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<Vec<PlaidSyncSummary>, CommandError> {
    plaid_sync_now_inner(&state, item_id.as_deref()).await
}

#[tauri::command]
pub async fn plaid_force_refresh(
    item_id: String,
    state: State<'_, AppState>,
) -> Result<String, CommandError> {
    plaid_force_refresh_inner(&state, &item_id).await
}

#[tauri::command]
pub async fn plaid_disconnect_item(
    item_id: String,
    mode: String,
    state: State<'_, AppState>,
) -> Result<PlaidDisconnectResult, CommandError> {
    plaid_disconnect_item_inner(&state, &item_id, &mode).await
}

#[tauri::command]
pub async fn plaid_list_removed_transactions(
    budget_id: String,
    state: State<'_, AppState>,
) -> Result<Vec<RemovedTransactionView>, CommandError> {
    plaid_list_removed_transactions_inner(&state, &budget_id).await
}

#[tauri::command]
pub async fn plaid_keep_removed_transactions(
    ids: Vec<String>,
    state: State<'_, AppState>,
) -> Result<i64, CommandError> {
    plaid_keep_removed_transactions_inner(&state, &ids).await
}

#[tauri::command]
pub async fn plaid_confirm_remove_transactions(
    budget_id: String,
    ids: Vec<String>,
    state: State<'_, AppState>,
) -> Result<ConfirmRemoveResult, CommandError> {
    plaid_confirm_remove_transactions_inner(&state, &budget_id, &ids).await
}

#[tauri::command]
pub async fn plaid_sandbox_create_test_item(
    state: State<'_, AppState>,
) -> Result<PlaidSandboxItemResult, CommandError> {
    plaid_sandbox_create_test_item_inner(&state).await
}

#[tauri::command]
pub async fn plaid_sandbox_reset_login(
    item_id: String,
    state: State<'_, AppState>,
) -> Result<(), CommandError> {
    plaid_sandbox_reset_login_inner(&state, &item_id).await
}

#[tauri::command]
pub async fn plaid_list_pfc_mappings(
    budget_id: String,
    state: State<'_, AppState>,
) -> Result<PlaidPfcMappingsOverview, CommandError> {
    plaid_list_pfc_mappings_inner(&state, &budget_id).await
}

#[tauri::command]
pub async fn plaid_set_pfc_mapping(
    pfc_primary: String,
    pfc_detailed: Option<String>,
    category_id: String,
    state: State<'_, AppState>,
) -> Result<(), CommandError> {
    plaid_set_pfc_mapping_inner(&state, &pfc_primary, pfc_detailed.as_deref(), &category_id).await
}

#[tauri::command]
pub async fn plaid_delete_pfc_mapping(
    pfc_primary: String,
    pfc_detailed: Option<String>,
    state: State<'_, AppState>,
) -> Result<(), CommandError> {
    plaid_delete_pfc_mapping_inner(&state, &pfc_primary, pfc_detailed.as_deref()).await
}

#[tauri::command]
pub async fn plaid_learn_pfc_mapping(
    transaction_id: String,
    state: State<'_, AppState>,
) -> Result<bool, CommandError> {
    plaid_learn_pfc_mapping_inner(&state, &transaction_id).await
}

#[tauri::command]
pub async fn plaid_get_recurring_preview(
    item_id: String,
    state: State<'_, AppState>,
) -> Result<PlaidRecurringPreview, CommandError> {
    plaid_get_recurring_preview_inner(&state, &item_id).await
}

#[tauri::command]
pub async fn get_recurring_bills(
    budget_id: String,
    days_ahead: Option<u32>,
    state: State<'_, AppState>,
) -> Result<Vec<RecurringBill>, CommandError> {
    get_recurring_bills_inner(&state, &budget_id, days_ahead).await
}

#[tauri::command]
pub async fn open_external_https_url(
    url: String,
    state: State<'_, AppState>,
) -> Result<OpenExternalUrlResult, CommandError> {
    open_external_https_url_inner(&state, &url)?;
    Ok(OpenExternalUrlResult { opened: true })
}
