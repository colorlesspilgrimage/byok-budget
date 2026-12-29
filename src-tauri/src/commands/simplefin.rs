// Convention: `*_inner` functions are the single CommandError-normalizing seam and the
// integration-test entry points; the `#[tauri::command]` wrappers only forward to them.

use tauri::State;

use crate::simplefin::types::*;
use crate::simplefin::SimplefinError;
use crate::state::AppState;

use super::core::CommandError;

pub const SIMPLEFIN_BRIDGE_URL: &str = "https://beta-bridge.simplefin.org/";

// ---------------------------------------------------------------------------
// Inner testable functions (no Tauri runtime required)
// ---------------------------------------------------------------------------

pub async fn simplefin_get_config_inner(
    state: &AppState,
) -> Result<SimplefinConfigView, CommandError> {
    Ok(state.simplefin_service().get_config().await?)
}

pub async fn simplefin_save_config_inner(
    state: &AppState,
    patch: SimplefinConfigPatch,
) -> Result<SimplefinConfigView, CommandError> {
    Ok(state.simplefin_service().save_config(patch).await?)
}

pub async fn simplefin_connect_token_inner(
    state: &AppState,
    token: &str,
    budget_id: Option<&str>,
) -> Result<SimplefinConnectResult, CommandError> {
    Ok(state
        .simplefin_service()
        .connect_token(token, budget_id)
        .await?)
}

pub async fn simplefin_reconnect_token_inner(
    state: &AppState,
    connection_id: &str,
    token: &str,
) -> Result<SimplefinSyncSummary, CommandError> {
    Ok(state
        .simplefin_service()
        .reconnect_token(connection_id, token)
        .await?)
}

pub async fn simplefin_list_connections_inner(
    state: &AppState,
) -> Result<Vec<SimplefinConnectionView>, CommandError> {
    Ok(state.simplefin_service().list_connections().await?)
}

pub async fn simplefin_list_account_mapping_inner(
    state: &AppState,
    connection_id: &str,
    budget_id: Option<&str>,
) -> Result<Vec<SimplefinAccountMappingRow>, CommandError> {
    Ok(state
        .simplefin_service()
        .list_account_mapping(connection_id, budget_id)
        .await?)
}

pub async fn simplefin_confirm_account_mapping_inner(
    state: &AppState,
    connection_id: &str,
    decisions: Vec<SimplefinMappingDecision>,
    budget_id: Option<&str>,
) -> Result<SimplefinSyncSummary, CommandError> {
    Ok(state
        .simplefin_service()
        .confirm_account_mapping(connection_id, decisions, budget_id)
        .await?)
}

pub async fn simplefin_sync_now_inner(
    state: &AppState,
    connection_id: Option<&str>,
) -> Result<Vec<SimplefinSyncSummary>, CommandError> {
    Ok(state.simplefin_service().sync_now(connection_id).await?)
}

pub async fn simplefin_disconnect_connection_inner(
    state: &AppState,
    connection_id: &str,
    mode: &str,
) -> Result<SimplefinDisconnectResult, CommandError> {
    Ok(state
        .simplefin_service()
        .disconnect_connection(connection_id, mode)
        .await?)
}

pub async fn simplefin_open_bridge_inner(state: &AppState) -> Result<(), CommandError> {
    state
        .simplefin_runtime
        .opener
        .open(SIMPLEFIN_BRIDGE_URL)
        .map_err(SimplefinError::BrowserOpen)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Tauri IPC wrappers
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn simplefin_get_config(
    state: State<'_, AppState>,
) -> Result<SimplefinConfigView, CommandError> {
    simplefin_get_config_inner(&state).await
}

#[tauri::command]
pub async fn simplefin_save_config(
    patch: SimplefinConfigPatch,
    state: State<'_, AppState>,
) -> Result<SimplefinConfigView, CommandError> {
    simplefin_save_config_inner(&state, patch).await
}

#[tauri::command]
pub async fn simplefin_connect_token(
    token: String,
    budget_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<SimplefinConnectResult, CommandError> {
    simplefin_connect_token_inner(&state, &token, budget_id.as_deref()).await
}

#[tauri::command]
pub async fn simplefin_reconnect_token(
    connection_id: String,
    token: String,
    state: State<'_, AppState>,
) -> Result<SimplefinSyncSummary, CommandError> {
    simplefin_reconnect_token_inner(&state, &connection_id, &token).await
}

#[tauri::command]
pub async fn simplefin_list_connections(
    state: State<'_, AppState>,
) -> Result<Vec<SimplefinConnectionView>, CommandError> {
    simplefin_list_connections_inner(&state).await
}

#[tauri::command]
pub async fn simplefin_list_account_mapping(
    connection_id: String,
    budget_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<Vec<SimplefinAccountMappingRow>, CommandError> {
    simplefin_list_account_mapping_inner(&state, &connection_id, budget_id.as_deref()).await
}

#[tauri::command]
pub async fn simplefin_confirm_account_mapping(
    connection_id: String,
    decisions: Vec<SimplefinMappingDecision>,
    budget_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<SimplefinSyncSummary, CommandError> {
    simplefin_confirm_account_mapping_inner(&state, &connection_id, decisions, budget_id.as_deref())
        .await
}

#[tauri::command]
pub async fn simplefin_sync_now(
    connection_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<Vec<SimplefinSyncSummary>, CommandError> {
    simplefin_sync_now_inner(&state, connection_id.as_deref()).await
}

#[tauri::command]
pub async fn simplefin_disconnect_connection(
    connection_id: String,
    mode: String,
    state: State<'_, AppState>,
) -> Result<SimplefinDisconnectResult, CommandError> {
    simplefin_disconnect_connection_inner(&state, &connection_id, &mode).await
}

#[tauri::command]
pub async fn simplefin_open_bridge(state: State<'_, AppState>) -> Result<(), CommandError> {
    simplefin_open_bridge_inner(&state).await
}
