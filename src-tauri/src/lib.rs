pub mod ai;
pub mod backup;
pub mod budget;
pub mod commands;
pub mod db;
pub mod demo;
pub mod importer;
pub mod jobs;
pub mod ledger;
pub mod plaid;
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

    // Plugin registration point: dialog plugin provides native cross-platform open/save pickers.
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let app_data_dir = app.path().app_data_dir()?;
            let handle = app.handle().clone();

            let app_state = tauri::async_runtime::block_on(async move {
                let db = Db::open_at(&app_data_dir.join("budget.db")).await?;
                ensure_default_budget(db.pool()).await?;
                crate::jobs::recover_stale_jobs(db.pool()).await?;
                let secrets = SecretsState::initialize(&app_data_dir)?;
                let jobs = crate::jobs::JobRunner::new(db.pool().clone(), secrets.shared_store());
                let plaid_runtime =
                    crate::plaid::PlaidRuntime::production(&db, secrets.shared_store());
                Ok::<AppState, anyhow::Error>(AppState {
                    db,
                    secrets,
                    jobs,
                    version: handle.package_info().version.to_string(),
                    chat_cancels: Default::default(),
                    plaid_runtime,
                })
            })
            .map_err(|e| -> Box<dyn std::error::Error> { e.into() })?;

            app.manage(app_state);
            {
                let state_ref = app.state::<AppState>();
                crate::plaid::scheduler::spawn_plaid_scheduler_with_timing(
                    state_ref.db.clone(),
                    state_ref.secrets.shared_store(),
                    state_ref.plaid_runtime.clone(),
                    Some(state_ref.jobs.clone()),
                    3_000,
                    60_000,
                );
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::core::get_app_health,
            commands::plaid::plaid_get_config,
            commands::plaid::plaid_save_config,
            commands::plaid::plaid_save_secret,
            commands::plaid::plaid_clear_secret,
            commands::plaid::plaid_test_credentials,
            commands::plaid::plaid_start_link,
            commands::plaid::plaid_get_link_session,
            commands::plaid::plaid_cancel_link_session,
            commands::plaid::plaid_start_update_mode,
            commands::plaid::plaid_list_account_mapping,
            commands::plaid::plaid_confirm_account_mapping,
            commands::plaid::plaid_list_items,
            commands::plaid::plaid_sync_now,
            commands::plaid::plaid_force_refresh,
            commands::plaid::plaid_disconnect_item,
            commands::plaid::plaid_list_removed_transactions,
            commands::plaid::plaid_keep_removed_transactions,
            commands::plaid::plaid_confirm_remove_transactions,
            commands::plaid::plaid_sandbox_create_test_item,
            commands::plaid::plaid_sandbox_reset_login,
            commands::plaid::plaid_list_pfc_mappings,
            commands::plaid::plaid_set_pfc_mapping,
            commands::plaid::plaid_delete_pfc_mapping,
            commands::plaid::plaid_learn_pfc_mapping,
            commands::plaid::plaid_get_recurring_preview,
            commands::plaid::get_recurring_bills,
            commands::plaid::open_external_https_url,
            commands::goals::get_savings_goals,
            commands::goals::create_savings_goal,
            commands::goals::update_savings_goal,
            commands::goals::archive_savings_goal,
            commands::goals::delete_savings_goal,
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
            commands::ai::ai_get_settings,
            commands::ai::ai_update_settings,
            commands::ai::ai_list_providers,
            commands::ai::ai_upsert_provider,
            commands::ai::ai_delete_provider,
            commands::ai::ai_save_api_key,
            commands::ai::ai_clear_api_key,
            commands::ai::ai_probe_provider,
            commands::ai::ai_get_routing,
            commands::ai::ai_set_routing,
            commands::ai::ai_get_privacy_scopes,
            commands::ai::ai_set_privacy_scopes,
            commands::ai::ai_preview_egress,
            commands::ai::ai_enqueue_categorize_job,
            commands::ai::ai_list_jobs,
            commands::ai::ai_get_job,
            commands::ai::ai_cancel_job,
            commands::ai::ai_list_suggestions,
            commands::ai::ai_review_counts,
            commands::ai::ai_accept_suggestions,
            commands::ai::ai_reject_suggestions,
            commands::ai::ai_reset_dismissals,
            commands::ai::ai_usage_summary,
            commands::ai::ai_list_model_prices,
            commands::ai::ai_set_model_price,
            commands::ai_chat::ai_generate_budget_plan,
            commands::ai_chat::ai_fit_budget_plan_proposal,
            commands::ai_chat::ai_list_proposals,
            commands::ai_chat::ai_get_proposal,
            commands::ai_chat::ai_apply_proposal,
            commands::ai_chat::ai_reject_proposal,
            commands::ai_chat::ai_rebase_proposal,
            commands::ai_chat::ai_create_proposal,
            commands::ai_chat::ai_chat_send,
            commands::ai_chat::ai_chat_cancel,
            commands::ai_chat::ai_chat_list_conversations,
            commands::ai_chat::ai_chat_get_messages,
            commands::ai_chat::ai_chat_delete_conversation,
            commands::ai_chat::ai_chat_rename_conversation,
        ])
        .run(tauri::generate_context!())
        .expect("error while running byok-budget Tauri application");
}
