use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// `capture`'s own persisted settings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Where to write captures. `None` means the built-in default,
    /// `%USERPROFILE%\Pictures\Mullion Captures` - stored as `None` rather
    /// than a resolved path so the config file does not hardcode a
    /// home directory that may not survive a move to another machine.
    pub output_dir: Option<PathBuf>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_no_override() {
        assert_eq!(Settings::default().output_dir, None);
    }

    #[test]
    fn round_trips_an_explicit_directory() {
        let settings = Settings {
            output_dir: Some(PathBuf::from("D:\\shots")),
        };
        let text = toml::to_string_pretty(&settings).unwrap();
        assert_eq!(toml::from_str::<Settings>(&text).unwrap(), settings);
    }

    #[test]
    fn a_missing_field_falls_back_to_the_default() {
        assert_eq!(toml::from_str::<Settings>("").unwrap(), Settings::default());
    }
}
