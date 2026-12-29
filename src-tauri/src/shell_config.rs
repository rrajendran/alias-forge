//! Shell config handling: managed block rendering, safe write (backup +
//! atomic replace), rollback and alias import parsing.
//!
//! Safety contract (see MIGRATION_PLAN_RUST.md section 3):
//! 1. Always back up an existing config before writing.
//! 2. Only the text between the AliasForge markers is ever replaced; every
//!    byte outside the managed block is preserved.
//! 3. Writes are atomic (temp file + rename).
//! 4. Rollback restores a previous backup (and backs up the current file first).

use regex::Regex;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};

pub const BLOCK_NAME: &str = "AliasForge managed aliases";
pub const BACKUP_INFIX: &str = ".aliasforge-backup-";
pub const DEFAULT_BACKUP_COUNT: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Mac,
    Windows,
    Linux,
}

impl Platform {
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            Platform::Mac
        } else if cfg!(target_os = "windows") {
            Platform::Windows
        } else {
            Platform::Linux
        }
    }
    /// Same strings Node's `process.platform` used.
    pub fn node_name(self) -> &'static str {
        match self {
            Platform::Mac => "darwin",
            Platform::Windows => "win32",
            Platform::Linux => "linux",
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct Alias {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImportedAlias {
    pub id: String,
    pub name: String,
    pub command: String,
    pub description: String,
    pub tags: Vec<String>,
    pub enabled: bool,
    pub source: String,
}

pub fn config_path(home: &Path, platform: Platform, shell: &str) -> PathBuf {
    if platform == Platform::Windows {
        if shell == "powershell" {
            home.join("Documents")
                .join("PowerShell")
                .join("Microsoft.PowerShell_profile.ps1")
        } else {
            home.join("aliases.cmd")
        }
    } else {
        match shell {
            "zsh" => home.join(".zshrc"),
            "fish" => home.join(".config").join("fish").join("config.fish"),
            _ => home.join(".bashrc"),
        }
    }
}

pub fn detect_shell_name(platform: Platform, shell_env: Option<&str>) -> (String, String) {
    if platform == Platform::Windows {
        return (
            "powershell".into(),
            shell_env.unwrap_or("powershell.exe").into(),
        );
    }
    let path = shell_env.unwrap_or("/bin/bash").to_string();
    let base = Path::new(&path)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let name = if base.contains("zsh") {
        "zsh"
    } else if base.contains("fish") {
        "fish"
    } else {
        "bash"
    };
    (name.into(), path)
}

/// A shell found on this machine that AliasForge can manage.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ShellInfo {
    pub name: String,
    pub path: String,
    #[serde(rename = "configPath")]
    pub config_path: PathBuf,
    #[serde(rename = "isDefault")]
    pub is_default: bool,
}

/// Shells AliasForge can write for on Unix. Each has a config writer above.
const UNIX_SHELLS: [&str; 3] = ["zsh", "bash", "fish"];

/// Find installed shells. `etc_shells` is the text of /etc/shells and `dirs`
/// the directories to look in (PATH plus common install folders).
pub fn find_unix_shells(
    home: &Path,
    shell_env: Option<&str>,
    etc_shells: &str,
    dirs: &[PathBuf],
) -> Vec<ShellInfo> {
    let (default_name, default_path) = detect_shell_name(Platform::Linux, shell_env);
    let mut out: Vec<ShellInfo> = Vec::new();
    for name in UNIX_SHELLS {
        let mut found: Option<PathBuf> = None;
        // The login shell wins, so imports use the exact binary the user runs.
        if name == default_name && Path::new(&default_path).is_file() {
            found = Some(PathBuf::from(&default_path));
        }
        if found.is_none() {
            found = etc_shells
                .lines()
                .map(str::trim)
                .filter(|l| !l.starts_with('#') && !l.is_empty())
                .map(PathBuf::from)
                .find(|p| p.file_name().is_some_and(|f| f == name) && p.is_file());
        }
        if found.is_none() {
            found = dirs.iter().map(|d| d.join(name)).find(|p| p.is_file());
        }
        if let Some(p) = found {
            out.push(ShellInfo {
                name: name.into(),
                path: p.to_string_lossy().into(),
                config_path: config_path(home, Platform::Linux, name),
                is_default: name == default_name,
            });
        }
    }
    // Always offer the login shell, even if it is not on the list above.
    if !out.iter().any(|s| s.is_default) {
        out.push(ShellInfo {
            name: default_name.clone(),
            path: default_path,
            config_path: config_path(home, Platform::Linux, &default_name),
            is_default: true,
        });
    }
    out
}

/// Reject traversal and anything outside the user's home or the app data dir.
/// Resolves symlinks on the deepest existing ancestor so a link cannot escape.
pub fn validate_path(raw: &str, allowed_roots: &[PathBuf]) -> Result<PathBuf, String> {
    let p = PathBuf::from(raw);
    if !p.is_absolute() {
        return Err("Invalid file path".into());
    }
    if p.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err("Invalid file path".into());
    }
    let resolved = resolve_existing_prefix(&p);
    for root in allowed_roots {
        let root = resolve_existing_prefix(root);
        if resolved.starts_with(&root) {
            return Ok(p);
        }
    }
    Err("Path is outside the allowed folders".into())
}

