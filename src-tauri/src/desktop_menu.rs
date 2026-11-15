/// macOS owns a global application menu. Windows/Linux keep the compact custom
/// window chrome; their contextual menus still use the native menu API.
#[cfg(target_os = "macos")]
pub(crate) fn install(app: &tauri::App) -> tauri::Result<()> {
    use tauri::{menu::{Menu, MenuItem, PredefinedMenuItem, SubmenuBuilder}, Emitter, Manager};
    let action = |id: &str, label: &str, shortcut: Option<&str>| {
        MenuItem::with_id(app, id, label, true, shortcut)
    };
    let about = action("hstudio.about", "About hStudio", None)?;
    let settings = action("hstudio.settings", "Settings…", Some("CmdOrCtrl+,"))?;
    let manual = action("hstudio.manual", "User manual", None)?;
    let quit = action("hstudio.quit", "Quit hStudio", Some("CmdOrCtrl+Q"))?;
    let app_menu = SubmenuBuilder::new(app, "hStudio")
        .item(&about).separator().item(&settings).item(&manual).separator()
        .item(&PredefinedMenuItem::services(app, Some("Services"))?).separator()
        .item(&PredefinedMenuItem::hide(app, Some("Hide hStudio"))?)
        .item(&PredefinedMenuItem::hide_others(app, Some("Hide Others"))?)
        .item(&PredefinedMenuItem::show_all(app, Some("Show All"))?).separator()
        .item(&quit).build()?;
    let file = SubmenuBuilder::new(app, "File")
        .item(&action("hstudio.newChat", "New chat", Some("CmdOrCtrl+N"))?)
        .separator().item(&PredefinedMenuItem::close_window(app, Some("Close Window"))?).build()?;
    let edit = SubmenuBuilder::new(app, "Edit")
        .item(&PredefinedMenuItem::undo(app, None)?).item(&PredefinedMenuItem::redo(app, None)?).separator()
        .item(&PredefinedMenuItem::cut(app, None)?).item(&PredefinedMenuItem::copy(app, None)?)
        .item(&PredefinedMenuItem::paste(app, None)?).item(&PredefinedMenuItem::select_all(app, None)?).build()?;
    let view = SubmenuBuilder::new(app, "View")
        .item(&action("hstudio.home", "Home", None)?)
        .item(&action("hstudio.chat", "hChat", None)?)
        .item(&action("hstudio.models", "Models", None)?)
        .item(&action("hstudio.apiAccess", "API access", None)?)
        .item(&action("hstudio.extensions", "Extensions", None)?)
        .separator().item(&action("hstudio.toggleSidebar", "Toggle Sidebar", Some("CmdOrCtrl+B"))?)
        .separator().item(&PredefinedMenuItem::fullscreen(app, None)?).build()?;
    let window = SubmenuBuilder::new(app, "Window")
        .item(&PredefinedMenuItem::minimize(app, None)?)
        .item(&PredefinedMenuItem::maximize(app, Some("Zoom"))?).separator()
        .item(&PredefinedMenuItem::bring_all_to_front(app, None)?).build()?;
    let help = SubmenuBuilder::new(app, "Help")
        .item(&action("hstudio.manual", "hStudio User Manual", None)?).build()?;
    let menu = Menu::with_items(app, &[&app_menu, &file, &edit, &view, &window, &help])?;
    app.set_menu(menu)?;
    window.set_as_windows_menu_for_nsapp()?;
    help.set_as_help_menu_for_nsapp()?;
    app.on_menu_event(|app, event| {
        let Some(action) = event.id().as_ref().strip_prefix("hstudio.") else { return; };
        if action == "quit" { crate::request_app_quit(app.clone()); return; }
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.show(); let _ = window.unminimize(); let _ = window.set_focus();
            let _ = window.emit("hstudio-menu", serde_json::json!({"action":action}));
        }
    });
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn install(_app: &tauri::App) -> tauri::Result<()> { Ok(()) }
