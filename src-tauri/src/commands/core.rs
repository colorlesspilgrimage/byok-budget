use serde::Serialize;

use crate::db::budgets::{self, Budget};
use crate::secrets::{vault_storage_key, SecretBackend, SecretError};
use crate::state::AppState;

#[derive(Debug, Serialize, thiserror::Error)]
#[error("{message}")]
pub struct CommandError {
    pub code: String,
    pub message: String,
}

impl CommandError {
    pub(crate) fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
        }
    }
}

impl From<sqlx::Error> for CommandError {
    fn from(e: sqlx::Error) -> Self {
        Self::new("db_error", e.to_string())
    }
}

impl From<budgets::BudgetError> for CommandError {
    fn from(e: budgets::BudgetError) -> Self {
        Self::new("invalid_budget", e.to_string())
    }
}

impl From<crate::ledger::LedgerError> for CommandError {
    fn from(e: crate::ledger::LedgerError) -> Self {
        use crate::ledger::LedgerError as E;
        let code = match &e {
            E::Sqlx(_) => "db_error",
            E::Validation(_) => "validation_error",
            E::NotFound(_) => "not_found",
            E::ReconciledLocked(_) => "reconciled_locked",
            E::UndoConflict(_) => "undo_conflict",
        };
        Self::new(code, e.to_string())
    }
}

impl From<crate::db::DbError> for CommandError {
    fn from(e: crate::db::DbError) -> Self {
        Self::new("db_error", e.to_string())
    }
}

impl From<crate::ai::AiError> for CommandError {
    fn from(e: crate::ai::AiError) -> Self {
        use crate::ai::AiError as E;
        let code = match &e {
            E::Config(_) => "validation_error",
            E::SsrfBlocked(_) => "ssrf_blocked",
            E::Auth(_) => "ai_auth_failed",
            E::Http { status, .. } if *status == 429 => "ai_rate_limited",
            E::Http { .. } => "ai_http_error",
            E::Network(_) => "ai_network_error",
            E::Timeout => "ai_timeout",
            E::TruncatedOutput { .. } => "ai_truncated_output",
            E::StructuredOutputFailed { .. } => "structured_output_failed",
            E::Cancelled => "ai_cancelled",
            E::CircuitOpen { .. } => "circuit_open",
            E::Unsupported(_) => "ai_unsupported",
            E::Database(_) => "db_error",
            E::Secret(_) => "secret_error",
        };
        let msg = e.to_string();
        let code_str = if msg.contains("ai_cost_cap_exceeded") {
            "ai_cost_cap_exceeded"
        } else if msg.contains("proposal_stale") {
            "proposal_stale"
        } else if msg.contains("proposal_expired") {
            "proposal_expired"
        } else if msg.contains("proposal_not_pending") {
            "proposal_not_pending"
        } else {
            code
        };
        Self::new(code_str, e.to_string())
    }
}

