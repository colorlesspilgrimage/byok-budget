use crate::importer::service::{
    commit_csv_import_tx, list_import_batches_pool, preview_csv_file_tx, preview_csv_text_tx_inner,
    rollback_import_batch_tx,
};
use crate::importer::{
    csv_presets as builtin_csv_presets, CommitCsvImportInput, CommitCsvImportResult, CsvMapping,
    CsvPreset, CsvPreview, ImportBatch, ImportBatchRollbackReport,
};
use crate::state::AppState;

use super::core::CommandError;

pub async fn preview_csv_file_inner(
    state: &AppState,
    path: &str,
    account_id: &str,
    mapping: &CsvMapping,
) -> Result<CsvPreview, CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let res = preview_csv_file_tx(&mut tx, path, account_id, mapping).await?;
    tx.commit().await?;
    Ok(res)
}

pub async fn preview_csv_text_inner(
    state: &AppState,
    text: &str,
    account_id: &str,
    mapping: &CsvMapping,
) -> Result<CsvPreview, CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let res = preview_csv_text_tx_inner(&mut tx, text, account_id, mapping).await?;
    tx.commit().await?;
    Ok(res)
}

pub async fn commit_csv_import_inner(
    state: &AppState,
    input: &CommitCsvImportInput,
) -> Result<CommitCsvImportResult, CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let res = commit_csv_import_tx(&mut tx, input).await?;
    tx.commit().await?;
    Ok(res)
}

pub async fn rollback_import_batch_inner(
    state: &AppState,
    batch_id: &str,
) -> Result<ImportBatchRollbackReport, CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let res = rollback_import_batch_tx(&mut tx, batch_id).await?;
    tx.commit().await?;
    Ok(res)
}

pub async fn list_import_batches_inner(
    state: &AppState,
    budget_id: &str,
) -> Result<Vec<ImportBatch>, CommandError> {
    Ok(list_import_batches_pool(state.db.pool(), budget_id).await?)
}

pub fn csv_presets_inner() -> Vec<CsvPreset> {
    builtin_csv_presets()
}

// ---------------------------------------------------------------------------
// Thin Tauri commands (including narrow native file dialogs with CSV/backup filters).
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn csv_presets() -> Vec<CsvPreset> {
    csv_presets_inner()
}

#[tauri::command]
pub async fn preview_csv_file(
    path: String,
    account_id: String,
    mapping: CsvMapping,
    state: tauri::State<'_, AppState>,
) -> Result<CsvPreview, CommandError> {
    preview_csv_file_inner(&state, &path, &account_id, &mapping).await
}

#[tauri::command]
pub async fn preview_csv_text(
    text: String,
    account_id: String,
    mapping: CsvMapping,
    state: tauri::State<'_, AppState>,
) -> Result<CsvPreview, CommandError> {
    preview_csv_text_inner(&state, &text, &account_id, &mapping).await
}

#[tauri::command]
pub async fn commit_csv_import(
    input: CommitCsvImportInput,
    state: tauri::State<'_, AppState>,
) -> Result<CommitCsvImportResult, CommandError> {
    commit_csv_import_inner(&state, &input).await
}

#[tauri::command]
pub async fn rollback_import_batch(
    batch_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<ImportBatchRollbackReport, CommandError> {
    rollback_import_batch_inner(&state, &batch_id).await
}

#[tauri::command]
pub async fn list_import_batches(
    budget_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<ImportBatch>, CommandError> {
    list_import_batches_inner(&state, &budget_id).await
}