fn resolve_existing_prefix(p: &Path) -> PathBuf {
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    let mut cur = p.to_path_buf();
    loop {
        if let Ok(c) = fs::canonicalize(&cur) {
            let mut out = c;
            for t in tail.iter().rev() {
                out.push(t);
            }
            return out;
        }
        match (cur.file_name().map(|s| s.to_os_string()), cur.parent()) {
            (Some(name), Some(parent)) => {
                tail.push(name);
                cur = parent.to_path_buf();
            }
            _ => return p.to_path_buf(),
        }
    }
}

// ---------------------------------------------------------------- rendering

fn comment_prefix(platform: Platform, shell: &str) -> &'static str {
    if platform == Platform::Windows && shell != "powershell" {
        "REM"
    } else {
        "#"
    }
}

pub fn block_markers(platform: Platform, shell: &str) -> (String, String) {
    let c = comment_prefix(platform, shell);
    (
        format!("{c} >>> {BLOCK_NAME} >>>"),
        format!("{c} <<< {BLOCK_NAME} <<<"),
    )
}

fn valid_alias_name(name: &str) -> bool {
    Regex::new(r"^[A-Za-z_][A-Za-z0-9_.-]*$")
        .unwrap()
        .is_match(name)
}

fn one_line(s: &str) -> String {
    s.replace(['\r', '\n'], " ")
}

/// Returns (block text without trailing newline, names skipped as unsafe).
pub fn render_block(
    aliases: &[Alias],
    platform: Platform,
    shell: &str,
    timestamp: &str,
) -> (String, Vec<String>) {
    let c = comment_prefix(platform, shell);
    let (start, end) = block_markers(platform, shell);
    let mut out = format!(
        "{start}\n{c} Managed by AliasForge - do not edit manually\n{c} Last updated: {timestamp}\n\n"
    );
    let mut skipped = Vec::new();
    for a in aliases.iter().filter(|a| a.enabled) {
        if !valid_alias_name(&a.name) || a.command.trim().is_empty() {
            skipped.push(a.name.clone());
            continue;
        }
        if !a.description.is_empty() {
            out.push_str(&format!("{c} {}\n", one_line(&a.description)));
        }
        let cmd = one_line(&a.command);
        if platform == Platform::Windows && shell == "powershell" {
            out.push_str(&format!("function {} {{ {} }}\n", a.name, cmd));
        } else if platform == Platform::Windows {
            out.push_str(&format!("doskey {}={}\n", a.name, cmd));
        } else {
            out.push_str(&format!(
                "alias {}='{}'\n",
                a.name,
                cmd.replace('\'', "'\\''")
            ));
        }
    }
    // Disabled aliases: remove any definition that exists elsewhere (the user's
    // own line above the block, or a shell default), so "disabled" really means
    // off in new shells. Only text inside the managed block is written.
    let mut removed: Vec<&str> = Vec::new();
    for a in aliases.iter().filter(|a| !a.enabled) {
        let still_enabled = aliases.iter().any(|o| o.enabled && o.name == a.name);
        if !valid_alias_name(&a.name) || still_enabled || removed.contains(&a.name.as_str()) {
            continue;
        }
        removed.push(&a.name);
        if removed.len() == 1 {
            out.push_str(&format!("\n{c} Disabled aliases\n"));
        }
        let n = &a.name;
        if platform == Platform::Windows && shell == "powershell" {
            out.push_str(&format!(
                "Remove-Item Function:\\{n} -ErrorAction SilentlyContinue\n"
            ));
        } else if platform == Platform::Windows {
            out.push_str(&format!("doskey {n}=\n"));
        } else if shell == "fish" {
            out.push_str(&format!("functions -e {n} 2>/dev/null\n"));
        } else {
            out.push_str(&format!("unalias {n} 2>/dev/null\n"));
        }
    }
    out.push_str(&format!("\n{end}"));
    (out, skipped)
}

