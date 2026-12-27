pub mod commands;
pub mod db;
pub mod secrets;
pub mod state;

use db::budgets::ensure_default_budget;
use db::Db;
use secrets::SecretsState;
use state::AppState;
use tauri::Manager;
use tracing_subscriber::EnvFilter;

pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .try_init();

    // Plugin registration point: external Tauri plugins (updater, opener) are registered here
    // via `builder = builder.plugin(...)` as later milestones introduce them. Updater is M6.
    tauri::Builder::default()
        .setup(|app| {
            let app_data_dir = app.path().app_data_dir()?;
            let handle = app.handle().clone();

            let app_state = tauri::async_runtime::block_on(async move {
                let db = Db::open_at(&app_data_dir.join("budget.db")).await?;
                ensure_default_budget(db.pool()).await?;
                let secrets = SecretsState::initialize(&app_data_dir)?;
                Ok::<AppState, anyhow::Error>(AppState {
                    db,
                    secrets,
                    version: handle.package_info().version.to_string(),
                })
            })
            .map_err(|e| -> Box<dyn std::error::Error> { e.into() })?;

            app.manage(app_state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_app_health,
            commands::list_budgets,
            commands::create_budget,
            commands::secret_put_status,
            commands::secret_has,
            commands::secret_delete,
            commands::unlock_vault,
        ])
        .run(tauri::generate_context!())
        .expect("error while running byok-budget Tauri application");
}
