use crate::paths::AppPaths;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::sync::Mutex;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_autostart::ManagerExt;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrayConfig {
    pub tray_only: bool,
    pub launch_at_login: bool,
}

pub struct TrayState(pub Mutex<TrayConfig>);

pub fn load_config(paths: &AppPaths) -> TrayConfig {
    fs::read_to_string(paths.tray_config())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_config(paths: &AppPaths, cfg: &TrayConfig) {
    if let Ok(body) = serde_json::to_string_pretty(cfg) {
        if let Err(e) = crate::shell_config::atomic_write(&paths.tray_config(), &body) {
            log::error!("Failed to save tray config: {e}");
        }
    }
}

pub fn show_main_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
    }
}

/// Apply "background mode": hide the dock icon on macOS while the window is hidden.
pub fn apply_tray_only(app: &AppHandle, cfg: &TrayConfig) {
    #[cfg(target_os = "macos")]
    {
        let policy = if cfg.tray_only
            && app
                .get_webview_window("main")
                .map(|w| !w.is_visible().unwrap_or(true))
                .unwrap_or(false)
        {
            tauri::ActivationPolicy::Accessory
        } else {
            tauri::ActivationPolicy::Regular
        };
        let _ = app.set_activation_policy(policy);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (app, cfg);
}

fn set_login_item(app: &AppHandle, enabled: bool) {
    let al = app.autolaunch();
    let r = if enabled { al.enable() } else { al.disable() };
    if let Err(e) = r {
        log::warn!("Launch at login change failed: {e}");
    }
}

pub fn build(app: &AppHandle, paths: &AppPaths) -> tauri::Result<()> {
    let cfg = load_config(paths);
    let title = MenuItem::with_id(app, "title", "AliasForge", false, None::<&str>)?;
    let open = MenuItem::with_id(app, "open", "Open App", true, None::<&str>)?;
    let export = MenuItem::with_id(app, "export", "Export Aliases", true, None::<&str>)?;
    let import = MenuItem::with_id(app, "import", "Import Aliases", true, None::<&str>)?;
    let bg = CheckMenuItem::with_id(
        app,
        "bg",
        "Background Mode",
        true,
        cfg.tray_only,
        None::<&str>,
    )?;
    let login = CheckMenuItem::with_id(
        app,
        "login",
        "Launch at Login",
        true,
        cfg.launch_at_login,
        None::<&str>,
    )?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let sep3 = PredefinedMenuItem::separator(app)?;
    let menu = Menu::with_items(
        app,
        &[
            &title, &sep, &open, &export, &import, &sep2, &bg, &login, &sep3, &quit,
        ],
    )?;

    let (bg_c, login_c, paths_c) = (bg.clone(), login.clone(), paths.clone());
    let mut builder = TrayIconBuilder::with_id("main")
        .tooltip("AliasForge")
        .menu(&menu)
        .on_menu_event(move |app, event| match event.id().as_ref() {
            "open" => show_main_window(app),
            "export" => emit_action(app, "export-aliases"),
            "import" => emit_action(app, "import-aliases"),
            "bg" => {
                let state = app.state::<TrayState>();
                let mut c = state.0.lock().unwrap();
                c.tray_only = bg_c.is_checked().unwrap_or(!c.tray_only);
                save_config(&paths_c, &c);
                apply_tray_only(app, &c);
            }
            "login" => {
                let state = app.state::<TrayState>();
                let mut c = state.0.lock().unwrap();
                c.launch_at_login = login_c.is_checked().unwrap_or(!c.launch_at_login);
                save_config(&paths_c, &c);
                set_login_item(app, c.launch_at_login);
            }
            "quit" => app.exit(0),
            _ => {}
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

fn emit_action(app: &AppHandle, action: &str) {
    show_main_window(app);
    let _ = app.emit("tray-action", action);
}

#[tauri::command]
pub async fn tray_get_config(state: tauri::State<'_, TrayState>) -> Result<Value, String> {
    Ok(json!(*state.0.lock().unwrap()))
}

#[tauri::command]
pub async fn tray_set_config(
    app: AppHandle,
    paths: tauri::State<'_, AppPaths>,
    state: tauri::State<'_, TrayState>,
    new_config: Value,
) -> Result<Value, String> {
    let mut c = state.0.lock().unwrap();
    if let Some(b) = new_config.get("trayOnly").and_then(|v| v.as_bool()) {
        c.tray_only = b;
    }
    if let Some(b) = new_config.get("launchAtLogin").and_then(|v| v.as_bool()) {
        c.launch_at_login = b;
        set_login_item(&app, b);
    }
    save_config(&paths, &c);
    apply_tray_only(&app, &c);
    Ok(json!(*c))
}
