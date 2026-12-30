//! The native menu bar. Everything the web page can do on its own is sent to it as a `menu` event
//! carrying the item's id (see `IDS`); the rest
//! are the system's own items (Cut, Copy, Hide, Quit...), labelled with the app's name.

use tauri::menu::{AboutMetadata, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tauri::{AppHandle, Emitter, Manager, Runtime};

/// How the app is written everywhere a person can read it.
pub const APP_NAME: &str = "RecordPro";

/// The ids the page understands, in one place so the two sides agree.
pub const IDS: [&str; 9] = [
    "new-source",
    "open-file",
    "import",
    "settings",
    "update",
    "close-tab",
    "zoom-in",
    "zoom-out",
    "zoom-reset",
];

pub fn build<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<Menu<R>> {
    let item = |id: &str, label: &str, accelerator: Option<&str>| {
        MenuItem::with_id(app, id, label, true, accelerator)
    };

    let new_source = item("new-source", "New Data Source…", Some("CmdOrCtrl+N"))?;
    let open_file = item("open-file", "Open SQLite File…", Some("CmdOrCtrl+O"))?;
    let import = item("import", "Import Connections…", None)?;
    // No accelerator: the Settings shortcut can be changed in Settings, and the page owns it.
    let settings = item("settings", "Settings…", None)?;
    let update = item("update", "Update and Restart…", None)?;
    let close_tab = item("close-tab", "Close Tab", Some("CmdOrCtrl+W"))?;
    // Not the system's own Close Window, which takes Cmd+W for itself and would close the window
    // instead of the tab. This one goes through the window's normal close, so the app can still ask
    // about an open transaction first.
    let close_window = item("close-window", "Close Window", Some("CmdOrCtrl+Shift+W"))?;
    // Not the system's own Quit, which ends the app without asking the window. This one closes the
    // window, so the app can ask first when work would be lost.
    let quit = item("quit", &format!("Quit {APP_NAME}"), Some("CmdOrCtrl+Q"))?;
    let sep = || PredefinedMenuItem::separator(app);

    let about = AboutMetadata {
        name: Some(APP_NAME.into()),
        version: Some(app.package_info().version.to_string()),
        ..Default::default()
    };

    let file = Submenu::with_items(
        app,
        "File",
        true,
        &[
            &new_source,
            &open_file,
            &import,
            &sep()?,
            &update,
            &sep()?,
            &close_tab,
            &close_window,
        ],
    )?;
    // Elsewhere the app menu does not exist, so Settings and Quit live under File.
    #[cfg(not(target_os = "macos"))]
    {
        file.append(&sep()?)?;
        file.append(&settings)?;
        file.append(&quit)?;
    }
    let edit = Submenu::with_items(
        app,
        "Edit",
        true,
        &[
            &PredefinedMenuItem::undo(app, None)?,
            &PredefinedMenuItem::redo(app, None)?,
            &sep()?,
            &PredefinedMenuItem::cut(app, None)?,
            &PredefinedMenuItem::copy(app, None)?,
            &PredefinedMenuItem::paste(app, None)?,
            &PredefinedMenuItem::select_all(app, None)?,
        ],
    )?;
    let zoom_in = item("zoom-in", "Zoom In", Some("CmdOrCtrl+="))?;
    let zoom_out = item("zoom-out", "Zoom Out", Some("CmdOrCtrl+-"))?;
    let zoom_reset = item("zoom-reset", "Actual Size", Some("CmdOrCtrl+0"))?;
    let view = Submenu::with_items(
        app,
        "View",
        true,
        &[
            &zoom_reset,
            &zoom_in,
            &zoom_out,
            &sep()?,
            &PredefinedMenuItem::fullscreen(app, None)?,
        ],
    )?;
    let window = Submenu::with_items(
        app,
        "Window",
        true,
        &[
            &PredefinedMenuItem::minimize(app, None)?,
            &PredefinedMenuItem::maximize(app, Some("Zoom"))?,
        ],
    )?;

    #[cfg(target_os = "macos")]
    {
        let app_menu = Submenu::with_items(
            app,
            APP_NAME,
            true,
            &[
                &PredefinedMenuItem::about(app, Some(&format!("About {APP_NAME}")), Some(about))?,
                &sep()?,
                &settings,
                &sep()?,
                &PredefinedMenuItem::services(app, None)?,
                &sep()?,
                &PredefinedMenuItem::hide(app, Some(&format!("Hide {APP_NAME}")))?,
                &PredefinedMenuItem::hide_others(app, None)?,
                &PredefinedMenuItem::show_all(app, None)?,
                &sep()?,
                &quit,
            ],
        )?;
        Menu::with_items(app, &[&app_menu, &file, &edit, &view, &window])
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = about;
        Menu::with_items(app, &[&file, &edit, &view, &window])
    }
}

/// Pass a click on one of our own items to the page; the system items act by themselves.
pub fn handle<R: Runtime>(app: &AppHandle<R>, event: MenuEvent) {
    let id = event.id().as_ref();
    if id == "close-window" {
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.close();
        }
    } else if id == "quit" {
        match app.get_webview_window("main") {
            // Brought up first, so a question the page asks can be seen.
            Some(window) => {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
                let _ = window.close();
            }
            None => app.exit(0),
        }
    } else if IDS.contains(&id) {
        let _ = app.emit("menu", id);
    }
}

#[cfg(test)]
#[path = "../tests/unit/menu.rs"]
mod tests;
