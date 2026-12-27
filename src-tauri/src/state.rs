use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use tokio_util::sync::CancellationToken;

use crate::db::Db;
use crate::jobs::JobRunner;
use crate::secrets::SecretsState;

/// Shared Tauri application state (single instance managed by Tauri).
pub struct AppState {
    pub db: Db,
    pub secrets: SecretsState,
    pub jobs: JobRunner,
    pub version: String,
    /// Active interactive chat turn cancellation tokens keyed by request_id.
    pub chat_cancels: Arc<Mutex<HashMap<String, CancellationToken>>>,
}
