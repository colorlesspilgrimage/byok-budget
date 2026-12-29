//! Shared connector sync runtime helpers used by both Plaid and SimpleFIN.

use std::collections::HashSet;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, Duration as ChronoDuration, Utc};
use sqlx::SqlitePool;

use crate::ledger::now_iso;

/// Single-flight guard over a shared in-flight key set. Removing the key on `Drop` ensures a
/// failed sync never blocks the next attempt.
pub struct InFlightGuard {
    set: Arc<Mutex<HashSet<String>>>,
    key: String,
}

impl InFlightGuard {
    /// Claim `key` if no other sync currently holds it. Returns `None` when already in progress.
    pub fn try_acquire(set: &Arc<Mutex<HashSet<String>>>, key: &str) -> Option<Self> {
        let mut guard = set.lock().ok()?;
        if !guard.insert(key.to_string()) {
            return None;
        }
        Some(Self {
            set: Arc::clone(set),
            key: key.to_string(),
        })
    }
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if let Ok(mut set) = self.set.lock() {
            set.remove(&self.key);
        }
    }
}

/// Common local account columns loaded during connector sync mapping.
#[derive(Clone)]
pub struct LocalAccountInfo {
    pub id: String,
    pub budget_id: String,
    pub account_type: String,
    pub currency_code: String,
}

/// Parse `user_edited_fields_json` into the set of user-protected field names.
pub fn edited_set(raw: &str) -> HashSet<String> {
    serde_json::from_str::<Vec<String>>(raw)
        .map(|fields| fields.into_iter().collect())
        .unwrap_or_default()
}

/// Find a likely manual duplicate for an imported transaction (same date ±3 days, same amount).
pub(crate) async fn find_manual_duplicate_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    account_id: &str,
    posted_date: &str,
    amount_minor: i64,
) -> Result<bool, sqlx::Error> {
    let found: Option<String> = sqlx::query_scalar(
        "SELECT id FROM transactions WHERE account_id = ?1 AND source = 'manual' AND is_opening_balance = 0 \
         AND pending = 0 AND amount_minor = ?2 AND ABS(julianday(posted_date) - julianday(?3)) <= 3 \
         AND source_deleted_at IS NULL LIMIT 1",
    )
    .bind(account_id)
    .bind(amount_minor)
    .bind(posted_date)
    .fetch_optional(&mut **tx)
    .await?;
    Ok(found.is_some())
}

/// Whitelisted connector connection tables for shared error/reauth state updates.
#[derive(Debug, Clone, Copy)]
pub enum ConnectionTable {
    PlaidItems,
    SimplefinConnections,
}

impl ConnectionTable {
    fn table_name(self) -> &'static str {
        match self {
            Self::PlaidItems => "plaid_items",
            Self::SimplefinConnections => "simplefin_connections",
        }
    }

    fn id_col(self) -> &'static str {
        match self {
            Self::PlaidItems => "item_id",
            Self::SimplefinConnections => "connection_id",
        }
    }
}

/// Mark a connection as needing re-authentication and stamp `last_sync_at` (throttle semantics).
pub async fn mark_connection_reauth(
    pool: &SqlitePool,
    table: ConnectionTable,
    id: &str,
    code: Option<&str>,
    msg: &str,
) -> Result<(), sqlx::Error> {
    let now = now_iso();
    let sql = format!(
        "UPDATE {} SET status = 'needs_reauth', last_error_code = ?2, last_error_message = ?3, \
         last_sync_at = ?4, updated_at = ?4 WHERE {} = ?1",
        table.table_name(),
        table.id_col()
    );
    sqlx::query(&sql)
        .bind(id)
        .bind(code)
        .bind(msg)
        .bind(&now)
        .execute(pool)
        .await?;
    Ok(())
}