/// Insert or replace the managed block. Bytes outside the block are untouched.
pub fn apply_block(
    existing: &str,
    block: &str,
    platform: Platform,
    shell: &str,
) -> Result<String, String> {
    let (start, end) = block_markers(platform, shell);
    let s = existing.find(&start);
    let e = existing.find(&end);
    match (s, e) {
        (Some(s), Some(e)) if s < e => {
            let after = e + end.len();
            Ok(format!("{}{}{}", &existing[..s], block, &existing[after..]))
        }
        (None, None) => {
            let mut out = String::from(existing);
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(block);
            out.push('\n');
            Ok(out)
        }
        // One marker missing or out of order: refuse rather than guess.
        _ => Err(
            "The AliasForge managed block in your shell config is damaged (missing or misordered marker). Nothing was changed."
                .into(),
        ),
    }
}

// ------------------------------------------------------------------ writing

fn timestamp_for_file() -> String {
    chrono::Utc::now()
        .format("%Y-%m-%dT%H-%M-%S-%3fZ")
        .to_string()
}

/// Write via temp file in the same directory, then rename. Follows symlinks so
/// dotfile-manager links are updated in place.
pub fn atomic_write(path: &Path, content: &str) -> Result<(), String> {
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let dir = target.parent().ok_or("Invalid path")?;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let tmp = dir.join(format!(
        ".{}.aliasforge-tmp-{}",
        target
            .file_name()
            .map(|s| s.to_string_lossy())
            .unwrap_or_default(),
        std::process::id()
    ));
    {
        let mut f = fs::File::create(&tmp).map_err(|e| e.to_string())?;
        f.write_all(content.as_bytes()).map_err(|e| e.to_string())?;
        f.sync_all().map_err(|e| e.to_string())?;
    }
    if let Ok(meta) = fs::metadata(&target) {
        let _ = fs::set_permissions(&tmp, meta.permissions());
    }
    fs::rename(&tmp, &target).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e.to_string()
    })
}

/// Copy `path` to `<path>.aliasforge-backup-<ts>` and prune old backups.
/// Returns None when there is nothing to back up.
pub fn backup_file(path: &Path, keep: usize) -> Result<Option<PathBuf>, String> {
    if !path.exists() {
        return Ok(None);
    }
    let name = path
        .file_name()
        .ok_or("Invalid path")?
        .to_string_lossy()
        .to_string();
    let backup = path.with_file_name(format!("{name}{BACKUP_INFIX}{}", timestamp_for_file()));
    fs::copy(path, &backup).map_err(|e| format!("Backup failed, nothing written: {e}"))?;
    prune_backups(path, keep);
    Ok(Some(backup))
}

pub fn list_backups(path: &Path) -> Vec<PathBuf> {
    let Some(dir) = path.parent() else {
        return vec![];
    };
    let Some(name) = path.file_name().map(|s| s.to_string_lossy().to_string()) else {
        return vec![];
    };
    let prefix = format!("{name}{BACKUP_INFIX}");
    let mut v: Vec<PathBuf> = fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .map(|n| n.to_string_lossy().starts_with(&prefix))
                        .unwrap_or(false)
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort(); // timestamps sort lexicographically; oldest first
    v
}

