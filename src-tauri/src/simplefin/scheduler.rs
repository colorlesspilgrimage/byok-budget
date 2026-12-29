use std::sync::Arc;

use crate::connectors::sync::spawn_periodic;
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
    let svc = SimplefinService::from_parts(db, secrets, runtime, jobs);
    spawn_periodic(startup_delay_ms, tick_interval_ms, move || {
        let svc = svc.clone();
        async move {
            let _ = svc.run_due_sync_pass().await;
        }
    })
}