impl From<SecretError> for CommandError {
    fn from(e: SecretError) -> Self {
        let code = match e {
            SecretError::Locked => "vault_locked",
            SecretError::InvalidPassphrase => "invalid_passphrase",
            SecretError::InvalidInput(_) => "invalid_secret_input",
            SecretError::KeyringUnavailable(_) => "keyring_unavailable",
            _ => "secret_error",
        };
        Self::new(code, e.to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppHealth {
    pub version: String,
    pub db_path: String,
    pub db_ready: bool,
    pub secret_backend: SecretBackend,
    pub migration_count: i64,
    pub secret_vault_locked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretPutStatus {
    pub stored: bool,
    pub last4: String,
}

// ---------------------------------------------------------------------------
// Inner plain functions (unit-testable without a running Tauri runtime).
// ---------------------------------------------------------------------------

pub async fn get_app_health_inner(state: &AppState) -> Result<AppHealth, CommandError> {
    let migration_count = state.db.migration_count().await?;
    Ok(AppHealth {
        version: state.version.clone(),
        db_path: state.db.db_path().to_string_lossy().to_string(),
        db_ready: true,
        secret_backend: state.secrets.backend,
        migration_count,
        secret_vault_locked: state.secrets.is_vault_locked(),
    })
}

pub async fn list_budgets_inner(state: &AppState) -> Result<Vec<Budget>, CommandError> {
    Ok(budgets::list_budgets(state.db.pool()).await?)
}

pub async fn create_budget_inner(
    state: &AppState,
    name: &str,
    currency_code: &str,
) -> Result<Budget, CommandError> {
    Ok(budgets::create_budget(state.db.pool(), name, currency_code).await?)
}

pub async fn secret_put_status_inner(
    state: &AppState,
    label: &str,
    secret: &str,
) -> Result<SecretPutStatus, CommandError> {
    if secret.is_empty() {
        return Err(CommandError::new(
            "invalid_secret_input",
            "secret value must not be empty",
        ));
    }
    if secret.len() > 16 * 1024 {
        return Err(CommandError::new(
            "invalid_secret_input",
            "secret value exceeds 16 KiB limit",
        ));
    }
    let storage_key = vault_storage_key(label.trim())?;
    state.secrets.store().set_secret(&storage_key, secret)?;
    let last4: String = {
        let mut tail: Vec<char> = secret.chars().rev().take(4).collect();
        tail.reverse();
        tail.into_iter().collect()
    };
    Ok(SecretPutStatus {
        stored: true,
        last4,
    })
}

pub async fn secret_has_inner(state: &AppState, label: &str) -> Result<bool, CommandError> {
    let storage_key = vault_storage_key(label.trim())?;
    Ok(state.secrets.store().has_secret(&storage_key)?)
}

pub async fn secret_delete_inner(state: &AppState, label: &str) -> Result<(), CommandError> {
    let storage_key = vault_storage_key(label.trim())?;
    Ok(state.secrets.store().delete_secret(&storage_key)?)
}

pub async fn unlock_vault_inner(state: &AppState, passphrase: &str) -> Result<(), CommandError> {
    Ok(state.secrets.unlock_vault(passphrase)?)
}

// ---------------------------------------------------------------------------
// Thin Tauri command handlers.
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn get_app_health(state: tauri::State<'_, AppState>) -> Result<AppHealth, CommandError> {
    get_app_health_inner(&state).await
}

#[tauri::command]
pub async fn list_budgets(state: tauri::State<'_, AppState>) -> Result<Vec<Budget>, CommandError> {
    list_budgets_inner(&state).await
}

#[tauri::command]
pub async fn create_budget(
    name: String,
    currency_code: String,
    state: tauri::State<'_, AppState>,
) -> Result<Budget, CommandError> {
    create_budget_inner(&state, &name, &currency_code).await
}

#[tauri::command]
pub async fn secret_put_status(
    label: String,
    secret: String,
    state: tauri::State<'_, AppState>,
) -> Result<SecretPutStatus, CommandError> {
    secret_put_status_inner(&state, &label, &secret).await
}

#[tauri::command]
pub async fn secret_has(
    label: String,
    state: tauri::State<'_, AppState>,
) -> Result<bool, CommandError> {
    secret_has_inner(&state, &label).await
}

#[tauri::command]
pub async fn secret_delete(
    label: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), CommandError> {
    secret_delete_inner(&state, &label).await
}

#[tauri::command]
pub async fn unlock_vault(
    passphrase: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), CommandError> {
    unlock_vault_inner(&state, &passphrase).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;
    use crate::secrets::{MemorySecretStore, SecretBackend, SecretsState};
    use std::sync::Arc;

    async fn test_state(dir: &std::path::Path) -> AppState {
        let db = Db::open_at(&dir.join("budget.db")).await.unwrap();
        let secrets =
            SecretsState::with_store(Arc::new(MemorySecretStore::new()), SecretBackend::Keyring);
        let jobs = crate::jobs::JobRunner::new(db.pool().clone(), secrets.shared_store());
        let plaid_runtime = crate::plaid::PlaidRuntime::production(&db, secrets.shared_store());
        let simplefin_runtime = crate::simplefin::SimplefinRuntime::production();
        AppState {
            db,
            secrets,
            jobs,
            version: "0.1.0-test".to_string(),
            chat_cancels: Default::default(),
            plaid_runtime,
            simplefin_runtime,
            minimize_to_tray_on_close: Default::default(),
        }
    }

    #[tokio::test]
    async fn health_and_budget_commands() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let state = test_state(tmp.path()).await;
        let health = get_app_health_inner(&state).await?;
        assert_eq!(health.version, "0.1.0-test");
        assert!(health.db_ready);
        assert_eq!(health.migration_count, 11);
        assert_eq!(health.secret_backend, SecretBackend::Keyring);
        assert!(!health.secret_vault_locked);

        assert!(list_budgets_inner(&state).await?.is_empty());
        let b = create_budget_inner(&state, "Main", "EUR").await?;
        assert_eq!(b.currency_code, "EUR");
        assert_eq!(list_budgets_inner(&state).await?.len(), 1);
        Ok(())
    }

    #[tokio::test]
    async fn secret_commands_only_expose_last4_and_namespace_keys() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let state = test_state(tmp.path()).await;

        let res = secret_put_status_inner(&state, "openai", "sk-supersecret-99998888").await?;
        assert!(res.stored);
        assert_eq!(res.last4, "8888");

        assert!(secret_has_inner(&state, "openai").await?);
        assert!(!secret_has_inner(&state, "missing").await?);

        // Internal Rust-only get_secret confirms value stored under vault: namespace.
        assert_eq!(
            state
                .secrets
                .store()
                .get_secret("vault:openai")
                .unwrap()
                .as_deref(),
            Some("sk-supersecret-99998888")
        );
        // Caller cannot write to reserved plaid: namespace via vault commands.
        assert!(secret_put_status_inner(&state, "plaid:foo", "bad")
            .await
            .is_err());

        secret_delete_inner(&state, "openai").await?;
        assert!(!secret_has_inner(&state, "openai").await?);

        assert!(secret_put_status_inner(&state, "ok", "").await.is_err());
        Ok(())
    }

    #[tokio::test]
    async fn last4_handles_short_and_unicode_secrets() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let state = test_state(tmp.path()).await;
        assert_eq!(
            secret_put_status_inner(&state, "short", "ab").await?.last4,
            "ab"
        );
        assert_eq!(
            secret_put_status_inner(&state, "uni", "é🔑xyz")
                .await?
                .last4,
            "🔑xyz"
        );
        Ok(())
    }
}
