use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub modules: ModuleToggles,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            modules: ModuleToggles::default(),
        }
    }
}

/// Per-module enable state, persisted to `config.toml`. `wsl_monitor` defaults to
/// `false` — it's opt-in only and must never poll in the background for a user
/// who hasn't explicitly turned it on. Every other module is a reasonable default-on.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ModuleToggles {
    pub volume_mixer: bool,
    pub sys_monitor: bool,
    pub window_snap: bool,
    pub clipboard: bool,
    pub switcher: bool,
    pub capture: bool,
    pub wsl_monitor: bool,
}

impl Default for ModuleToggles {
    fn default() -> Self {
        Self {
            volume_mixer: true,
            sys_monitor: true,
            window_snap: true,
            clipboard: true,
            switcher: true,
            capture: true,
            wsl_monitor: false,
        }
    }
}

impl ModuleToggles {
    pub fn get(&self, module_name: &str) -> bool {
        match module_name {
            "volume_mixer" => self.volume_mixer,
            "sys_monitor" => self.sys_monitor,
            "window_snap" => self.window_snap,
            "clipboard" => self.clipboard,
            "switcher" => self.switcher,
            "capture" => self.capture,
            "wsl_monitor" => self.wsl_monitor,
            _ => false,
        }
    }

    pub fn set(&mut self, module_name: &str, enabled: bool) {
        match module_name {
            "volume_mixer" => self.volume_mixer = enabled,
            "sys_monitor" => self.sys_monitor = enabled,
            "window_snap" => self.window_snap = enabled,
            "clipboard" => self.clipboard = enabled,
            "switcher" => self.switcher = enabled,
            "capture" => self.capture = enabled,
            "wsl_monitor" => self.wsl_monitor = enabled,
            _ => {}
        }
    }
}

/// `%APPDATA%\vorssaint-win\config.toml` on Windows. Falls back to
/// `$XDG_CONFIG_HOME` / `~/.config` off-Windows purely so the settings layer is
/// exercisable from a non-Windows dev shell (e.g. `cargo test` under WSL).
pub fn config_path() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        return PathBuf::from(appdata)
            .join("vorssaint-win")
            .join("config.toml");
    }

    let base = std::env::var("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".to_string())).join(".config")
        });
    base.join("vorssaint-win").join("config.toml")
}

pub fn load() -> Settings {
    let path = config_path();
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|contents| toml::from_str(&contents).ok())
        .unwrap_or_default()
}

pub fn save(settings: &Settings) -> std::io::Result<()> {
    let path = config_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let serialized = toml::to_string_pretty(settings)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    std::fs::write(path, serialized)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_opt_in_policy() {
        let toggles = ModuleToggles::default();
        assert!(toggles.volume_mixer);
        assert!(toggles.clipboard);
        assert!(!toggles.wsl_monitor, "wsl_monitor must default to disabled");
    }

    #[test]
    fn round_trips_through_toml() {
        let mut settings = Settings::default();
        settings.modules.set("wsl_monitor", true);
        let serialized = toml::to_string_pretty(&settings).unwrap();
        let parsed: Settings = toml::from_str(&serialized).unwrap();
        assert!(parsed.modules.wsl_monitor);
    }
}