/// Record a transient sync failure: bump `consecutive_errors`, set error fields and `last_sync_at`.
/// Plaid skips rows that already require reauth (`skip_if_needs_reauth`); SimpleFIN always bumps.
pub async fn record_transient_error(
    pool: &SqlitePool,
    table: ConnectionTable,
    id: &str,
    code: Option<&str>,
    warn_msg: &str,
    skip_if_needs_reauth: bool,
) -> Result<(), sqlx::Error> {
    let now = now_iso();
    let guard = if skip_if_needs_reauth {
        " AND status != 'needs_reauth'"
    } else {
        ""
    };
    let sql = format!(
        "UPDATE {} SET consecutive_errors = consecutive_errors + 1, \
         last_error_code = ?2, last_error_message = ?3, last_sync_at = ?4, updated_at = ?4 \
         WHERE {} = ?1{}",
        table.table_name(),
        table.id_col(),
        guard
    );
    sqlx::query(&sql)
        .bind(id)
        .bind(code)
        .bind(warn_msg)
        .bind(&now)
        .execute(pool)
        .await?;
    Ok(())
}

/// True when `last_sync_at` is absent/unparseable or at least `interval_seconds` in the past.
pub fn sync_due(last_sync_at: Option<&str>, now: DateTime<Utc>, interval_seconds: i64) -> bool {
    match last_sync_at {
        None => true,
        Some(s) => match DateTime::parse_from_rfc3339(s) {
            Ok(dt) => {
                now.signed_duration_since(dt.with_timezone(&Utc))
                    >= ChronoDuration::seconds(interval_seconds)
            }
            Err(_) => true,
        },
    }
}

/// Run a sync pass over pre-filtered due connection ids, spacing calls by `gap`.
/// Each closure result is `Some(summary)` to include it or `None` to skip (e.g. failed sync).
pub async fn run_due_pass<T, F, Fut>(due_ids: Vec<String>, gap: Duration, mut sync_one: F) -> Vec<T>
where
    F: FnMut(String) -> Fut,
    Fut: Future<Output = Option<T>>,
{
    let mut out = Vec::new();
    for (idx, id) in due_ids.into_iter().enumerate() {
        if idx > 0 && !gap.is_zero() {
            tokio::time::sleep(gap).await;
        }
        if let Some(item) = sync_one(id).await {
            out.push(item);
        }
    }
    out
}

/// Generic periodic background loop: optional startup delay, first run, then `tick_ms` cadence.
/// A zero `tick_ms` ends the loop after the first run (deterministic tests).
pub fn spawn_periodic<F, Fut>(
    startup_delay_ms: u64,
    tick_ms: u64,
    f: F,
) -> tauri::async_runtime::JoinHandle<()>
where
    F: Fn() -> Fut + Send + Sync + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    tauri::async_runtime::spawn(async move {
        if startup_delay_ms > 0 {
            tokio::time::sleep(Duration::from_millis(startup_delay_ms)).await;
        }
        f().await;
        loop {
            if tick_ms > 0 {
                tokio::time::sleep(Duration::from_millis(tick_ms)).await;
            } else {
                break;
            }
            f().await;
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edited_set_parses_fields_and_defaults_to_empty() {
        assert_eq!(
            edited_set(r#"["posted_date","category_id"]"#),
            HashSet::from(["posted_date".to_string(), "category_id".to_string()])
        );
        assert!(edited_set("not-json").is_empty());
        assert!(edited_set("[]").is_empty());
    }

    #[test]
    fn inflight_guard_is_single_flight_and_releases_on_drop() {
        let set = Arc::new(Mutex::new(HashSet::new()));
        let guard = InFlightGuard::try_acquire(&set, "item-1").expect("first acquire succeeds");
        assert!(InFlightGuard::try_acquire(&set, "item-1").is_none());
        drop(guard);
        assert!(InFlightGuard::try_acquire(&set, "item-1").is_some());
    }

    #[test]
    fn sync_due_handles_missing_bad_and_recent_timestamps() {
        let now = Utc::now();
        assert!(sync_due(None, now, 900));
        assert!(sync_due(Some("garbage"), now, 900));
        let recent = (now - ChronoDuration::minutes(5)).to_rfc3339();
        assert!(!sync_due(Some(&recent), now, 900));
        let old = (now - ChronoDuration::minutes(20)).to_rfc3339();
        assert!(sync_due(Some(&old), now, 900));
    }
}
