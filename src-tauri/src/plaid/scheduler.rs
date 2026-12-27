use std::time::Duration;

use crate::db::Db;
use crate::secrets::SecretStore;
use std::sync::Arc;

use super::service::PlaidService;

/// Spawn the Plaid auto-sync scheduler on the Tokio runtime.
/// - Startup catch-up after ~3s (never blocks Tauri startup).
/// - Resumes `waiting` Hosted Link sessions within Plaid's 6h retention window.
/// - Runs due-item sync every minute based on `sync_interval_minutes` (>= 15m, enforced by settings).
/// - NEVER calls `/transactions/refresh` (explicit user action only).
pub fn spawn_plaid_scheduler(
    db: Db,
    secrets: Arc<dyn SecretStore>,
    runtime: super::service::PlaidRuntime,
    jobs: crate::jobs::JobRunner,
) -> tauri::async_runtime::JoinHandle<()> {
    spawn_plaid_scheduler_with_timing(db, secrets, runtime, Some(jobs), 3_000, 60_000)
}

pub fn spawn_plaid_scheduler_with_timing(
    db: Db,
    secrets: Arc<dyn SecretStore>,
    runtime: super::service::PlaidRuntime,
    jobs: Option<crate::jobs::JobRunner>,
    startup_delay_ms: u64,
    tick_interval_ms: u64,
) -> tauri::async_runtime::JoinHandle<()> {
    tauri::async_runtime::spawn(async move {
        let svc = PlaidService::from_parts(db, secrets, runtime, jobs);
        if startup_delay_ms > 0 {
            tokio::time::sleep(Duration::from_millis(startup_delay_ms)).await;
        }
        // Resume interrupted Hosted Link sessions and run initial catch-up pass.
        svc.resume_waiting_link_sessions().await;
        let _ = svc.run_due_sync_pass().await;

        loop {
            if tick_interval_ms > 0 {
                tokio::time::sleep(Duration::from_millis(tick_interval_ms)).await;
            } else {
                break;
            }
            let _ = svc.run_due_sync_pass().await;
        }
    })
}
