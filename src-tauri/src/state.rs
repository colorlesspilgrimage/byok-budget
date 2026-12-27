use crate::db::Db;
use crate::jobs::JobRunner;
use crate::secrets::SecretsState;

/// Shared Tauri application state (single instance managed by Tauri).
pub struct AppState {
    pub db: Db,
    pub secrets: SecretsState,
    pub jobs: JobRunner,
    pub version: String,
}