fn prune_backups(path: &Path, keep: usize) {
    let keep = keep.max(1);
    let all = list_backups(path);
    if all.len() > keep {
        for old in &all[..all.len() - keep] {
            let _ = fs::remove_file(old);
        }
    }
}

pub struct ExportResult {
    pub path: PathBuf,
    pub backup_path: Option<PathBuf>,
    pub skipped: Vec<String>,
}

pub fn write_aliases(
    aliases: &[Alias],
    config: &Path,
    platform: Platform,
    shell: &str,
    keep_backups: usize,
) -> Result<ExportResult, String> {
    let existing = match fs::read(config) {
        Ok(bytes) => String::from_utf8(bytes)
            .map_err(|_| "Shell config is not valid UTF-8; nothing was changed.".to_string())?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.to_string()),
    };
    let ts = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let (block, skipped) = render_block(aliases, platform, shell, &ts);
    // Compute first: a damaged block aborts before we touch anything.
    let new_content = apply_block(&existing, &block, platform, shell)?;
    let backup_path = backup_file(config, keep_backups)?;
    atomic_write(config, &new_content)?;
    Ok(ExportResult {
        path: config.to_path_buf(),
        backup_path,
        skipped,
    })
}

/// Restore the given backup (or the newest one) over the config. The current
/// file is backed up first so a rollback can itself be undone.
pub fn rollback(
    config: &Path,
    backup: Option<&Path>,
    keep_backups: usize,
) -> Result<PathBuf, String> {
    let chosen = match backup {
        Some(b) => {
            if !list_backups(config).iter().any(|x| x == b) {
                return Err("That file is not an AliasForge backup of this config".into());
            }
            b.to_path_buf()
        }
        None => list_backups(config)
            .pop()
            .ok_or("No backups found for this shell config")?,
    };
    let content = fs::read(&chosen).map_err(|e| e.to_string())?;
    let content =
        String::from_utf8(content).map_err(|_| "Backup is not valid UTF-8".to_string())?;
    backup_file(config, keep_backups + 1)?;
    atomic_write(config, &content)?;
    Ok(chosen)
}

// ------------------------------------------------------------------- import

pub fn clean_output(raw: &str) -> String {
    let osc = Regex::new(r"\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)").unwrap();
    let csi = Regex::new(r"\x1b\[[0-9;]*[A-Za-z]").unwrap();
    let ctl = Regex::new(r"[\x00-\x08\x0B\x0C\x0E-\x1F\x7F]").unwrap();
    let s = osc.replace_all(raw, "");
    let s = csi.replace_all(&s, "");
    ctl.replace_all(&s, "").to_string()
}

fn imported(i: usize, name: &str, command: &str, ms: u128) -> ImportedAlias {
    let salt = (ms ^ ((i as u128 + 1) * 2654435761)) % 0xFFFFFFF;
    ImportedAlias {
        id: format!("imported-{ms}-{i}-{salt:x}"),
        name: name.to_string(),
        command: command.to_string(),
        description: String::new(),
        tags: vec!["imported".into()],
        enabled: true,
        source: "system".into(),
    }
}

