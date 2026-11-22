use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub modules: ModuleToggles,
    /// Process names (e.g. "spotify.exe") hidden from the volume mixer
    /// panel via its "hide this app" action - kept, not removed, so a
    /// relaunched app stays hidden.
    pub hidden_volume_apps: Vec<String>,
    /// Stat keys (see `main.rs`'s `TRAY_READOUTS`) shown in the tray icon's
    /// hover tooltip, in the order the user enabled them.
    pub tray_readouts: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            modules: ModuleToggles::default(),
            hidden_volume_apps: Vec::new(),
            tray_readouts: vec!["cpu".to_string(), "ram".to_string()],
        }
    }
}

impl Settings {
    pub fn is_volume_app_hidden(&self, process_name: &str) -> bool {
        self.hidden_volume_apps.iter().any(|p| p == process_name)
    }

    pub fn set_volume_app_hidden(&mut self, process_name: &str, hidden: bool) {
        let already_hidden = self.is_volume_app_hidden(process_name);
        if hidden && !already_hidden {
            self.hidden_volume_apps.push(process_name.to_string());
        } else if !hidden && already_hidden {
            self.hidden_volume_apps.retain(|p| p != process_name);
        }
    }

    pub fn is_tray_readout_enabled(&self, key: &str) -> bool {
        self.tray_readouts.iter().any(|k| k == key)
    }

    pub fn set_tray_readout_enabled(&mut self, key: &str, enabled: bool) {
        let already_enabled = self.is_tray_readout_enabled(key);
        if enabled && !already_enabled {
            self.tray_readouts.push(key.to_string());
        } else if !enabled && already_enabled {
            self.tray_readouts.retain(|k| k != key);
        }
    }
}

/// Declares every module's toggle once: the field, its default, and the
/// `get`/`set` arms that the UI addresses it by. Keeping these together is
/// the point - they were previously three separate lists that had to be
/// edited in lockstep, and a module added to one but not the others would
/// compile cleanly and silently never start.
macro_rules! module_toggles {
    ($($field:ident = $default:expr),+ $(,)?) => {
        /// Per-module enable state, persisted to `config.toml`.
        #[derive(Debug, Clone, Serialize, Deserialize)]
        #[serde(default)]
        pub struct ModuleToggles {
            $(pub $field: bool),+
        }

        impl Default for ModuleToggles {
            fn default() -> Self {
                Self { $($field: $default),+ }
            }
        }

        impl ModuleToggles {
            /// Every module name, in registration order.
            pub const NAMES: &'static [&'static str] = &[$(stringify!($field)),+];

            pub fn get(&self, module_name: &str) -> bool {
                match module_name {
                    $(stringify!($field) => self.$field,)+
                    _ => false,
                }
            }

            pub fn set(&mut self, module_name: &str, enabled: bool) {
                match module_name {
                    $(stringify!($field) => self.$field = enabled,)+
                    _ => {}
                }
            }
        }
    };
}

// `wsl_monitor` is opt-in: it shells into every running distro on a timer
// and must never do that for someone who did not ask. `display_control` is
// opt-in because DDC/CI reliability varies wildly across monitors, docks
// and KVMs. Every other module is a reasonable default-on.
module_toggles! {
    volume_mixer = true,
    sys_monitor = true,
    window_snap = true,
    clipboard = true,
    switcher = true,
    capture = true,
    wsl_monitor = false,
    display_control = false,
}

/// The directory name used before the app was renamed to Mullion. Read once
/// at startup so an existing install keeps its settings - see `load`.
const LEGACY_DIR: &str = "vorssaint-win";

/// `%APPDATA%\mullion\config.toml`. The directory itself comes from
/// `module-api` so the config file and the log file can never disagree
/// about where this app keeps its state.
pub fn config_path() -> PathBuf {
    mullion_module_api::config_dir().join("config.toml")
}

/// Where this app's config lived before the rename. `None` once nothing is
/// there, so the migration below is a one-time event.
fn legacy_config_path() -> Option<PathBuf> {
    let path = config_path().parent()?.parent()?.join(LEGACY_DIR).join("config.toml");
    path.exists().then_some(path)
}

