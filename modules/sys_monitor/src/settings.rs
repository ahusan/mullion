use serde::{Deserialize, Serialize};

/// `sys_monitor`'s own persisted settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Seconds between PDH samples. Faster than this buys little - the
    /// counters themselves are rate-averaged - and costs a wakeup.
    pub poll_interval_secs: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self { poll_interval_secs: 2 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_interval_matches_the_previous_constant() {
        assert_eq!(Settings::default().poll_interval_secs, 2);
    }

    #[test]
    fn a_missing_field_falls_back_to_the_default() {
        assert_eq!(toml::from_str::<Settings>("").unwrap(), Settings::default());
    }
}
