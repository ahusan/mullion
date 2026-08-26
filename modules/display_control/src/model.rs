/// One physical monitor's brightness/contrast state over DDC/CI.
/// `brightness`/`contrast` are `None` when the monitor didn't answer that
/// VCP query - common for docks, KVMs, and monitors with DDC/CI disabled
/// in their own on-screen menu, not a module error.
#[derive(Debug, Clone, PartialEq)]
pub struct MonitorInfo {
    pub id: usize,
    pub name: String,
    pub brightness: Option<Range>,
    pub contrast: Option<Range>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Range {
    pub min: u32,
    pub current: u32,
    pub max: u32,
}

impl Range {
    /// 0.0-1.0 for a slider - `min`/`max` aren't always 0/100 (monitors
    /// report their own raw VCP range), so this normalizes.
    pub fn fraction(&self) -> f32 {
        if self.max <= self.min {
            return 0.0;
        }
        (self.current.saturating_sub(self.min)) as f32 / (self.max - self.min) as f32
    }

    /// Maps a slider's 0.0-1.0 fraction back to a raw value in this
    /// monitor's actual min-max range.
    pub fn from_fraction(&self, fraction: f32) -> u32 {
        let fraction = fraction.clamp(0.0, 1.0);
        self.min + ((self.max - self.min) as f32 * fraction).round() as u32
    }
}

/// Physical monitor descriptions from DDC/CI are often blank or generic
/// ("Generic PnP Monitor") - this just guarantees something displayable.
// Only called from the windows-gated enumeration path.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn clean_description(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        "Monitor".to_string()
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fraction_normalizes_to_the_monitors_own_range() {
        let range = Range { min: 10, current: 55, max: 100 };
        assert!((range.fraction() - 0.5).abs() < 0.01);
    }

    #[test]
    fn fraction_is_zero_for_a_degenerate_range() {
        let range = Range { min: 50, current: 50, max: 50 };
        assert_eq!(range.fraction(), 0.0);
    }

    #[test]
    fn from_fraction_round_trips_through_fraction() {
        let range = Range { min: 0, current: 0, max: 100 };
        assert_eq!(range.from_fraction(0.75), 75);
        assert_eq!(range.from_fraction(0.0), 0);
        assert_eq!(range.from_fraction(1.0), 100);
    }

    #[test]
    fn from_fraction_clamps_out_of_range_input() {
        let range = Range { min: 0, current: 0, max: 100 };
        assert_eq!(range.from_fraction(-0.5), 0);
        assert_eq!(range.from_fraction(1.5), 100);
    }

    #[test]
    fn clean_description_falls_back_for_blank_input() {
        assert_eq!(clean_description("   "), "Monitor");
        assert_eq!(clean_description(""), "Monitor");
        assert_eq!(clean_description("  Dell U2723QE  "), "Dell U2723QE");
    }
}