pub fn load() -> Settings {
    let path = config_path();
    if let Ok(contents) = std::fs::read_to_string(&path) {
        return toml::from_str(&contents).unwrap_or_default();
    }

    // Nothing at the current path. Adopt a pre-rename config if one is
    // there, so upgrading doesn't silently reset every module toggle and
    // hidden-app choice. The old file is left in place rather than moved:
    // if the user downgrades, it still works, and a stale copy costs
    // nothing once the new path exists.
    if let Some(legacy) = legacy_config_path() {
        if let Ok(contents) = std::fs::read_to_string(&legacy) {
            let settings: Settings = toml::from_str(&contents).unwrap_or_default();
            if let Err(e) = save(&settings) {
                mullion_module_api::diagnostics::log(&format!(
                    "settings: could not migrate from {}: {e}",
                    legacy.display()
                ));
            }
            return settings;
        }
    }

    Settings::default()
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
    fn names_covers_every_toggle_field() {
        // The macro is the single source of truth; this pins that NAMES and
        // the get/set arms cannot drift apart from each other.
        let toggles = ModuleToggles::default();
        for name in ModuleToggles::NAMES {
            // Round-tripping through set/get proves this name has real arms
            // in both, not just an entry in the list.
            let mut probe = toggles.clone();
            probe.set(name, true);
            assert!(probe.get(name), "set/get disagree for {name}");
            probe.set(name, false);
            assert!(!probe.get(name), "set/get disagree for {name}");
        }
        assert_eq!(ModuleToggles::NAMES.len(), 8);
    }

    #[test]
    fn unknown_module_names_are_inert() {
        let mut toggles = ModuleToggles::default();
        toggles.set("not_a_module", true);
        assert!(!toggles.get("not_a_module"));
    }

    #[test]
    fn defaults_match_opt_in_policy() {
        let toggles = ModuleToggles::default();
        assert!(toggles.volume_mixer);
        assert!(toggles.clipboard);
        assert!(!toggles.wsl_monitor, "wsl_monitor must default to disabled");
        assert!(
            !toggles.display_control,
            "display_control must default to disabled"
        );
    }

    #[test]
    fn round_trips_through_toml() {
        let mut settings = Settings::default();
        settings.modules.set("wsl_monitor", true);
        let serialized = toml::to_string_pretty(&settings).unwrap();
        let parsed: Settings = toml::from_str(&serialized).unwrap();
        assert!(parsed.modules.wsl_monitor);
    }

    #[test]
    fn hidden_volume_apps_toggle_idempotently() {
        let mut settings = Settings::default();
        assert!(!settings.is_volume_app_hidden("spotify.exe"));

        settings.set_volume_app_hidden("spotify.exe", true);
        assert!(settings.is_volume_app_hidden("spotify.exe"));
        settings.set_volume_app_hidden("spotify.exe", true);
        assert_eq!(settings.hidden_volume_apps.len(), 1, "must not duplicate");

        settings.set_volume_app_hidden("spotify.exe", false);
        assert!(!settings.is_volume_app_hidden("spotify.exe"));
    }

    #[test]
    fn tray_readouts_default_to_cpu_and_ram() {
        let settings = Settings::default();
        assert!(settings.is_tray_readout_enabled("cpu"));
        assert!(settings.is_tray_readout_enabled("ram"));
        assert!(!settings.is_tray_readout_enabled("gpu"));
    }

    #[test]
    fn tray_readouts_toggle_idempotently() {
        let mut settings = Settings::default();
        settings.set_tray_readout_enabled("gpu", true);
        assert!(settings.is_tray_readout_enabled("gpu"));
        settings.set_tray_readout_enabled("gpu", true);
        assert_eq!(
            settings.tray_readouts.iter().filter(|k| *k == "gpu").count(),
            1,
            "must not duplicate"
        );

        settings.set_tray_readout_enabled("cpu", false);
        assert!(!settings.is_tray_readout_enabled("cpu"));
    }
}
