use serde_json::Value;

use crate::backup::encrypted::{
    create_encrypted_backup as create_backup_impl, inspect_encrypted_backup as inspect_backup_impl,
    restore_encrypted_backup as restore_backup_impl, BackupInspection, CreateBackupResult,
    RestoreResult,
};
use crate::backup::{
    export_budget_allocations_csv_tx, export_categories_csv_tx, export_full_json_value,
    export_transactions_csv_tx, import_full_json_tx, preview_full_json_value,
    read_json_envelope_file, ExportResult, ImportFullJsonPreview, ImportFullJsonResult,
};
use crate::db::budgets::Budget;
use crate::demo::{
    create_demo_budget as build_demo_budget, remove_demo_budgets as remove_demo_impl,
    RemoveDemoResult,
};
use crate::ledger::{new_id, LedgerError};
use crate::state::AppState;

use super::core::CommandError;

fn write_json_file(path: &str, v: &Value) -> Result<usize, LedgerError> {
    let bytes = serde_json::to_vec_pretty(v)
        .map_err(|e| LedgerError::validation(format!("serialize JSON failed: {e}")))?;
    let p = std::path::Path::new(path);
    if let Some(parent) = p.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|e| LedgerError::validation(format!("create export dir failed: {e}")))?;
    }
    let tmp = parent_join(p.parent(), &format!(".bbk-json-{}.tmp", new_id()));
    {
        use std::io::Write;
        let mut opts = std::fs::OpenOptions::new();
        opts.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts
            .open(&tmp)
            .map_err(|e| LedgerError::validation(format!("write export failed: {e}")))?;
        f.write_all(&bytes)
            .and_then(|_| f.sync_all())
            .map_err(|e| LedgerError::validation(format!("write export failed: {e}")))?;
    }
    std::fs::rename(&tmp, p)
        .map_err(|e| LedgerError::validation(format!("finalize export failed: {e}")))?;
    Ok(bytes.len())
}

fn parent_join(parent: Option<&std::path::Path>, name: &str) -> std::path::PathBuf {
    match parent.filter(|d| !d.as_os_str().is_empty()) {
        Some(d) => d.join(name),
        None => std::path::PathBuf::from(name),
    }
}

pub async fn export_transactions_csv_inner(
    state: &AppState,
    budget_id: &str,
    path: &str,
) -> Result<ExportResult, CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let res = export_transactions_csv_tx(&mut tx, budget_id, path).await?;
    tx.commit().await?;
    Ok(res)
}

pub async fn export_budget_allocations_csv_inner(
    state: &AppState,
    budget_id: &str,
    path: &str,
    month: Option<&str>,
    end_month: Option<&str>,
) -> Result<ExportResult, CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let res = export_budget_allocations_csv_tx(&mut tx, budget_id, path, month, end_month).await?;
    tx.commit().await?;
    Ok(res)
}

pub async fn export_categories_csv_inner(
    state: &AppState,
    budget_id: &str,
    path: &str,
) -> Result<ExportResult, CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let res = export_categories_csv_tx(&mut tx, budget_id, path).await?;
    tx.commit().await?;
    Ok(res)
}

pub async fn export_full_json_inner(
    state: &AppState,
    budget_id: &str,
    path: &str,
) -> Result<ExportResult, CommandError> {
    let v = export_full_json_value(state.db.pool(), budget_id, &state.version).await?;
    let row_count = v
        .get("transactions")
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0);
    write_json_file(path, &v)?;
    Ok(ExportResult {
        path: path.to_string(),
        row_count,
    })
}

pub async fn import_full_json_preview_inner(
    path: &str,
) -> Result<ImportFullJsonPreview, CommandError> {
    let v = read_json_envelope_file(path)?;
    Ok(preview_full_json_value(&v)?)
}

pub async fn import_full_json_inner(
    state: &AppState,
    path: &str,
    new_budget_name: Option<&str>,
) -> Result<ImportFullJsonResult, CommandError> {
    let v = read_json_envelope_file(path)?;
    let mut tx = state.db.pool().begin().await?;
    let res = import_full_json_tx(&mut tx, &v, new_budget_name).await?;
    tx.commit().await?;
    Ok(res)
}

