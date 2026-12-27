pub mod backup;
pub mod budget;
pub mod commands;
pub mod db;
pub mod demo;
pub mod importer;
pub mod ledger;
pub mod rules;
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
            commands::import::csv_presets,
            commands::import::preview_csv_file,
            commands::import::preview_csv_text,
            commands::import::commit_csv_import,
            commands::import::rollback_import_batch,
            commands::import::list_import_batches,
            commands::import::pick_csv_file,
            commands::import::pick_save_path,
            commands::import::pick_backup_file,
            commands::rules::list_rules,
            commands::rules::create_rule,
            commands::rules::update_rule,
            commands::rules::delete_rule,
            commands::rules::toggle_rule,
            commands::rules::reorder_rules,
            commands::rules::apply_rules_dry_run,
            commands::rules::apply_rules,
            commands::rules::remember_merchant,
            commands::rules::list_merchant_memory,
            commands::rules::create_rule_from_transaction,
            commands::data::export_transactions_csv,
            commands::data::export_budget_allocations_csv,
            commands::data::export_categories_csv,
            commands::data::export_full_json,
            commands::data::import_full_json_preview,
            commands::data::import_full_json,
            commands::data::create_encrypted_backup,
            commands::data::inspect_encrypted_backup,
            commands::data::restore_encrypted_backup,
            commands::data::create_demo_budget,
            commands::data::remove_demo_budgets,
        ])
        .run(tauri::generate_context!())
        .expect("error while running byok-budget Tauri application");
}