pub fn parse_alias_output(stdout: &str, platform: Platform, shell: &str) -> Vec<ImportedAlias> {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let cleaned = clean_output(stdout);
    let name_ok = Regex::new(r"^[A-Za-z_][A-Za-z0-9_-]*$").unwrap();
    let eq = Regex::new(r"^([^=]+)=(.+)$").unwrap();
    let ws2 = Regex::new(r"\s{2,}").unwrap();
    let mut out = Vec::new();
    for (i, raw) in cleaned.split('\n').map(str::trim).enumerate() {
        if raw.is_empty() {
            continue;
        }
        let line = raw.strip_prefix("alias ").map(str::trim).unwrap_or(raw);
        if platform == Platform::Windows && shell == "powershell" {
            let parts: Vec<&str> = ws2.split(line).collect();
            if parts.len() >= 2 {
                out.push(imported(i, parts[0].trim(), parts[1].trim(), ms));
            }
        } else if platform == Platform::Windows {
            if let Some(m) = eq.captures(line) {
                out.push(imported(i, m[1].trim(), m[2].trim(), ms));
            }
        } else if let Some(m) = eq.captures(line) {
            let name = m[1].trim();
            let mut command = m[2].trim();
            if command.len() >= 2
                && ((command.starts_with('\'') && command.ends_with('\''))
                    || (command.starts_with('"') && command.ends_with('"')))
            {
                command = &command[1..command.len() - 1];
            }
            if name_ok.is_match(name) {
                out.push(imported(i, name, command, ms));
            }
        } else if shell == "fish" {
            // fish prints: alias name 'command'  (prefix already stripped)
            if let Some((name, rest)) = line.split_once(char::is_whitespace) {
                let rest = rest.trim();
                let command = if rest.len() >= 2 && rest.starts_with('\'') && rest.ends_with('\'') {
                    &rest[1..rest.len() - 1]
                } else {
                    rest
                };
                if name_ok.is_match(name) {
                    out.push(imported(i, name, command, ms));
                }
            }
        }
    }
    out
}

