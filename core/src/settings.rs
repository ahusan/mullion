use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub modules: ModuleToggles,
    pub volume_mixer: volume_mixer::Settings,
    pub clipboard: clipboard::Settings,
    pub capture: capture::Settings,
    pub sys_monitor: sys_monitor::Settings,
    pub wsl_monitor: wsl_monitor::Settings,
    pub hotkeys: crate::hotkey_bindings::HotkeyBindings,
    /// Stat keys (see `main.rs`'s `TRAY_READOUTS`) shown in the tray icon's
    /// hover tooltip, in the order the user enabled them.
    pub tray_readouts: Vec<String>,
    /// Stat keys (see `taskbar_readout::READOUTS`) shown as live numbers in
    /// their own tray icons, always visible next to the clock.
    pub taskbar_readouts: Vec<String>,
    pub appearance: Appearance,

    /// Pre-move location of `volume_mixer.hidden_apps`. Read on load,
    /// folded into the new section, and dropped on the next save - see
    /// `parse`. Never read anywhere else.
    #[serde(default, skip_serializing)]
    hidden_volume_apps: Vec<String>,
}

/// `[appearance]`: how the UI looks.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    /// An `accent::Accent` id: "windows", "copper", "blue", "mint" or "violet".
    pub accent: String,
}

impl Default for Appearance {
    fn default() -> Self {
        Self { accent: "windows".to_string() }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            modules: ModuleToggles::default(),
            volume_mixer: volume_mixer::Settings::default(),
            clipboard: clipboard::Settings::default(),
            capture: capture::Settings::default(),
            sys_monitor: sys_monitor::Settings::default(),
            wsl_monitor: wsl_monitor::Settings::default(),
            hotkeys: crate::hotkey_bindings::HotkeyBindings::default(),
            tray_readouts: vec!["cpu".to_string(), "ram".to_string()],
            taskbar_readouts: vec!["cpu".to_string(), "ram".to_string(), "gpu".to_string()],
            appearance: Appearance::default(),
            hidden_volume_apps: Vec::new(),
        }
    }
}

impl Settings {
    pub fn is_tray_readout_enabled(&self, key: &str) -> bool {
        self.tray_readouts.iter().any(|k| k == key)
    }

    pub fn set_tray_readout_enabled(&mut self, key: &str, enabled: bool) {
        toggle_key(&mut self.tray_readouts, key, enabled);
    }

    pub fn is_taskbar_readout_enabled(&self, key: &str) -> bool {
        self.taskbar_readouts.iter().any(|k| k == key)
    }

    pub fn set_taskbar_readout_enabled(&mut self, key: &str, enabled: bool) {
        toggle_key(&mut self.taskbar_readouts, key, enabled);
    }
}

