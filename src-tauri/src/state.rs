use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use tokio_util::sync::CancellationToken;

use crate::db::Db;
use crate::jobs::JobRunner;
use crate::plaid::{PlaidRuntime, PlaidService};
use crate::secrets::SecretsState;
use crate::simplefin::{SimplefinRuntime, SimplefinService};

/// Shared Tauri application state (single instance managed by Tauri).
pub struct AppState {
    pub db: Db,
    pub secrets: SecretsState,
    pub jobs: JobRunner,
    pub version: String,
    /// Active interactive chat turn cancellation tokens keyed by request_id.
    pub chat_cancels: Arc<Mutex<HashMap<String, CancellationToken>>>,
    pub plaid_runtime: PlaidRuntime,
    pub simplefin_runtime: SimplefinRuntime,
    /// Cached opt-in flags updated synchronously by `set_app_flag` so window event
    /// handlers never need to block on async DB reads.
    pub minimize_to_tray_on_close: AtomicBool,
}

impl AppState {
    pub fn plaid_service(&self) -> PlaidService {
        PlaidService::from_parts(
            self.db.clone(),
            self.secrets.shared_store(),
            self.plaid_runtime.clone(),
            Some(self.jobs.clone()),
        )
    }

    pub fn simplefin_service(&self) -> SimplefinService {
        SimplefinService::from_parts(
            self.db.clone(),
            self.secrets.shared_store(),
            self.simplefin_runtime.clone(),
            Some(self.jobs.clone()),
        )
    }
}