// -------------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn al(name: &str, cmd: &str, enabled: bool) -> Alias {
        Alias {
            name: name.into(),
            command: cmd.into(),
            description: String::new(),
            enabled,
        }
    }

    const U: Platform = Platform::Mac;

    #[test]
    fn config_paths_per_shell() {
        let h = Path::new("/h");
        assert_eq!(config_path(h, U, "zsh"), Path::new("/h/.zshrc"));
        assert_eq!(config_path(h, U, "bash"), Path::new("/h/.bashrc"));
        assert_eq!(
            config_path(h, Platform::Linux, "fish"),
            Path::new("/h/.config/fish/config.fish")
        );
        assert_eq!(config_path(h, U, "unknown"), Path::new("/h/.bashrc"));
        assert!(config_path(h, Platform::Windows, "powershell")
            .ends_with("Microsoft.PowerShell_profile.ps1"));
        assert_eq!(
            config_path(h, Platform::Windows, "cmd"),
            Path::new("/h/aliases.cmd")
        );
    }

    #[test]
    fn finds_installed_shells_and_marks_default() {
        let d = tempfile::tempdir().unwrap();
        let bin = d.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        for n in ["zsh", "fish", "tcsh"] {
            std::fs::write(bin.join(n), "").unwrap();
        }
        let zsh = bin.join("zsh");
        let etc = format!(
            "# c\n{}\n{}\n/nope/bash\n",
            zsh.display(),
            bin.join("tcsh").display()
        );
        let got = find_unix_shells(
            d.path(),
            Some(zsh.to_str().unwrap()),
            &etc,
            std::slice::from_ref(&bin),
        );
        let names: Vec<_> = got.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["zsh", "fish"]); // bash missing, tcsh unsupported
        assert!(got[0].is_default && !got[1].is_default);
        assert!(got[1].config_path.ends_with(".config/fish/config.fish"));
    }

    #[test]
    fn login_shell_is_listed_even_if_not_found() {
        let d = tempfile::tempdir().unwrap();
        let got = find_unix_shells(d.path(), Some("/nowhere/zsh"), "", &[]);
        assert_eq!(got.len(), 1);
        assert!(got[0].is_default && got[0].name == "zsh");
    }

    #[test]
    fn detects_shells() {
        assert_eq!(detect_shell_name(U, Some("/bin/zsh")).0, "zsh");
        assert_eq!(detect_shell_name(U, Some("/usr/local/bin/fish")).0, "fish");
        assert_eq!(detect_shell_name(U, Some("/bin/sh")).0, "bash");
        assert_eq!(detect_shell_name(U, None).0, "bash");
        assert_eq!(detect_shell_name(Platform::Windows, None).0, "powershell");
    }

    #[test]
    fn renders_per_shell_syntax() {
        let a = vec![
            al("ll", "ls -la", true),
            al("off", "x", false),
            al("q", "echo 'hi'", true),
        ];
        let (b, sk) = render_block(&a, U, "zsh", "T");
        assert!(sk.is_empty());
        assert!(b.contains("alias ll='ls -la'\n"));
        assert!(!b.contains("\nalias off="));
        assert!(b.contains("unalias off 2>/dev/null\n"));
        assert!(b.contains(r"alias q='echo '\''hi'\'''"));
        let (ps, _) = render_block(&a, Platform::Windows, "powershell", "T");
        assert!(ps.contains("function ll { ls -la }"));
        assert!(ps.contains("Remove-Item Function:\\off"));
        let (cmd, _) = render_block(&a, Platform::Windows, "cmd", "T");
        assert!(cmd.contains("doskey ll=ls -la"));
        assert!(cmd.contains("doskey off=\n"));
        assert!(cmd.starts_with("REM >>>"));
        let (fish, _) = render_block(&a, U, "fish", "T");
        assert!(fish.contains("functions -e off 2>/dev/null\n"));
    }

    #[test]
    fn disabled_alias_is_unaliased_after_the_user_line_and_only_in_block() {
        let (b, _) = render_block(&[al("k", "kubectl", false)], U, "zsh", "T");
        let user = "alias k='kubectl'\nexport A=1\n";
        let out = apply_block(user, &b, U, "zsh").unwrap();
        assert!(
            out.starts_with(user),
            "user content must stay byte-identical"
        );
        assert!(out.find("alias k='kubectl'").unwrap() < out.find("unalias k").unwrap());
        // a duplicate name that is still enabled is not unaliased
        let dup = [al("k", "a", false), al("k", "b", true)];
        let (b2, _) = render_block(&dup, U, "zsh", "T");
        assert!(!b2.contains("unalias k"));
        // unsafe names never reach the file
        let (b3, _) = render_block(&[al("x;rm", "c", false)], U, "zsh", "T");
        assert!(!b3.contains("unalias"));
    }

    #[test]
    fn unsafe_names_and_newlines_are_neutralised() {
        let mut bad = al("a;rm -rf ~", "x", true);
        let mut desc = al("ok", "echo a\nrm -rf ~", true);
        desc.description = "d\nrm -rf ~".into();
        bad.description = String::new();
        let (b, sk) = render_block(&[bad, desc], U, "bash", "T");
        assert_eq!(sk, vec!["a;rm -rf ~".to_string()]);
        assert!(!b.contains("\nrm -rf"));
    }

    #[test]
    fn insert_into_empty_and_missing_trailing_newline() {
        let (b, _) = render_block(&[al("a", "b", true)], U, "zsh", "T");
        let out = apply_block("", &b, U, "zsh").unwrap();
        assert!(out.starts_with("# >>> AliasForge"));
        assert!(out.ends_with("<<< AliasForge managed aliases <<<\n"));
        let out2 = apply_block("export X=1", &b, U, "zsh").unwrap();
        assert!(out2.starts_with("export X=1\n\n# >>>"));
    }

    #[test]
    fn replace_keeps_every_byte_outside_block() {
        let (b1, _) = render_block(&[al("a", "one", true)], U, "zsh", "T1");
        let (b2, _) = render_block(&[al("a", "two", true)], U, "zsh", "T2");
        let before = "export A=1  \r\n# mine\n\n\n";
        let after = "\n\n  trailing user text  \n\n";
        let doc = format!("{before}{b1}{after}");
        let out = apply_block(&doc, &b2, U, "zsh").unwrap();
        assert!(out.starts_with(before));
        assert!(out.ends_with(after));
        assert!(out.contains("alias a='two'"));
        assert!(!out.contains("alias a='one'"));
        // idempotent
        assert_eq!(apply_block(&out, &b2, U, "zsh").unwrap(), out);
    }

    #[test]
    fn damaged_block_is_refused() {
        let (b, _) = render_block(&[], U, "zsh", "T");
        assert!(apply_block("# >>> AliasForge managed aliases >>>\nx", &b, U, "zsh").is_err());
        assert!(apply_block(
            "x\n# <<< AliasForge managed aliases <<<\n# >>> AliasForge managed aliases >>>",
            &b,
            U,
            "zsh"
        )
        .is_err());
    }

    #[test]
    fn write_backs_up_and_preserves_user_content() {
        let d = tempdir().unwrap();
        let rc = d.path().join(".zshrc");
        fs::write(&rc, "export KEEP=1\nalias mine='x'\n").unwrap();
        let r = write_aliases(&[al("ll", "ls -la", true)], &rc, U, "zsh", 5).unwrap();
        let backup = r.backup_path.unwrap();
        assert_eq!(
            fs::read_to_string(backup).unwrap(),
            "export KEEP=1\nalias mine='x'\n"
        );
        let now = fs::read_to_string(&rc).unwrap();
        assert!(now.starts_with("export KEEP=1\nalias mine='x'\n"));
        assert!(now.contains("alias ll='ls -la'"));
    }

    #[test]
    fn write_creates_missing_file_and_dirs() {
        let d = tempdir().unwrap();
        let rc = d.path().join(".config/fish/config.fish");
        let r = write_aliases(&[al("a", "b", true)], &rc, Platform::Linux, "fish", 5).unwrap();
        assert!(r.backup_path.is_none());
        assert!(rc.exists());
    }

    #[test]
    fn damaged_block_leaves_file_and_backups_untouched() {
        let d = tempdir().unwrap();
        let rc = d.path().join(".bashrc");
        let bad = "# >>> AliasForge managed aliases >>>\nuser stuff\n";
        fs::write(&rc, bad).unwrap();
        assert!(write_aliases(&[], &rc, U, "bash", 5).is_err());
        assert_eq!(fs::read_to_string(&rc).unwrap(), bad);
        assert!(list_backups(&rc).is_empty());
    }

    #[test]
    fn non_utf8_config_is_not_modified() {
        let d = tempdir().unwrap();
        let rc = d.path().join(".bashrc");
        fs::write(&rc, [0xff, 0xfe, b'a']).unwrap();
        assert!(write_aliases(&[al("a", "b", true)], &rc, U, "bash", 5).is_err());
        assert_eq!(fs::read(&rc).unwrap(), vec![0xff, 0xfe, b'a']);
    }

    #[test]
    fn backups_are_pruned_to_limit() {
        let d = tempdir().unwrap();
        let rc = d.path().join(".zshrc");
        fs::write(&rc, "x\n").unwrap();
        for i in 0..8 {
            fs::write(
                d.path().join(format!(
                    ".zshrc{BACKUP_INFIX}2020-01-0{}T00-00-00-000Z",
                    i + 1
                )),
                "old",
            )
            .unwrap();
        }
        write_aliases(&[], &rc, U, "zsh", 5).unwrap();
        assert_eq!(list_backups(&rc).len(), 5);
    }

    #[test]
    fn rollback_restores_latest_and_is_undoable() {
        let d = tempdir().unwrap();
        let rc = d.path().join(".zshrc");
        fs::write(&rc, "original\n").unwrap();
        write_aliases(&[al("a", "b", true)], &rc, U, "zsh", 5).unwrap();
        assert!(fs::read_to_string(&rc).unwrap().contains("alias a='b'"));
        rollback(&rc, None, 5).unwrap();
        assert_eq!(fs::read_to_string(&rc).unwrap(), "original\n");
        // the pre-rollback state is itself in a backup
        assert!(list_backups(&rc)
            .iter()
            .any(|p| fs::read_to_string(p).unwrap().contains("alias a='b'")));
    }

    #[test]
    fn rollback_rejects_foreign_files_and_empty_history() {
        let d = tempdir().unwrap();
        let rc = d.path().join(".zshrc");
        fs::write(&rc, "x").unwrap();
        assert!(rollback(&rc, None, 5).is_err());
        let evil = d.path().join("evil");
        fs::write(&evil, "pwn").unwrap();
        assert!(rollback(&rc, Some(&evil), 5).is_err());
        assert_eq!(fs::read_to_string(&rc).unwrap(), "x");
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_config_is_updated_in_place() {
        let d = tempdir().unwrap();
        let real = d.path().join("dotfiles-zshrc");
        let link = d.path().join(".zshrc");
        fs::write(&real, "keep\n").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        write_aliases(&[al("a", "b", true)], &link, U, "zsh", 5).unwrap();
        assert!(fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        assert!(fs::read_to_string(&real).unwrap().contains("alias a='b'"));
    }

    #[cfg(unix)]
    #[test]
    fn file_permissions_preserved() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempdir().unwrap();
        let rc = d.path().join(".zshrc");
        fs::write(&rc, "x\n").unwrap();
        fs::set_permissions(&rc, fs::Permissions::from_mode(0o600)).unwrap();
        write_aliases(&[], &rc, U, "zsh", 5).unwrap();
        assert_eq!(
            fs::metadata(&rc).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn path_validation() {
        let d = tempdir().unwrap();
        let home = d.path().to_path_buf();
        let roots = vec![home.clone()];
        assert!(validate_path(home.join("a/b").to_str().unwrap(), &roots).is_ok());
        assert!(validate_path("relative/path", &roots).is_err());
        assert!(validate_path(&format!("{}/../etc/passwd", home.display()), &roots).is_err());
        assert!(validate_path("/etc/passwd", &roots).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn symlink_escape_is_blocked() {
        let d = tempdir().unwrap();
        let outside = tempdir().unwrap();
        let link = d.path().join("escape");
        std::os::unix::fs::symlink(outside.path(), &link).unwrap();
        let roots = vec![d.path().to_path_buf()];
        assert!(validate_path(link.join("file").to_str().unwrap(), &roots).is_err());
    }

    #[test]
    fn parses_unix_alias_output() {
        let out =
            "\x1b]1337;x\x07ll='ls -la'\nalias gs=\"git status\"\n-='cd -'\nbad name=x\nfoo=bar\n";
        let v = parse_alias_output(out, U, "zsh");
        let names: Vec<_> = v.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, vec!["ll", "gs", "foo"]);
        assert_eq!(v[0].command, "ls -la");
        assert_eq!(v[1].command, "git status");
        assert!(v[0].tags.contains(&"imported".to_string()));
        let ids: std::collections::HashSet<_> = v.iter().map(|a| a.id.clone()).collect();
        assert_eq!(ids.len(), v.len());
    }

    #[test]
    fn parses_values_containing_equals() {
        let v = parse_alias_output("e='FOO=1 make'\n", U, "bash");
        assert_eq!(v[0].command, "FOO=1 make");
    }

    #[test]
    fn parses_fish_and_windows() {
        let v = parse_alias_output("alias ll 'ls -la'\n", Platform::Linux, "fish");
        assert_eq!(
            (v[0].name.as_str(), v[0].command.as_str()),
            ("ll", "ls -la")
        );
        let p = parse_alias_output("ls    Get-ChildItem\n", Platform::Windows, "powershell");
        assert_eq!(p[0].command, "Get-ChildItem");
        let c = parse_alias_output("ls=dir $*\n", Platform::Windows, "cmd");
        assert_eq!(c[0].command, "dir $*");
    }

    #[test]
    fn round_trip_import_export_import() {
        let d = tempdir().unwrap();
        let rc = d.path().join(".zshrc");
        let aliases = vec![al("ll", "ls -la", true), al("q", "echo 'a b'", true)];
        write_aliases(&aliases, &rc, U, "zsh", 5).unwrap();
        // simulate `alias` output from the written file
        let text = fs::read_to_string(&rc).unwrap();
        let simulated: String = text
            .lines()
            .filter_map(|l| l.strip_prefix("alias "))
            .collect::<Vec<_>>()
            .join("\n");
        let back = parse_alias_output(&simulated, U, "zsh");
        assert_eq!(back.len(), 2);
        assert_eq!(back[0].command, "ls -la");
    }
}
