// Convention: `*_inner` functions are the single CommandError-normalizing seam and the
// integration-test entry points; the `#[tauri::command]` wrappers only forward to them.

use crate::ipc_command;
use crate::simplefin::types::*;
use crate::simplefin::SimplefinError;
use crate::state::AppState;

use super::core::CommandError;

pub const SIMPLEFIN_BRIDGE_URL: &str = "https://beta-bridge.simplefin.org/";

// ---------------------------------------------------------------------------
// Inner testable functions (no Tauri runtime required)
// ---------------------------------------------------------------------------

#[ipc_command]
pub async fn simplefin_get_config_inner(
    state: &AppState,
) -> Result<SimplefinConfigView, CommandError> {
    Ok(state.simplefin_service().get_config().await?)
}

#[ipc_command]
pub async fn simplefin_save_config_inner(
    state: &AppState,
    patch: SimplefinConfigPatch,
) -> Result<SimplefinConfigView, CommandError> {
    Ok(state.simplefin_service().save_config(patch).await?)
}

#[ipc_command]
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

#[ipc_command]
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

#[ipc_command]
pub async fn simplefin_list_connections_inner(
    state: &AppState,
) -> Result<Vec<SimplefinConnectionView>, CommandError> {
    Ok(state.simplefin_service().list_connections().await?)
}

#[ipc_command]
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

#[ipc_command]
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

#[ipc_command]
pub async fn simplefin_sync_now_inner(
    state: &AppState,
    connection_id: Option<&str>,
) -> Result<Vec<SimplefinSyncSummary>, CommandError> {
    Ok(state.simplefin_service().sync_now(connection_id).await?)
}

#[ipc_command]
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

#[ipc_command]
pub async fn simplefin_open_bridge_inner(state: &AppState) -> Result<(), CommandError> {
    state
        .simplefin_runtime
        .opener
        .open(SIMPLEFIN_BRIDGE_URL)
        .map_err(SimplefinError::BrowserOpen)?;
    Ok(())
}
