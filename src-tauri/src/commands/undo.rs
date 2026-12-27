use crate::db::undo::{
    get_budget_revision as get_budget_revision_db, list_change_batches as list_change_batches_db,
    undo_batch_tx, ChangeBatch, UndoResult,
};
use crate::ledger::LedgerError;
use crate::state::AppState;

use super::core::CommandError;

pub async fn list_change_batches_inner(
    state: &AppState,
    budget_id: &str,
    limit: i64,
) -> Result<Vec<ChangeBatch>, CommandError> {
    Ok(list_change_batches_db(state.db.pool(), budget_id, limit).await?)
}

pub async fn undo_change_batch_inner(
    state: &AppState,
    budget_id: &str,
    batch_id: Option<&str>,
) -> Result<UndoResult, CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let target_id = match batch_id {
        Some(id) => id.to_string(),
        None => sqlx::query_scalar::<_, String>(
            "SELECT id FROM change_batches WHERE budget_id = ?1 AND undone_at IS NULL \
                 ORDER BY applied_revision DESC, applied_at DESC, rowid DESC LIMIT 1",
        )
        .bind(budget_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| LedgerError::validation("nothing to undo"))?,
    };
    let result = undo_batch_tx(&mut tx, &target_id).await?;
    if result.budget_id != budget_id {
        return Err(LedgerError::validation("change batch belongs to a different budget").into());
    }
    // Keep import batch history in sync when an import batch is undone via Undo History.
    sqlx::query(
        "UPDATE import_batches SET status = 'rolled_back', rolled_back_at = ?2 WHERE change_batch_id = ?1 AND status = 'committed'",
    )
    .bind(&target_id)
    .bind(crate::ledger::now_iso())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(result)
}

pub async fn get_budget_revision_inner(
    state: &AppState,
    budget_id: &str,
) -> Result<i64, CommandError> {
    Ok(get_budget_revision_db(state.db.pool(), budget_id).await?)
}

#[tauri::command]
pub async fn list_change_batches(
    budget_id: String,
    limit: Option<i64>,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<ChangeBatch>, CommandError> {
    list_change_batches_inner(&state, &budget_id, limit.unwrap_or(50)).await
}

#[tauri::command]
pub async fn undo_change_batch(
    budget_id: String,
    batch_id: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<UndoResult, CommandError> {
    undo_change_batch_inner(&state, &budget_id, batch_id.as_deref()).await
}

#[tauri::command]
pub async fn get_budget_revision(
    budget_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<i64, CommandError> {
    get_budget_revision_inner(&state, &budget_id).await
}
