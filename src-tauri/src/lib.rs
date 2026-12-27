pub mod budget;
pub mod commands;
pub mod db;
pub mod ledger;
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
            commands::core::get_app_health,
            commands::core::list_budgets,
            commands::core::create_budget,
            commands::core::secret_put_status,
            commands::core::secret_has,
            commands::core::secret_delete,
            commands::core::unlock_vault,
            commands::ledger::list_accounts,
            commands::ledger::create_account,
            commands::ledger::update_account,
            commands::ledger::set_account_closed,
            commands::ledger::delete_account,
            commands::ledger::list_category_tree,
            commands::ledger::create_category_group,
            commands::ledger::update_category_group,
            commands::ledger::create_category,
            commands::ledger::update_category,
            commands::ledger::delete_category,
            commands::ledger::list_payees,
            commands::ledger::delete_payee,
            commands::ledger::list_transactions,
            commands::ledger::create_transaction,
            commands::ledger::update_transaction,
            commands::ledger::delete_transaction,
            commands::ledger::set_transaction_cleared,
            commands::ledger::create_transfer,
            commands::ledger::get_reconcile_preview,
            commands::ledger::reconcile_account,
            commands::ledger::unreconcile_account,
            commands::ledger::unreconcile_transaction,
            commands::ledger::get_budget_month,
            commands::ledger::set_allocation,
            commands::ledger::move_budget_money,
            commands::ledger::assign_ready_to_assign,
            commands::ledger::hold_for_next_month,
            commands::ledger::set_hold,
            commands::ledger::copy_last_month,
            commands::ledger::quick_fill,
            commands::ledger::set_overspending_policy,
            commands::ledger::get_overspending_policy,
            commands::ledger::get_cash_flow_report,
            commands::ledger::get_spending_by_category,
            commands::undo::list_change_batches,
            commands::undo::undo_change_batch,
            commands::undo::get_budget_revision,
        ])
        .run(tauri::generate_context!())
        .expect("error while running byok-budget Tauri application");
}
