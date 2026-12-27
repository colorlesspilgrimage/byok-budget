use crate::db::Db;
use crate::secrets::SecretsState;

/// Shared Tauri application state (single instance managed by Tauri).
pub struct AppState {
    pub db: Db,
    pub secrets: SecretsState,
    pub version: String,
}
