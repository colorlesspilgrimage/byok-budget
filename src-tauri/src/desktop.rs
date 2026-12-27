//! Opt-in system tray icon and minimize-to-tray behavior.
//! Tray creation is fully non-fatal: minimal window managers or bare Xvfb without a
//! StatusNotifier host simply log a warning and keep the main app running normally.

use tauri::menu::{MenuBuilder, MenuItemBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{App, AppHandle, Manager};

use crate::state::AppState;

pub const TRAY_SHOW_ID: &str = "tray-show";
pub const TRAY_SYNC_ID: &str = "tray-sync";
pub const TRAY_QUIT_ID: &str = "tray-quit";

pub fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        if let Err(err) = window.show() {
            tracing::warn!("could not show main window: {err}");
        }
        let _ = window.unminimize();
        if let Err(err) = window.set_focus() {
            tracing::debug!("could not focus main window: {err}");
        }
    }
}

pub fn quit_cleanly(app: &AppHandle) {
    if let Some(state) = app.try_state::<AppState>() {
        state.jobs.shutdown();
        if let Ok(tokens) = state.chat_cancels.lock() {
            for token in tokens.values() {
                token.cancel();
            }
        }
    }
    app.exit(0);
}

pub fn trigger_tray_sync(app: &AppHandle) {
    let (db, secrets, runtime, jobs) = {
        let state = app.state::<AppState>();
        (
            state.db.clone(),
            state.secrets.shared_store(),
            state.plaid_runtime.clone(),
            Some(state.jobs.clone()),
        )
    };
    // Must run on Tauri/Tokio reactor (never bare std::thread + tokio::spawn).
    tauri::async_runtime::spawn(async move {
        let svc = crate::plaid::PlaidService::from_parts(db, secrets, runtime, jobs);
        if let Err(err) = svc.sync_now(None).await {
            tracing::warn!("tray-triggered Plaid sync finished with an error: {err}");
        }
    });
}

/// Set up the tray icon. Failures are logged and ignored by the caller.
pub fn setup_tray(app: &App) -> tauri::Result<()> {
    let show = MenuItemBuilder::with_id(TRAY_SHOW_ID, "Show byok-budget").build(app)?;
    let sync = MenuItemBuilder::with_id(TRAY_SYNC_ID, "Sync banks now").build(app)?;
    let quit = MenuItemBuilder::with_id(TRAY_QUIT_ID, "Quit").build(app)?;
    let menu = MenuBuilder::new(app)
        .item(&show)
        .item(&sync)
        .separator()
        .item(&quit)
        .build()?;

    let mut builder = TrayIconBuilder::new()
        .menu(&menu)
        .tooltip("byok-budget")
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            TRAY_SHOW_ID => show_main_window(app),
            TRAY_SYNC_ID => trigger_tray_sync(app),
            TRAY_QUIT_ID => quit_cleanly(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| match event {
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }
            | TrayIconEvent::DoubleClick { .. } => show_main_window(tray.app_handle()),
            _ => {}
        });

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }

    match builder.build(app) {
        Ok(_tray) => {
            tracing::info!("system tray icon initialized");
            Ok(())
        }
        Err(err) => {
            tracing::warn!("system tray icon unavailable; continuing without tray: {err}");
            Err(err)
        }
    }
}
