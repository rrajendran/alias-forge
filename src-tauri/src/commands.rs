//! Tauri commands. Names/return shapes mirror the old Electron IPC channels
//! (`settings:load` -> `settings_load`, ...), see ui/static/js/bridge.js.

use crate::paths::AppPaths;
use crate::shell_config::{self as sc, Alias, Platform};
use crate::util;
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};

pub const REPO: &str = "rrajendran/alias-forge";

fn default_settings(paths: &AppPaths, platform: Platform) -> Value {
    let export_paths = match platform {
        Platform::Windows => json!({
            "powershell": sc::config_path(&paths.home, platform, "powershell"),
            "cmd": sc::config_path(&paths.home, platform, "cmd"),
        }),
        _ => json!({
            "zsh": sc::config_path(&paths.home, platform, "zsh"),
            "bash": sc::config_path(&paths.home, platform, "bash"),
            "fish": sc::config_path(&paths.home, platform, "fish"),
        }),
    };
    json!({
        "theme": "dark",
        "defaultPlatform": "all",
        "exportPaths": export_paths,
        "exportStrategy": "dedicated",
        "backupCount": 5,
        "openOnLogin": false,
        "minimizeToTray": false
    })
}

fn read_json(path: &PathBuf) -> Result<Option<Value>, String> {
    match fs::read_to_string(path) {
        Ok(s) => serde_json::from_str(&s)
            .map(Some)
            .map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

fn backup_count(paths: &AppPaths) -> usize {
    read_json(&paths.data_file("settings.json"))
        .ok()
        .flatten()
        .and_then(|v| v.get("backupCount").and_then(|n| n.as_u64()))
        .map(|n| n as usize)
        .unwrap_or(sc::DEFAULT_BACKUP_COUNT)
        .max(1)
}

#[tauri::command]
pub async fn system_get_platform() -> Value {
    json!({
        "platform": Platform::current().node_name(),
        "arch": std::env::consts::ARCH,
        "version": env!("CARGO_PKG_VERSION"),
    })
}

#[tauri::command]
pub async fn settings_load(paths: State<'_, AppPaths>) -> Result<Value, String> {
    match read_json(&paths.data_file("settings.json")) {
        Ok(Some(v)) => Ok(v),
        Ok(None) => Ok(default_settings(&paths, Platform::current())),
        Err(_) => Err("Failed to load settings".into()),
    }
}

#[tauri::command]
pub async fn settings_save(paths: State<'_, AppPaths>, settings: Value) -> Result<Value, String> {
    let body = serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?;
    sc::atomic_write(&paths.data_file("settings.json"), &body)
        .map_err(|_| "Failed to save settings".to_string())?;
    Ok(json!({ "success": true }))
}

#[tauri::command]
pub async fn aliases_load(paths: State<'_, AppPaths>) -> Result<Value, String> {
    match read_json(&paths.data_file("aliases.json")) {
        Ok(Some(v)) => Ok(v),
        Ok(None) => Ok(json!({ "aliases": [], "profiles": [] })),
        Err(_) => Err("Failed to load aliases".into()),
    }
}

#[tauri::command]
pub async fn aliases_save(paths: State<'_, AppPaths>, data: Value) -> Result<Value, String> {
    let body = serde_json::to_string_pretty(&data).map_err(|e| e.to_string())?;
    sc::atomic_write(&paths.data_file("aliases.json"), &body)
        .map_err(|_| "Failed to save aliases".to_string())?;
    Ok(json!({ "success": true }))
}

#[tauri::command]
pub async fn shell_detect(paths: State<'_, AppPaths>) -> Result<Value, String> {
    let platform = Platform::current();
    let (shell, shell_path) =
        sc::detect_shell_name(platform, std::env::var("SHELL").ok().as_deref());
    Ok(json!({
        "platform": platform.node_name(),
        "defaultShell": shell,
        "shellPath": shell_path,
        "configPath": sc::config_path(&paths.home, platform, &shell),
        "shells": installed_shells(&paths.home, platform),
    }))
}

/// Shells installed on this machine, login shell first.
fn installed_shells(home: &std::path::Path, platform: Platform) -> Vec<sc::ShellInfo> {
    if platform == Platform::Windows {
        return ["powershell", "cmd"]
            .iter()
            .enumerate()
            .map(|(i, n)| sc::ShellInfo {
                name: (*n).into(),
                path: (*n).into(),
                config_path: sc::config_path(home, platform, n),
                is_default: i == 0,
            })
            .collect();
    }
    let mut dirs: Vec<std::path::PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    for d in ["/bin", "/usr/bin", "/usr/local/bin", "/opt/homebrew/bin"] {
        dirs.push(d.into());
    }
    let etc = std::fs::read_to_string("/etc/shells").unwrap_or_default();
    let mut v = sc::find_unix_shells(home, std::env::var("SHELL").ok().as_deref(), &etc, &dirs);
    v.sort_by_key(|s| !s.is_default);
    v
}

#[tauri::command]
pub async fn aliases_import(
    paths: State<'_, AppPaths>,
    shell_name: String,
) -> Result<Value, String> {
    let platform = Platform::current();
    // Only run a shell AliasForge detected itself, never an arbitrary name.
    let shell_path = installed_shells(&paths.home, platform)
        .into_iter()
        .find(|s| s.name == shell_name)
        .map(|s| s.path)
        .ok_or_else(|| format!("Unknown shell: {shell_name}"))?;
    let shell = shell_name.clone();
    let res = tauri::async_runtime::spawn_blocking(move || {
        let out = if platform == Platform::Windows {
            if shell == "powershell" {
                let mut c = std::process::Command::new("powershell");
                c.args([
                    "-NoProfile",
                    "-Command",
                    "Get-Alias | Format-Table -HideTableHeaders Name, Definition",
                ]);
                util::run_capture(c, Duration::from_secs(20))
            } else {
                let mut c = std::process::Command::new("cmd");
                c.args(["/C", "doskey /macros"]);
                util::run_capture(c, Duration::from_secs(20))
            }
        } else {
            let mut c = std::process::Command::new(&shell_path);
            c.args(["-i", "-c", "alias"]);
            util::run_capture(c, Duration::from_secs(20))
        }?;
        Ok::<_, String>(sc::parse_alias_output(&out, platform, &shell))
    })
    .await;
    Ok(match res {
        Ok(Ok(aliases)) => {
            let n = aliases.len();
            log::info!("Imported {n} aliases from {shell_name}");
            json!({ "success": true, "aliases": aliases, "count": n })
        }
        Ok(Err(e)) => {
            log::error!("Failed to import aliases: {e}");
            json!({ "success": false, "error": e })
        }
        Err(e) => json!({ "success": false, "error": e.to_string() }),
    })
}

#[tauri::command]
pub async fn aliases_export(
    paths: State<'_, AppPaths>,
    aliases: Vec<Alias>,
    shell_name: String,
) -> Result<Value, String> {
    let platform = Platform::current();
    let config = sc::config_path(&paths.home, platform, &shell_name);
    let keep = backup_count(&paths);
    match sc::write_aliases(&aliases, &config, platform, &shell_name, keep) {
        Ok(r) => Ok(json!({
            "success": true,
            "path": r.path,
            "backupPath": r.backup_path,
            "skipped": r.skipped,
        })),
        Err(e) => {
            log::error!("Failed to export aliases: {e}");
            Ok(json!({ "success": false, "error": e }))
        }
    }
}

#[tauri::command]
pub async fn aliases_rollback(
    paths: State<'_, AppPaths>,
    shell_name: String,
    backup_path: Option<String>,
) -> Result<Value, String> {
    let platform = Platform::current();
    let config = sc::config_path(&paths.home, platform, &shell_name);
    let keep = backup_count(&paths);
    let chosen = backup_path.map(PathBuf::from);
    match sc::rollback(&config, chosen.as_deref(), keep) {
        Ok(restored) => Ok(json!({ "success": true, "path": config, "restoredFrom": restored })),
        Err(e) => Ok(json!({ "success": false, "error": e })),
    }
}

#[tauri::command]
pub async fn file_read(paths: State<'_, AppPaths>, file_path: String) -> Result<Value, String> {
    Ok(
        match sc::validate_path(&file_path, &paths.allowed_roots())
            .and_then(|p| fs::read_to_string(p).map_err(|e| e.to_string()))
        {
            Ok(content) => json!({ "success": true, "content": content }),
            Err(e) => json!({ "success": false, "error": e }),
        },
    )
}

#[tauri::command]
pub async fn file_write(
    paths: State<'_, AppPaths>,
    file_path: String,
    content: String,
) -> Result<Value, String> {
    Ok(
        match sc::validate_path(&file_path, &paths.allowed_roots())
            .and_then(|p| sc::atomic_write(&p, &content))
        {
            Ok(()) => json!({ "success": true }),
            Err(e) => json!({ "success": false, "error": e }),
        },
    )
}

#[tauri::command]
pub async fn file_backup(paths: State<'_, AppPaths>, file_path: String) -> Result<Value, String> {
    let keep = backup_count(&paths);
    Ok(
        match sc::validate_path(&file_path, &paths.allowed_roots())
            .and_then(|p| sc::backup_file(&p, keep))
        {
            Ok(Some(b)) => json!({ "success": true, "backupPath": b }),
            Ok(None) => json!({ "success": false, "error": "File does not exist" }),
            Err(e) => json!({ "success": false, "error": e }),
        },
    )
}

#[tauri::command]
pub async fn open_folder(paths: State<'_, AppPaths>, folder_path: String) -> Result<Value, String> {
    Ok(
        match sc::validate_path(&folder_path, &paths.allowed_roots())
            .and_then(|p| util::open_with_os(&p.to_string_lossy()))
        {
            Ok(()) => json!({ "success": true }),
            Err(e) => json!({ "success": false, "error": e }),
        },
    )
}

#[tauri::command]
pub async fn app_getlogpath(app: AppHandle) -> Value {
    match app.path().app_log_dir() {
        Ok(dir) => json!({ "success": true, "logPath": dir.join("AliasForge.log") }),
        Err(e) => json!({ "success": false, "error": e.to_string() }),
    }
}

// ----------------------------------------------------------------- updates

fn emit_status(app: &AppHandle, status: &str, data: Value) {
    let _ = app.emit("update-status", json!({ "status": status, "data": data }));
}

fn fetch_latest_release() -> Result<Value, String> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    ureq::get(&url)
        .set("User-Agent", "AliasForge-app")
        .set("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(15))
        .call()
        .map_err(|e| e.to_string())?
        .into_json::<Value>()
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn updater_check(app: AppHandle) -> Value {
    emit_status(&app, "checking", json!({}));
    let res = tauri::async_runtime::spawn_blocking(fetch_latest_release).await;
    match res {
        Ok(Ok(rel)) => {
            let tag = rel.get("tag_name").and_then(|v| v.as_str()).unwrap_or("");
            let notes = rel.get("body").and_then(|v| v.as_str()).unwrap_or("");
            if util::is_newer(tag, env!("CARGO_PKG_VERSION")) {
                let version = tag.trim_start_matches('v');
                emit_status(&app, "available", json!({ "version": version }));
                json!({ "success": true, "updateAvailable": true, "version": version, "releaseNotes": notes })
            } else {
                emit_status(&app, "not-available", json!({}));
                json!({ "success": true, "updateAvailable": false })
            }
        }
        Ok(Err(e)) => {
            emit_status(&app, "error", json!({ "message": e }));
            json!({ "success": false, "error": e })
        }
        Err(e) => json!({ "success": false, "error": e.to_string() }),
    }
}

#[tauri::command]
pub async fn updater_open_download() -> Value {
    match util::open_with_os(&format!("https://github.com/{REPO}/releases/latest")) {
        Ok(()) => json!({ "success": true }),
        Err(e) => json!({ "success": false, "error": e }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn electron_era_data_files_load_unchanged() {
        let dir0 = tempfile::tempdir().unwrap();
        let example = dir0.path().join("aliases.example.json");
        fs::write(
            &example,
            r#"{"aliases":[{"id":"1","name":"gs","command":"git status","enabled":true,"tags":["git"]}]}"#,
        )
        .unwrap();
        let v = read_json(&example).unwrap().expect("example file exists");
        assert!(v.get("aliases").map(|a| a.is_array()).unwrap_or(false));
        // saving then loading must not change the JSON value
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("aliases.json");
        sc::atomic_write(&p, &serde_json::to_string_pretty(&v).unwrap()).unwrap();
        assert_eq!(read_json(&p).unwrap().unwrap(), v);
    }

    #[test]
    fn missing_files_give_defaults_and_corrupt_is_error() {
        let dir = tempfile::tempdir().unwrap();
        assert!(read_json(&dir.path().join("nope.json")).unwrap().is_none());
        let bad = dir.path().join("bad.json");
        fs::write(&bad, "{not json").unwrap();
        assert!(read_json(&bad).is_err());
    }

    #[test]
    fn default_settings_match_electron_defaults() {
        let paths = AppPaths {
            home: PathBuf::from("/h"),
            user_data: PathBuf::from("/u"),
        };
        let s = default_settings(&paths, Platform::Mac);
        assert_eq!(s["theme"], "dark");
        assert_eq!(s["backupCount"], 5);
        assert_eq!(
            s["exportPaths"]["zsh"].as_str().unwrap().replace('\\', "/"),
            "/h/.zshrc"
        );
        assert_eq!(s["exportStrategy"], "dedicated");
    }
}

/// Show the main window (used when there is no splash to close).
pub fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.maximize();
    }
}

/// Close the splash and show the main window. Does nothing once the splash is
/// gone, so a late timer or a page reload cannot pop a hidden window back up.
pub fn finish_splash(app: &AppHandle) {
    if let Some(sp) = app.get_webview_window("splash") {
        let _ = sp.destroy();
        show_main(app);
    }
}

#[tauri::command]
pub async fn app_ready(app: AppHandle) {
    finish_splash(&app);
}
