//! Native cross-platform application menu and pure menu-id -> action mapping.
//!
//! Predefined Edit menu items (`undo`, `copy`, `paste`, etc.) intentionally return
//! `None` from `menu_id_to_action` so Tauri/muda forwards native text editing to the
//! focused control untouched. Budget undo has its own menu item (`budget-undo`,
//! `CmdOrCtrl+Shift+Z`) so `CmdOrCtrl+Z` in text inputs remains text undo.

#[cfg(target_os = "macos")]
use tauri::menu::AboutMetadata;
use tauri::menu::{Menu, MenuBuilder, MenuItemBuilder, PredefinedMenuItem, SubmenuBuilder};
#[cfg(target_os = "macos")]
use tauri::Manager;
use tauri::{App, AppHandle, Emitter};

pub const NAV_MENU_IDS: [(&str, &str); 12] = [
    ("nav:budget", "Budget"),
    ("nav:transactions", "Transactions"),
    ("nav:accounts", "Accounts"),
    ("nav:banks", "Banks & Sync"),
    ("nav:goals-bills", "Goals & Bills"),
    ("nav:import", "Import"),
    ("nav:rules", "Rules"),
    ("nav:reports", "Reports"),
    ("nav:ai-review", "AI Review"),
    ("nav:ai-chat", "AI Chat"),
    ("nav:ai-settings", "AI Settings"),
    ("nav:settings", "Settings"),
];

/// Map custom menu item IDs to stable action strings consumed by the frontend.
/// Predefined items (text undo/redo/cut/copy/paste/fullscreen/zoom) return `None`.
pub fn menu_id_to_action(id: &str) -> Option<String> {
    match id {
        "new-transaction" | "import" | "export" | "budget-undo" | "toggle-theme" | "sync-plaid" => {
            Some(id.to_string())
        }
        "settings" => Some("open-settings".to_string()),
        "help-shortcuts" => Some("open-help".to_string()),
        "check-updates" => Some("check-updates".to_string()),
        _ if id.starts_with("nav:") && NAV_MENU_IDS.iter().any(|(nav_id, _)| *nav_id == id) => {
            Some(id.to_string())
        }
        _ => None,
    }
}

pub fn handle_menu_event(app: &AppHandle, id: &str) {
    if let Some(action) = menu_id_to_action(id) {
        if let Err(err) = app.emit("menu-action", action) {
            tracing::warn!("failed to emit menu-action event: {err}");
        }
    }
}

