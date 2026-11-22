use serde::{Deserialize, Serialize};

/// `clipboard`'s own persisted settings. Lives here rather than in core's
/// global `Settings` so adding a knob touches one crate, not five files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// How many clips to keep. Bounded because the history lives in memory
    /// and every entry is an unbounded-length `String`.
    pub capacity: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self { capacity: 50 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_capacity_matches_the_previous_constant() {
        assert_eq!(Settings::default().capacity, 50);
    }

    #[test]
    fn round_trips_through_toml() {
        let settings = Settings { capacity: 200 };
        let text = toml::to_string_pretty(&settings).unwrap();
        assert_eq!(toml::from_str::<Settings>(&text).unwrap(), settings);
    }

    #[test]
    fn a_missing_field_falls_back_to_the_default() {
        assert_eq!(toml::from_str::<Settings>("").unwrap(), Settings::default());
    }
}
