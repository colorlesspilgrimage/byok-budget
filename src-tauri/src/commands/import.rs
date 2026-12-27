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

/// Narrow native GTK file dialogs (uses Tauri's already-linked gtk 0.19 stack on Linux,
/// so no Tauri dialog plugin and no extra capabilities are added).
/// Synchronous Tauri commands run on the main thread, where GTK must be called.
#[cfg(target_os = "linux")]
fn run_gtk_picker(
    title: &str,
    action: gtk::FileChooserAction,
    accept_label: &str,
    default_name: Option<&str>,
    filters: Vec<(&str, &[&str])>,
) -> Option<String> {
    use gtk::prelude::*;

    let chooser = gtk::FileChooserNative::new(
        Some(title),
        None::<&gtk::Window>,
        action,
        Some(accept_label),
        Some("_Cancel"),
    );
    if action == gtk::FileChooserAction::Save {
        chooser.set_do_overwrite_confirmation(true);
        if let Some(name) = default_name {
            chooser.set_current_name(name);
        }
    }
    for (label, patterns) in filters {
        let filter = gtk::FileFilter::new();
        filter.set_name(Some(label));
        for pat in patterns {
            filter.add_pattern(pat);
        }
        chooser.add_filter(filter);
    }

    let response = chooser.run();
    if response == gtk::ResponseType::Accept {
        chooser.filename().map(|p| p.to_string_lossy().into_owned())
    } else {
        None
    }
}

#[cfg(not(target_os = "linux"))]
fn run_gtk_picker(
    _title: &str,
    _action: (),
    _accept_label: &str,
    _default_name: Option<&str>,
    _filters: Vec<(&str, &[&str])>,
) -> Option<String> {
    None
}

#[tauri::command]
pub fn pick_csv_file() -> Result<Option<String>, CommandError> {
    #[cfg(target_os = "linux")]
    {
        Ok(run_gtk_picker(
            "Choose CSV file to import",
            gtk::FileChooserAction::Open,
            "_Open",
            None,
            vec![("CSV files", &["*.csv"]), ("All files", &["*"])],
        ))
    }
    #[cfg(not(target_os = "linux"))]
    Ok(None)
}

#[tauri::command]
pub fn pick_save_path(
    default_name: Option<String>,
    extension: Option<String>,
    label: Option<String>,
) -> Result<Option<String>, CommandError> {
    #[cfg(target_os = "linux")]
    {
        let ext = extension
            .as_deref()
            .unwrap_or("csv")
            .trim_start_matches('.')
            .to_string();
        let pattern = format!("*.{ext}");
        let picked = run_gtk_picker(
            "Choose save location",
            gtk::FileChooserAction::Save,
            "_Save",
            default_name.as_deref(),
            vec![(
                label.as_deref().unwrap_or("Export file"),
                &[pattern.as_str()],
            )],
        );
        Ok(picked.map(|mut p| {
            let suffix = format!(".{ext}");
            if !p.to_lowercase().ends_with(&suffix.to_lowercase()) {
                p.push_str(&suffix);
            }
            p
        }))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (default_name, extension, label);
        Ok(None)
    }
}

#[tauri::command]
pub fn pick_backup_file() -> Result<Option<String>, CommandError> {
    #[cfg(target_os = "linux")]
    {
        Ok(run_gtk_picker(
            "Choose encrypted backup file",
            gtk::FileChooserAction::Open,
            "_Open",
            None,
            vec![
                ("BYOK Budget encrypted backup", &["*.bbkp"]),
                ("All files", &["*"]),
            ],
        ))
    }
    #[cfg(not(target_os = "linux"))]
    Ok(None)
}