pub async fn create_encrypted_backup_inner(
    state: &AppState,
    path: &str,
    passphrase: &str,
) -> Result<CreateBackupResult, CommandError> {
    Ok(create_backup_impl(&state.db, &state.version, path, passphrase).await?)
}

pub async fn inspect_encrypted_backup_inner(
    state: &AppState,
    path: &str,
    passphrase: &str,
) -> Result<BackupInspection, CommandError> {
    Ok(inspect_backup_impl(&state.db, path, passphrase).await?)
}

pub async fn restore_encrypted_backup_inner(
    state: &AppState,
    path: &str,
    passphrase: &str,
    mode: &str,
) -> Result<RestoreResult, CommandError> {
    Ok(restore_backup_impl(&state.db, path, passphrase, mode).await?)
}

pub async fn create_demo_budget_inner(state: &AppState) -> Result<Budget, CommandError> {
    Ok(build_demo_budget(state).await?)
}

pub async fn remove_demo_budgets_inner(state: &AppState) -> Result<RemoveDemoResult, CommandError> {
    Ok(remove_demo_impl(state).await?)
}

// ---------------------------------------------------------------------------
// Tauri command handlers.
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn export_transactions_csv(
    budget_id: String,
    path: String,
    state: tauri::State<'_, AppState>,
) -> Result<ExportResult, CommandError> {
    export_transactions_csv_inner(&state, &budget_id, &path).await
}

#[tauri::command]
pub async fn export_budget_allocations_csv(
    budget_id: String,
    path: String,
    month: Option<String>,
    end_month: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<ExportResult, CommandError> {
    export_budget_allocations_csv_inner(
        &state,
        &budget_id,
        &path,
        month.as_deref(),
        end_month.as_deref(),
    )
    .await
}

#[tauri::command]
pub async fn export_categories_csv(
    budget_id: String,
    path: String,
    state: tauri::State<'_, AppState>,
) -> Result<ExportResult, CommandError> {
    export_categories_csv_inner(&state, &budget_id, &path).await
}

#[tauri::command]
pub async fn export_full_json(
    budget_id: String,
    path: String,
    state: tauri::State<'_, AppState>,
) -> Result<ExportResult, CommandError> {
    export_full_json_inner(&state, &budget_id, &path).await
}

#[tauri::command]
pub async fn import_full_json_preview(path: String) -> Result<ImportFullJsonPreview, CommandError> {
    import_full_json_preview_inner(&path).await
}

#[tauri::command]
pub async fn import_full_json(
    path: String,
    new_budget_name: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<ImportFullJsonResult, CommandError> {
    import_full_json_inner(&state, &path, new_budget_name.as_deref()).await
}

#[tauri::command]
pub async fn create_encrypted_backup(
    path: String,
    passphrase: String,
    state: tauri::State<'_, AppState>,
) -> Result<CreateBackupResult, CommandError> {
    create_encrypted_backup_inner(&state, &path, &passphrase).await
}

#[tauri::command]
pub async fn inspect_encrypted_backup(
    path: String,
    passphrase: String,
    state: tauri::State<'_, AppState>,
) -> Result<BackupInspection, CommandError> {
    inspect_encrypted_backup_inner(&state, &path, &passphrase).await
}

#[tauri::command]
pub async fn restore_encrypted_backup(
    path: String,
    passphrase: String,
    mode: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<RestoreResult, CommandError> {
    restore_encrypted_backup_inner(
        &state,
        &path,
        &passphrase,
        mode.as_deref().unwrap_or("replace_current_database"),
    )
    .await
}

#[tauri::command]
pub async fn create_demo_budget(state: tauri::State<'_, AppState>) -> Result<Budget, CommandError> {
    create_demo_budget_inner(&state).await
}

#[tauri::command]
pub async fn remove_demo_budgets(
    state: tauri::State<'_, AppState>,
) -> Result<RemoveDemoResult, CommandError> {
    remove_demo_budgets_inner(&state).await
}
