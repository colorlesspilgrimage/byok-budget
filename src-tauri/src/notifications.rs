//! Permission-gated OS notifications sent strictly from the Rust core.
//!
//! All plugin calls are best-effort: under headless Xvfb or systems without a
//! notification daemon (`notify-osd` / D-Bus org.freedesktop.Notifications),
//! `.show()` errors are logged as warnings and never panic the app.

use chrono::{DateTime, Utc};
use sqlx::SqlitePool;
use tauri::AppHandle;
use tauri_plugin_notification::{NotificationExt, PermissionState};

pub const CONSENT_WARNING_DAYS: i64 = 14;

/// Pure throttle decision: send iff we have not already recorded this period marker.
pub fn should_send_notification(last_sent_key: Option<String>, today_key: &str) -> bool {
    last_sent_key.as_deref() != Some(today_key)
}

/// Pure consent-expiry check: returns the expiry calendar date (`YYYY-MM-DD`) when
/// consent expires at or before `now + window_days` (including already-expired).
pub fn consent_expiry_needs_notice(
    consent_expiration_time: Option<&str>,
    now: DateTime<Utc>,
    window_days: i64,
) -> Option<String> {
    let raw = consent_expiration_time?;
    let exp = DateTime::parse_from_rfc3339(raw).ok()?.with_timezone(&Utc);
    let limit = now + chrono::Duration::days(window_days);
    if exp <= limit {
        Some(exp.format("%Y-%m-%d").to_string())
    } else {
        None
    }
}

/// Atomically-style claim a per-item/per-kind notification slot for a period marker
/// in `app_settings` (keys `notified:<item_id>:<kind>`). Returns true only if the
/// marker differs from the previously recorded marker and persists the new marker.
pub async fn claim_notification_slot(
    pool: &SqlitePool,
    item_id: &str,
    kind: &str,
    marker: &str,
) -> Result<bool, sqlx::Error> {
    let key = format!("notified:{item_id}:{kind}");
    let last: Option<String> =
        sqlx::query_scalar("SELECT value_json FROM app_settings WHERE key = ?1")
            .bind(&key)
            .fetch_optional(pool)
            .await?;
    if !should_send_notification(last, marker) {
        return Ok(false);
    }
    sqlx::query(
        "INSERT INTO app_settings (key, value_json) VALUES (?1, ?2) \
         ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json",
    )
    .bind(&key)
    .bind(marker)
    .execute(pool)
    .await?;
    Ok(true)
}

async fn read_flag_from_db(pool: &SqlitePool, key: &str) -> bool {
    let raw: Option<String> =
        sqlx::query_scalar("SELECT value_json FROM app_settings WHERE key = ?1")
            .bind(key)
            .fetch_optional(pool)
            .await
            .unwrap_or(None);
    raw.as_deref()
        .map(|v| v.trim_matches('"').trim() == "true")
        .unwrap_or(false)
}

fn permission_state_str(state: PermissionState) -> String {
    match state {
        PermissionState::Granted => "granted",
        PermissionState::Denied => "denied",
        PermissionState::Prompt => "prompt",
        PermissionState::PromptWithRationale => "prompt-with-rationale",
    }
    .to_string()
}