pub fn build_app_menu(app: &App) -> tauri::Result<Menu<tauri::Wry>> {
    #[cfg(target_os = "macos")]
    let app_menu = {
        let about = PredefinedMenuItem::about(
            app,
            Some("About byok-budget"),
            Some(AboutMetadata {
                name: Some("byok-budget".to_string()),
                version: Some(app.package_info().version.to_string()),
                ..Default::default()
            }),
        )?;
        let settings = MenuItemBuilder::with_id("settings", "Settings...")
            .accelerator("CmdOrCtrl+,")
            .build(app)?;
        SubmenuBuilder::new(app, "byok-budget")
            .item(&about)
            .separator()
            .item(&settings)
            .separator()
            .item(&PredefinedMenuItem::hide(app, None)?)
            .item(&PredefinedMenuItem::hide_others(app, None)?)
            .item(&PredefinedMenuItem::show_all(app, None)?)
            .separator()
            .item(&PredefinedMenuItem::quit(app, None)?)
            .build()?
    };

    let new_txn = MenuItemBuilder::with_id("new-transaction", "New Transaction")
        .accelerator("CmdOrCtrl+N")
        .build(app)?;
    let import = MenuItemBuilder::with_id("import", "Import CSV...")
        .accelerator("CmdOrCtrl+I")
        .build(app)?;
    let export = MenuItemBuilder::with_id("export", "Export Data...")
        .accelerator("CmdOrCtrl+E")
        .build(app)?;
    let sync_plaid = MenuItemBuilder::with_id("sync-plaid", "Sync Plaid Banks Now").build(app)?;
    let budget_undo = MenuItemBuilder::with_id("budget-undo", "Undo Last Budget Change")
        .accelerator("CmdOrCtrl+Shift+Z")
        .build(app)?;
    let file_menu = SubmenuBuilder::new(app, "File")
        .item(&new_txn)
        .item(&import)
        .item(&export)
        .item(&sync_plaid)
        .separator()
        .item(&budget_undo)
        .separator()
        .item(&PredefinedMenuItem::close_window(app, None)?)
        .build()?;

    // Native text undo/redo/clipboard via predefined items (keep standard CmdOrCtrl+Z in inputs).
    let edit_menu = SubmenuBuilder::new(app, "Edit")
        .undo()
        .redo()
        .separator()
        .cut()
        .copy()
        .paste()
        .select_all()
        .build()?;

    let toggle_theme = MenuItemBuilder::with_id("toggle-theme", "Toggle Dark Mode").build(app)?;
    let view_menu = SubmenuBuilder::new(app, "View")
        .item(&PredefinedMenuItem::fullscreen(app, None)?)
        .separator()
        .item(&PredefinedMenuItem::zoom_in(app, None)?)
        .item(&PredefinedMenuItem::zoom_out(app, None)?)
        .item(&PredefinedMenuItem::actual_size(app, Some("Reset Zoom"))?)
        .separator()
        .item(&toggle_theme)
        .build()?;

    let mut nav_builder = SubmenuBuilder::new(app, "Navigate");
    for (idx, (id, label)) in NAV_MENU_IDS.iter().enumerate() {
        let item = MenuItemBuilder::with_id(*id, *label).build(app)?;
        if idx == 11 {
            nav_builder = nav_builder.separator();
        }
        nav_builder = nav_builder.item(&item);
    }
    let nav_menu = nav_builder.build()?;

    let help_shortcuts = MenuItemBuilder::with_id("help-shortcuts", "Keyboard Shortcuts & Help")
        .accelerator("F1")
        .build(app)?;
    let check_updates =
        MenuItemBuilder::with_id("check-updates", "Check for Updates...").build(app)?;
    let help_menu = SubmenuBuilder::new(app, "Help")
        .item(&help_shortcuts)
        .item(&check_updates)
        .build()?;

    let menu = MenuBuilder::new(app);
    #[cfg(target_os = "macos")]
    let menu = menu.item(&app_menu);
    let menu = menu
        .item(&file_menu)
        .item(&edit_menu)
        .item(&view_menu)
        .item(&nav_menu)
        .item(&help_menu)
        .build()?;
    Ok(menu)
}

/// Ensure a tray icon menu "Open settings" action can reuse the same emitter.
pub fn emit_action_to_main(app: &AppHandle, action: &str) {
    if let Err(err) = app.emit_to("main", "menu-action", action.to_string()) {
        // Fall back to broadcast so any window label works.
        tracing::debug!("emit_to main failed ({err}); broadcasting menu-action");
        let _ = app.emit("menu-action", action.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_menu_ids_map_to_expected_actions() {
        let cases = [
            ("new-transaction", "new-transaction"),
            ("import", "import"),
            ("export", "export"),
            ("budget-undo", "budget-undo"),
            ("toggle-theme", "toggle-theme"),
            ("sync-plaid", "sync-plaid"),
            ("settings", "open-settings"),
            ("help-shortcuts", "open-help"),
            ("check-updates", "check-updates"),
            ("nav:budget", "nav:budget"),
            ("nav:transactions", "nav:transactions"),
            ("nav:accounts", "nav:accounts"),
            ("nav:import", "nav:import"),
            ("nav:rules", "nav:rules"),
            ("nav:reports", "nav:reports"),
            ("nav:banks", "nav:banks"),
            ("nav:goals-bills", "nav:goals-bills"),
            ("nav:ai-settings", "nav:ai-settings"),
            ("nav:ai-chat", "nav:ai-chat"),
            ("nav:ai-review", "nav:ai-review"),
            ("nav:settings", "nav:settings"),
        ];
        for (id, expected) in cases {
            assert_eq!(menu_id_to_action(id).as_deref(), Some(expected), "id={id}");
        }
        for (id, _) in NAV_MENU_IDS {
            assert!(menu_id_to_action(id).is_some());
        }
    }

    #[test]
    fn predefined_and_unknown_menu_ids_return_none() {
        for id in [
            "undo",
            "redo",
            "cut",
            "copy",
            "paste",
            "select-all",
            "quit",
            "about",
            "close-window",
            "fullscreen",
            "zoom-in",
            "zoom-out",
            "actual-size",
            "tray-show",
            "tray-quit",
            "tray-sync",
            "nav:nonexistent",
            "",
            "unknown",
        ] {
            assert_eq!(menu_id_to_action(id), None, "expected None for {id}");
        }
    }
}
