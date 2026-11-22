use serde::{Deserialize, Serialize};

/// `clipboard`'s own persisted settings. Lives here rather than in core's
/// global `Settings` so adding a knob touches one crate, not five files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// How many clips to keep, text and images together.
    pub capacity: usize,
}

impl Settings {
    /// `capacity`, except that 50 - the old default, which every saved
    /// config carries - now means the new default of 200.
    pub fn effective_capacity(&self) -> usize {
        if self.capacity == 50 {
            Settings::default().capacity
        } else {
            self.capacity
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self { capacity: 200 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_default_of_50_reads_as_200() {
        assert_eq!(Settings::default().capacity, 200);
        assert_eq!(Settings { capacity: 50 }.effective_capacity(), 200);
        assert_eq!(Settings { capacity: 120 }.effective_capacity(), 120);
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
