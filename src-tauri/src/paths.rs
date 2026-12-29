use std::path::PathBuf;

/// Locations used by the app. The data folder deliberately matches the one the
/// Electron build used (`<appData>/AliasForge/data`) so existing users keep
/// their aliases and settings after upgrading.
#[derive(Clone, Debug)]
pub struct AppPaths {
    pub home: PathBuf,
    pub user_data: PathBuf,
}

impl AppPaths {
    pub fn detect() -> Self {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let base = dirs::config_dir().unwrap_or_else(|| home.join(".config"));
        Self {
            home,
            user_data: base.join("AliasForge"),
        }
    }
    pub fn data_dir(&self) -> PathBuf {
        self.user_data.join("data")
    }
    pub fn data_file(&self, name: &str) -> PathBuf {
        self.data_dir().join(name)
    }
    pub fn tray_config(&self) -> PathBuf {
        self.user_data.join("tray-config.json")
    }
    pub fn allowed_roots(&self) -> Vec<PathBuf> {
        vec![self.home.clone(), self.user_data.clone()]
    }
}
