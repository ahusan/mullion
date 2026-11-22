use serde::{Deserialize, Serialize};

/// `wsl_monitor`'s own persisted settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Seconds between polls. One `wsl.exe` process per running distro per
    /// cycle, so this stays on the slow end of the 2-5s range the design
    /// notes call for.
    pub poll_interval_secs: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self { poll_interval_secs: 3 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_interval_matches_the_previous_constant() {
        assert_eq!(Settings::default().poll_interval_secs, 3);
    }

    #[test]
    fn a_missing_field_falls_back_to_the_default() {
        assert_eq!(toml::from_str::<Settings>("").unwrap(), Settings::default());
    }
}
