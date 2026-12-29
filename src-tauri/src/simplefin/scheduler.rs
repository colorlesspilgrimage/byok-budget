use std::sync::Arc;
use std::time::Duration;

use crate::db::Db;
use crate::secrets::SecretStore;

use super::service::SimplefinService;

/// Spawn the SimpleFIN auto-sync scheduler on the Tokio runtime.
/// - Startup catch-up after `startup_delay_ms` (never blocks Tauri startup).
/// - Every `tick_interval_ms`, syncs active connections whose `last_sync_at` is older than
///   `sync_interval_minutes` (>= 60m, enforced by settings).
pub fn spawn_simplefin_scheduler_with_timing(
    db: Db,
    secrets: Arc<dyn SecretStore>,
    runtime: super::service::SimplefinRuntime,
    jobs: Option<crate::jobs::JobRunner>,
    startup_delay_ms: u64,
    tick_interval_ms: u64,
) -> tauri::async_runtime::JoinHandle<()> {
    tauri::async_runtime::spawn(async move {
        let svc = SimplefinService::from_parts(db, secrets, runtime, jobs);
        if startup_delay_ms > 0 {
            tokio::time::sleep(Duration::from_millis(startup_delay_ms)).await;
        }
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
