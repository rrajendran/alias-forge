mod commands;
mod paths;
pub mod shell_config;
mod tray;
mod util;

use tauri::{Manager, RunEvent, WindowEvent};

pub fn run() {
    let app_paths = paths::AppPaths::detect();
    let tray_cfg = tray::load_config(&app_paths);

    let app = tauri::Builder::default()
        .plugin(
            tauri_plugin_log::Builder::new()
                .targets([
                    tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::Stdout),
                    tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::LogDir {
                        file_name: Some("AliasForge".into()),
                    }),
                ])
                .level(log::LevelFilter::Info)
                .build(),
        )
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .manage(app_paths.clone())
        .manage(tray::TrayState(std::sync::Mutex::new(tray_cfg)))
        .invoke_handler(tauri::generate_handler![
            commands::system_get_platform,
            commands::settings_load,
            commands::settings_save,
            commands::aliases_load,
            commands::aliases_save,
            commands::aliases_import,
            commands::aliases_export,
            commands::aliases_rollback,
            commands::shell_detect,
            commands::app_ready,
            commands::file_read,
            commands::file_write,
            commands::file_backup,
            commands::open_folder,
            commands::app_getlogpath,
            commands::updater_check,
            commands::updater_open_download,
            tray::tray_get_config,
            tray::tray_set_config,
        ])
        .setup(move |app| {
            let handle = app.handle().clone();
            if let Err(e) = std::fs::create_dir_all(app_paths.data_dir()) {
                log::error!("Could not create data directory: {e}");
            }
            set_dock_icon();
            if let Err(e) = tray::build(&handle, &app_paths) {
                log::error!("Tray unavailable: {e}");
            }
            // Small splash first; the main window appears when the UI says it is ready
            // (or after a safety timeout, so a failed start-up never leaves no window).
            let splash = tauri::WebviewWindowBuilder::new(
                app,
                "splash",
                tauri::WebviewUrl::App("splash.html".into()),
            )
            .title("AliasForge")
            .inner_size(340.0, 220.0)
            .decorations(false)
            .resizable(false)
            .center()
            .always_on_top(true)
            .skip_taskbar(true)
            .build();
            if splash.is_err() {
                commands::show_main(&handle);
            } else {
                let h = handle.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs(8));
                    commands::finish_splash(&h);
                });
            }
            log::info!("AliasForge {} started", env!("CARGO_PKG_VERSION"));
            Ok(())
        })
        .on_window_event(|window, event| {
            // Background mode: closing the window hides it instead of quitting.
            if window.label() != "main" {
                return;
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle();
                let tray_only = app.state::<tray::TrayState>().0.lock().unwrap().tray_only;
                if tray_only {
                    api.prevent_close();
                    let _ = window.hide();
                    tray::apply_tray_only(
                        app,
                        &app.state::<tray::TrayState>().0.lock().unwrap().clone(),
                    );
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("error while building AliasForge");

    app.run(|app, event| match event {
        // macOS keeps running with no windows (tray + dock reopen), like the Electron build.
        #[cfg(target_os = "macos")]
        RunEvent::ExitRequested { api, code, .. } if code.is_none() => api.prevent_exit(),
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => tray::show_main_window(app),
        _ => {
            let _ = app;
        }
    });
}

/// Show the AliasForge icon in the Dock even when run as a bare binary
/// (`cargo run` / `tauri dev`), where macOS would show a generic "exec" icon.
/// A packaged .app already has its icon; this just makes it match.
#[cfg(target_os = "macos")]
fn set_dock_icon() {
    use objc2::{AnyThread, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::NSData;
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let bytes = include_bytes!("../icons/icon.png");
    let data = NSData::with_bytes(bytes);
    if let Some(img) = NSImage::initWithData(NSImage::alloc(), &data) {
        unsafe { NSApplication::sharedApplication(mtm).setApplicationIconImage(Some(&img)) };
    }
}

#[cfg(not(target_os = "macos"))]
fn set_dock_icon() {}
