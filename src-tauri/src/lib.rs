pub mod ai;
pub mod backup;
pub mod budget;
pub mod commands;
pub mod connectors;
pub mod db;
pub mod demo;
pub mod desktop;
pub mod importer;
pub mod jobs;
pub mod ledger;
pub mod menu;
pub mod notifications;
pub mod plaid;
pub mod rules;
pub mod secrets;
pub mod simplefin;
pub mod state;

// Re-exported so command modules can `use crate::ipc_command;` without depending on the
// proc-macro crate by name.
pub use ipc_macro::ipc_command;

use std::sync::atomic::{AtomicBool, Ordering};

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

    // Plugin registration point: window-state is registered first on the builder
    // chain so window creation/lifecycle hooks are installed before windows open.
    tauri::Builder::default()
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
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
                let simplefin_runtime = crate::simplefin::SimplefinRuntime::production();
                let minimize_flag = crate::commands::flags::read_bool_flag(
                    db.pool(),
                    crate::commands::flags::MINIMIZE_TO_TRAY_ON_CLOSE,
                    false,
                )
                .await;
                Ok::<AppState, anyhow::Error>(AppState {
                    db,
                    secrets,
                    jobs,
                    version: handle.package_info().version.to_string(),
                    chat_cancels: Default::default(),
                    plaid_runtime,
                    simplefin_runtime,
                    minimize_to_tray_on_close: AtomicBool::new(minimize_flag),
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
                crate::simplefin::scheduler::spawn_simplefin_scheduler_with_timing(
                    state_ref.db.clone(),
                    state_ref.secrets.shared_store(),
                    state_ref.simplefin_runtime.clone(),
                    Some(state_ref.jobs.clone()),
                    5_000,
                    60_000,
                );
                crate::ai::oauth_refresh::spawn_oauth_refresh_watcher(
                    state_ref.db.clone(),
                    state_ref.secrets.shared_store(),
                    30_000,
                    60_000,
                );
                crate::notifications::spawn_notification_watcher(
                    app.handle().clone(),
                    state_ref.db.pool().clone(),
                );
            }

            // Native application menu: menu IDs map to stable actions emitted to webview.
            app.on_menu_event(|app_handle, event| {
                crate::menu::handle_menu_event(app_handle, event.id().as_ref());
            });
            match crate::menu::build_app_menu(app) {
                Ok(m) => {
                    if let Err(err) = app.set_menu(m) {
                        tracing::warn!("could not install native menu: {err}");
                    }
                }
                Err(err) => tracing::warn!("could not build native menu: {err}"),
            }

            // Opt-in tray icon (failure is non-fatal).
            if let Err(err) = crate::desktop::setup_tray(app) {
                tracing::warn!("tray setup skipped: {err}");
            }

            // Opt-in close-to-tray behavior via cached AtomicBool (sync closure safe).
            if let Some(window) = app.get_webview_window("main") {
                let win = window.clone();
                window.on_window_event(move |event| {
                    if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                        let should_hide = win
                            .app_handle()
                            .try_state::<AppState>()
                            .map(|s| s.minimize_to_tray_on_close.load(Ordering::Relaxed))
                            .unwrap_or(false);
                        if should_hide {
                            api.prevent_close();
                            let _ = win.hide();
                        }
                    }
                });
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::core::get_app_health,
            commands::flags::get_app_flags,
            commands::flags::set_app_flag,
            crate::notifications::request_notification_permission,
            crate::notifications::get_notification_permission,
            commands::updater::updater_check,
            commands::updater::updater_install_and_restart,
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
            commands::simplefin::simplefin_get_config,
            commands::simplefin::simplefin_save_config,
            commands::simplefin::simplefin_connect_token,
            commands::simplefin::simplefin_reconnect_token,
            commands::simplefin::simplefin_list_connections,
            commands::simplefin::simplefin_list_account_mapping,
            commands::simplefin::simplefin_confirm_account_mapping,
            commands::simplefin::simplefin_sync_now,
            commands::simplefin::simplefin_disconnect_connection,
            commands::simplefin::simplefin_open_bridge,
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
            commands::ai::ai_get_readiness,
            commands::ai::ai_activate_provider,
            commands::ai::ai_import_local_subscription,
            commands::ai::ai_browser_oauth_login,
            commands::ai::ai_proactive_insights,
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
        .build(tauri::generate_context!())
        .expect("error while building byok-budget Tauri application")
        .run(|app_handle, event| {
            if matches!(
                event,
                tauri::RunEvent::ExitRequested { .. } | tauri::RunEvent::Exit
            ) {
                if let Some(state) = app_handle.try_state::<AppState>() {
                    state.jobs.shutdown();
                    if let Ok(tokens) = state.chat_cancels.lock() {
                        for token in tokens.values() {
                            token.cancel();
                        }
                    }
                }
            }
        });
}
