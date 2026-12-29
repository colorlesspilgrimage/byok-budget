use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::connectors::sync::spawn_periodic;
use crate::db::Db;
use crate::secrets::SecretStore;

use super::service::PlaidService;

/// Spawn the Plaid auto-sync scheduler on the Tokio runtime.
/// - Startup catch-up after ~3s (never blocks Tauri startup).
/// - Resumes `waiting` Hosted Link sessions within Plaid's 6h retention window.
/// - Runs due-item sync every minute based on `sync_interval_minutes` (>= 15m, enforced by settings).
/// - NEVER calls `/transactions/refresh` (explicit user action only).
pub fn spawn_plaid_scheduler_with_timing(
    db: Db,
    secrets: Arc<dyn SecretStore>,
    runtime: super::service::PlaidRuntime,
    jobs: Option<crate::jobs::JobRunner>,
    startup_delay_ms: u64,
    tick_interval_ms: u64,
) -> tauri::async_runtime::JoinHandle<()> {
    let svc = PlaidService::from_parts(db, secrets, runtime, jobs);
    let first_run = Arc::new(AtomicBool::new(true));
    spawn_periodic(startup_delay_ms, tick_interval_ms, move || {
        let svc = svc.clone();
        let first_run = Arc::clone(&first_run);
        async move {
            if first_run.swap(false, Ordering::SeqCst) {
                svc.resume_waiting_link_sessions().await;
            }
            let _ = svc.run_due_sync_pass().await;
        }
    })
}