/// Runs a single notification check pass over Plaid item health. Public for tests
/// and manual reuse; safe with zero items or disabled setting.
pub async fn run_notification_check_once(app: &AppHandle, pool: &SqlitePool) {
    if !read_flag_from_db(pool, "notifications_enabled").await {
        return;
    }
    match app.notification().permission_state() {
        Ok(PermissionState::Granted) => {}
        Ok(_) => return,
        Err(err) => {
            tracing::warn!("notification permission check failed: {err}");
            return;
        }
    }

    let rows: Vec<(String, Option<String>, String, Option<String>)> = sqlx::query_as(
        "SELECT item_id, institution_name, status, consent_expiration_time FROM plaid_items",
    )
    .fetch_all(pool)
    .await
    .unwrap_or_default();

    let now = Utc::now();
    let today = now.format("%Y-%m-%d").to_string();
    for (item_id, inst_name, status, consent_exp) in rows {
        let label = inst_name
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "Connected bank".to_string());

        if status == "needs_reauth" {
            match claim_notification_slot(pool, &item_id, "reauth", &today).await {
                Ok(true) => {
                    let res = app
                        .notification()
                        .builder()
                        .title("Bank login needs reconnection")
                        .body(format!(
                            "{label}: Plaid bank login expired or was revoked. Open Banks & Sync and use Reconnect (Update Mode) so you don't create a duplicate bank connection."
                        ))
                        .show();
                    if let Err(err) = res {
                        tracing::warn!("could not display reauth notification: {err}");
                    }
                }
                Ok(false) => {}
                Err(err) => tracing::warn!("notification dedupe query failed: {err}"),
            }
        }

        if let Some(exp_date) =
            consent_expiry_needs_notice(consent_exp.as_deref(), now, CONSENT_WARNING_DAYS)
        {
            let period_marker = format!("{today}:{exp_date}");
            match claim_notification_slot(pool, &item_id, "consent", &period_marker).await {
                Ok(true) => {
                    let res = app
                        .notification()
                        .builder()
                        .title("Bank consent expiring within 14 days")
                        .body(format!(
                            "{label}: Plaid bank consent expires on {exp_date}. Reconnect via Update Mode on Banks & Sync before bank access pauses."
                        ))
                        .show();
                    if let Err(err) = res {
                        tracing::warn!("could not display consent notification: {err}");
                    }
                }
                Ok(false) => {}
                Err(err) => tracing::warn!("notification dedupe query failed: {err}"),
            }
        }
    }
}

/// Background watcher running on Tauri's async runtime. Lightweight PK lookup on
/// the notifications_enabled flag first so idle cost is negligible.
pub fn spawn_notification_watcher(app: AppHandle, pool: SqlitePool) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(8)).await;
        loop {
            run_notification_check_once(&app, &pool).await;
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
        }
    });
}

#[tauri::command]
pub fn request_notification_permission(app: AppHandle) -> Result<String, String> {
    app.notification()
        .request_permission()
        .map(permission_state_str)
        .map_err(|e| format!("Could not request notification permission: {e}"))
}

#[tauri::command]
pub fn get_notification_permission(app: AppHandle) -> Result<String, String> {
    app.notification()
        .permission_state()
        .map(permission_state_str)
        .map_err(|e| format!("Could not read notification permission: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;

    #[test]
    fn throttle_pure_function_respects_daily_marker() {
        assert!(should_send_notification(None, "2026-12-27"));
        assert!(!should_send_notification(
            Some("2026-12-27".to_string()),
            "2026-12-27"
        ));
        assert!(should_send_notification(
            Some("2026-12-26".to_string()),
            "2026-12-27"
        ));
    }

    #[test]
    fn consent_window_pure_function_handles_boundaries() {
        let now = DateTime::parse_from_rfc3339("2026-12-27T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        assert_eq!(
            consent_expiry_needs_notice(Some("2026-12-31T00:00:00Z"), now, 14).as_deref(),
            Some("2026-12-31")
        );
        assert_eq!(
            consent_expiry_needs_notice(Some("2026-12-27T00:00:00Z"), now, 14).as_deref(),
            Some("2026-12-27")
        );
        assert_eq!(
            consent_expiry_needs_notice(Some("2027-01-20T12:00:01Z"), now, 14),
            None
        );
        assert_eq!(
            consent_expiry_needs_notice(Some("not-a-date"), now, 14),
            None
        );
        assert_eq!(consent_expiry_needs_notice(None, now, 14), None);
    }

    #[tokio::test]
    async fn dedupe_slot_persists_per_item_and_kind() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let db = Db::open_at(&tmp.path().join("budget.db")).await?;
        assert!(claim_notification_slot(db.pool(), "item-1", "reauth", "2026-12-27").await?);
        assert!(!claim_notification_slot(db.pool(), "item-1", "reauth", "2026-12-27").await?);
        assert!(claim_notification_slot(db.pool(), "item-1", "reauth", "2026-12-28").await?);
        // Independent kinds and items never collide.
        assert!(claim_notification_slot(db.pool(), "item-1", "consent", "2026-12-28").await?);
        assert!(claim_notification_slot(db.pool(), "item-2", "reauth", "2026-12-28").await?);
        Ok(())
    }

    #[test]
    fn permission_state_strings_are_stable() {
        assert_eq!(permission_state_str(PermissionState::Granted), "granted");
        assert_eq!(permission_state_str(PermissionState::Denied), "denied");
        assert_eq!(permission_state_str(PermissionState::Prompt), "prompt");
    }
}
