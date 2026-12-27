//! Strictly allowlisted boolean app flags stored in `app_settings`.
//! Values are stored as raw `"true"` / `"false"` strings (also valid JSON booleans).

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;

use sqlx::SqlitePool;

use crate::state::AppState;

use super::core::CommandError;

pub const ONBOARDING_COMPLETED: &str = "onboarding_completed";
pub const MINIMIZE_TO_TRAY_ON_CLOSE: &str = "minimize_to_tray_on_close";
pub const NOTIFICATIONS_ENABLED: &str = "notifications_enabled";
pub const AUTO_CHECK_UPDATES: &str = "auto_check_updates";

pub const ALLOWED_APP_FLAGS: [&str; 4] = [
    ONBOARDING_COMPLETED,
    MINIMIZE_TO_TRAY_ON_CLOSE,
    NOTIFICATIONS_ENABLED,
    AUTO_CHECK_UPDATES,
];

pub fn is_allowed_flag_key(key: &str) -> bool {
    ALLOWED_APP_FLAGS.contains(&key)
}

pub fn validate_app_flag(key: &str, value: &str) -> Result<(), CommandError> {
    if !is_allowed_flag_key(key) {
        return Err(CommandError::new(
            "invalid_app_flag_key",
            format!("app flag '{key}' is not in the allowlist of user-toggleable flags"),
        ));
    }
    if value != "true" && value != "false" {
        return Err(CommandError::new(
            "invalid_app_flag_value",
            "app flag value must be exactly \"true\" or \"false\"",
        ));
    }
    Ok(())
}

pub async fn read_bool_flag(pool: &SqlitePool, key: &str, default: bool) -> bool {
    if !is_allowed_flag_key(key) {
        return default;
    }
    let raw: Option<String> =
        sqlx::query_scalar("SELECT value_json FROM app_settings WHERE key = ?1")
            .bind(key)
            .fetch_optional(pool)
            .await
            .unwrap_or(None);
    raw.as_deref()
        .map(|v| v.trim_matches('"').trim() == "true")
        .unwrap_or(default)
}

pub async fn get_app_flags_inner(
    pool: &SqlitePool,
) -> Result<BTreeMap<String, String>, CommandError> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT key, value_json FROM app_settings \
         WHERE key IN ('onboarding_completed', 'minimize_to_tray_on_close', 'notifications_enabled', 'auto_check_updates')",
    )
    .fetch_all(pool)
    .await?;
    let map: BTreeMap<String, String> = rows.into_iter().collect();
    Ok(ALLOWED_APP_FLAGS
        .iter()
        .map(|key| {
            let v = map
                .get(*key)
                .map(|v| v.trim_matches('"').to_string())
                .filter(|v| v == "true" || v == "false")
                .unwrap_or_else(|| "false".to_string());
            ((*key).to_string(), v)
        })
        .collect())
}

pub async fn set_app_flag_inner(
    state: &AppState,
    key: &str,
    value: &str,
) -> Result<BTreeMap<String, String>, CommandError> {
    validate_app_flag(key, value)?;
    sqlx::query(
        "INSERT INTO app_settings (key, value_json) VALUES (?1, ?2) \
         ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json",
    )
    .bind(key)
    .bind(value)
    .execute(state.db.pool())
    .await?;

    let enabled = value == "true";
    match key {
        MINIMIZE_TO_TRAY_ON_CLOSE => state
            .minimize_to_tray_on_close
            .store(enabled, Ordering::Relaxed),
        NOTIFICATIONS_ENABLED => state
            .notifications_enabled
            .store(enabled, Ordering::Relaxed),
        _ => {}
    }

    get_app_flags_inner(state.db.pool()).await
}

#[tauri::command]
pub async fn get_app_flags(
    state: tauri::State<'_, AppState>,
) -> Result<BTreeMap<String, String>, CommandError> {
    get_app_flags_inner(state.db.pool()).await
}

#[tauri::command]
pub async fn set_app_flag(
    key: String,
    value: String,
    state: tauri::State<'_, AppState>,
) -> Result<BTreeMap<String, String>, CommandError> {
    set_app_flag_inner(&state, &key, &value).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;
    use crate::secrets::{MemorySecretStore, SecretBackend, SecretsState};
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;

    async fn test_state(dir: &std::path::Path) -> AppState {
        let db = Db::open_at(&dir.join("budget.db")).await.unwrap();
        let secrets =
            SecretsState::with_store(Arc::new(MemorySecretStore::new()), SecretBackend::Keyring);
        let jobs = crate::jobs::JobRunner::new(db.pool().clone(), secrets.shared_store());
        let plaid_runtime = crate::plaid::PlaidRuntime::production(&db, secrets.shared_store());
        AppState {
            db,
            secrets,
            jobs,
            version: "1.0.0-test".to_string(),
            chat_cancels: Default::default(),
            plaid_runtime,
            minimize_to_tray_on_close: AtomicBool::new(false),
            notifications_enabled: AtomicBool::new(false),
        }
    }

    #[tokio::test]
    async fn flag_allowlist_and_boolean_values_enforced_and_persisted() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let state = test_state(tmp.path()).await;

        // Unknown / reserved keys rejected (never a generic settings writer).
        for bad_key in [
            "plaid_client_ids",
            "db_path",
            "foo",
            "onboarding_completed; DROP TABLE budgets--",
        ] {
            assert!(validate_app_flag(bad_key, "true").is_err());
            assert!(set_app_flag_inner(&state, bad_key, "true").await.is_err());
        }
        // Non-boolean string values rejected.
        for bad_val in ["TRUE", "1", "yes", "", "false\"", "0"] {
            assert!(validate_app_flag(ONBOARDING_COMPLETED, bad_val).is_err());
            assert!(set_app_flag_inner(&state, ONBOARDING_COMPLETED, bad_val)
                .await
                .is_err());
        }

        // Defaults all false on fresh DB.
        let initial = get_app_flags_inner(state.db.pool()).await?;
        assert_eq!(initial.len(), 4);
        assert!(initial.values().all(|v| v == "false"));

        // Known keys persist and update cached atomics immediately.
        let updated = set_app_flag_inner(&state, ONBOARDING_COMPLETED, "true").await?;
        assert_eq!(
            updated.get(ONBOARDING_COMPLETED).map(String::as_str),
            Some("true")
        );
        let updated = set_app_flag_inner(&state, MINIMIZE_TO_TRAY_ON_CLOSE, "true").await?;
        assert_eq!(
            updated.get(MINIMIZE_TO_TRAY_ON_CLOSE).map(String::as_str),
            Some("true")
        );
        assert!(state.minimize_to_tray_on_close.load(Ordering::Relaxed));

        set_app_flag_inner(&state, NOTIFICATIONS_ENABLED, "true").await?;
        assert!(state.notifications_enabled.load(Ordering::Relaxed));
        set_app_flag_inner(&state, NOTIFICATIONS_ENABLED, "false").await?;
        assert!(!state.notifications_enabled.load(Ordering::Relaxed));

        let reloaded = get_app_flags_inner(state.db.pool()).await?;
        assert_eq!(
            reloaded.get(ONBOARDING_COMPLETED).map(String::as_str),
            Some("true")
        );
        assert_eq!(
            reloaded.get(NOTIFICATIONS_ENABLED).map(String::as_str),
            Some("false")
        );
        // Other tables untouched.
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM budgets")
            .fetch_one(state.db.pool())
            .await?;
        assert_eq!(n, 0);
        Ok(())
    }
}