/// Adds or removes `key`, keeping the order the user enabled them in and
/// never duplicating.
fn toggle_key(list: &mut Vec<String>, key: &str, enabled: bool) {
    let present = list.iter().any(|k| k == key);
    if enabled && !present {
        list.push(key.to_string());
    } else if !enabled && present {
        list.retain(|k| k != key);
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

/// Parses config text and folds any pre-move keys into their new homes.
///
/// `skip_serializing` on the legacy field means the next `save` writes the
/// new shape only, so this is a one-time event per install - but reading it
/// has to keep working for as long as an un-upgraded config might exist.
fn parse(contents: &str) -> Result<Settings, toml::de::Error> {
    let mut settings: Settings = toml::from_str(contents)?;
    if settings.volume_mixer.hidden_apps.is_empty() && !settings.hidden_volume_apps.is_empty() {
        settings.volume_mixer.hidden_apps = std::mem::take(&mut settings.hidden_volume_apps);
    }
    settings.hidden_volume_apps = Vec::new();
    Ok(settings)
}

/// Reads and parses one config file; `None` if it can't be read. A file
/// that doesn't parse yields defaults - but the next `save` would then write
/// those over the user's file, so it is copied to `config.toml.bad` first
/// and the error logged: a hand-edit typo costs a restart, not the config.
fn load_file(path: &Path) -> Option<Settings> {
    let contents = std::fs::read_to_string(path).ok()?;
    Some(parse(&contents).unwrap_or_else(|e| {
        let backup = path.with_extension("toml.bad");
        let copied = std::fs::copy(path, &backup);
        mullion_module_api::diagnostics::log(&format!(
            "settings: {} does not parse, using defaults (original {}): {e}",
            path.display(),
            match copied {
                Ok(_) => format!("kept at {}", backup.display()),
                Err(copy_error) => format!("could not be backed up: {copy_error}"),
            }
        ));
        Settings::default()
    }))
}

pub fn load() -> Settings {
    if let Some(settings) = load_file(&config_path()) {
        return settings;
    }

    // Nothing at the current path. Adopt a pre-rename config if one is
    // there, so upgrading doesn't silently reset every module toggle and
    // hidden-app choice. The old file is left in place rather than moved:
    // if the user downgrades, it still works, and a stale copy costs
    // nothing once the new path exists.
    if let Some(legacy) = legacy_config_path() {
        if let Some(settings) = load_file(&legacy) {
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
    fn appearance_defaults_to_windows_accent() {
        assert_eq!(parse("").unwrap().appearance.accent, "windows");
        assert_eq!(parse("[appearance]\naccent = \"mint\"\n").unwrap().appearance.accent, "mint");
    }

    /// The shape an installed config.toml has *before* this change, with
    /// hidden_volume_apps at the top level. Parsing it must not lose the
    /// list - under #[serde(default)] the naive move silently empties it.
    #[test]
    fn adopts_hidden_volume_apps_from_the_old_top_level_key() {
        let old = r#"
hidden_volume_apps = ["spotify.exe", "discord.exe"]
tray_readouts = ["cpu"]

[modules]
volume_mixer = true
sys_monitor = true
window_snap = true
clipboard = true
switcher = true
capture = true
wsl_monitor = false
display_control = false
"#;
        let settings = parse(old).unwrap();
        assert_eq!(
            settings.volume_mixer.hidden_apps,
            vec!["spotify.exe".to_string(), "discord.exe".to_string()],
            "the pre-move hidden-app list must survive"
        );
        assert_eq!(settings.tray_readouts, vec!["cpu".to_string()]);
    }

    #[test]
    fn the_new_shape_parses_without_the_legacy_key() {
        let new = r#"
tray_readouts = ["cpu"]

[volume_mixer]
hidden_apps = ["chrome.exe"]
"#;
        let settings = parse(new).unwrap();
        assert_eq!(settings.volume_mixer.hidden_apps, vec!["chrome.exe".to_string()]);
    }

    #[test]
    fn an_explicit_new_section_wins_over_the_legacy_key() {
        let both = r#"
hidden_volume_apps = ["old.exe"]

[volume_mixer]
hidden_apps = ["new.exe"]
"#;
        let settings = parse(both).unwrap();
        assert_eq!(
            settings.volume_mixer.hidden_apps,
            vec!["new.exe".to_string()],
            "a migrated config that is then edited must not be overwritten by its own leftover key"
        );
    }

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

    /// Everyone gets the taskbar numbers out of the box, including people
    /// upgrading with a config.toml written before the field existed.
    #[test]
    fn taskbar_readouts_default_on_even_for_older_configs() {
        for settings in [Settings::default(), parse("tray_readouts = [\"cpu\"]\n").unwrap()] {
            for key in ["cpu", "ram", "gpu"] {
                assert!(settings.is_taskbar_readout_enabled(key), "{key}");
            }
        }
        let mut settings = Settings::default();
        settings.set_taskbar_readout_enabled("ram", false);
        assert!(!settings.is_taskbar_readout_enabled("ram"));
    }

    /// `[hotkeys]` then `capture.screen = ".."` without quotes is the
    /// likeliest hand-edit: TOML reads the dotted key as a nested table.
    #[test]
    fn unquoted_dotted_hotkey_keys_still_bind() {
        let settings = parse("[hotkeys]\ncapture.screen = \"Ctrl+Shift+4\"\n").unwrap();
        assert_eq!(
            settings.hotkeys.get("capture.screen").unwrap().to_string(),
            "Ctrl+Shift+4"
        );
    }

    #[test]
    fn a_non_string_hotkey_costs_only_that_entry() {
        let settings = parse(
            "[modules]\nwsl_monitor = true\n\n[hotkeys]\n\"capture.screen\" = 4\n\"switcher.next\" = \"Ctrl+Shift+Tab\"\n",
        )
        .unwrap();
        assert!(settings.modules.wsl_monitor, "the rest of the file must survive");
        assert_eq!(settings.hotkeys.get("capture.screen").unwrap().to_string(), "Ctrl+Alt+Win+C");
        assert_eq!(settings.hotkeys.get("switcher.next").unwrap().to_string(), "Ctrl+Shift+Tab");
    }

    /// A file that does not parse falls back to defaults, and the next save
    /// would overwrite it - so the original must be kept beside it first.
    #[test]
    fn an_unparseable_file_is_backed_up_before_defaults_are_used() {
        let dir = std::env::temp_dir().join(format!("mullion-bad-config-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        let original = "[modules]\nwsl_monitor = true\n\n[sys_monitor]\npoll_interval_secs = 2.5\n";
        std::fs::write(&path, original).unwrap();

        let settings = load_file(&path).unwrap();

        assert!(!settings.modules.wsl_monitor, "defaults are used");
        assert_eq!(std::fs::read_to_string(dir.join("config.toml.bad")).unwrap(), original);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
