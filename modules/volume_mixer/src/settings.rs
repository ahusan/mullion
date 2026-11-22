use serde::{Deserialize, Serialize};

/// `volume_mixer`'s own persisted settings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Process names (e.g. "spotify.exe") hidden from the mixer panel.
    /// Kept rather than removed when an app exits, so a relaunched app
    /// stays hidden.
    pub hidden_apps: Vec<String>,
}

impl Settings {
    pub fn is_hidden(&self, process_name: &str) -> bool {
        self.hidden_apps.iter().any(|p| p == process_name)
    }

    pub fn set_hidden(&mut self, process_name: &str, hidden: bool) {
        let already = self.is_hidden(process_name);
        if hidden && !already {
            self.hidden_apps.push(process_name.to_string());
        } else if !hidden && already {
            self.hidden_apps.retain(|p| p != process_name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hiding_is_idempotent() {
        let mut settings = Settings::default();
        assert!(!settings.is_hidden("spotify.exe"));

        settings.set_hidden("spotify.exe", true);
        settings.set_hidden("spotify.exe", true);
        assert_eq!(settings.hidden_apps.len(), 1, "must not duplicate");
        assert!(settings.is_hidden("spotify.exe"));

        settings.set_hidden("spotify.exe", false);
        assert!(!settings.is_hidden("spotify.exe"));
    }

    #[test]
    fn a_missing_field_falls_back_to_the_default() {
        assert_eq!(toml::from_str::<Settings>("").unwrap(), Settings::default());
    }
}
