//! Short human-readable figures for the panel.

/// "3 d 7 h", "5 h 12 m" or "12 m": the two largest units, rounded down.
pub fn format_uptime(secs: u64) -> String {
    let (days, hours, minutes) = (secs / 86_400, secs / 3_600 % 24, secs / 60 % 60);
    if days > 0 {
        format!("{days} d {hours} h")
    } else if hours > 0 {
        format!("{hours} h {minutes} m")
    } else {
        format!("{minutes} m")
    }
}

/// "4.6 GHz"; empty when the clock is unknown (0).
pub fn format_ghz(mhz: f32) -> String {
    if mhz > 0.0 {
        format!("{:.1} GHz", mhz / 1000.0)
    } else {
        String::new()
    }
}

/// A transfer rate as the panel shows it: whole KB/s below 1 MiB/s, then
/// MB/s with one decimal (none from 100 up).
pub fn format_rate(bytes_per_sec: f64) -> (String, &'static str) {
    const MIB: f64 = 1024.0 * 1024.0;
    if bytes_per_sec < MIB {
        (format!("{:.0}", bytes_per_sec / 1024.0), "KB/s")
    } else if bytes_per_sec < 100.0 * MIB {
        (format!("{:.1}", bytes_per_sec / MIB), "MB/s")
    } else {
        (format!("{:.0}", bytes_per_sec / MIB), "MB/s")
    }
}

/// "1,234,567".
pub fn group_thousands(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uptime_shows_the_two_largest_units() {
        assert_eq!(format_uptime(3 * 86_400 + 7 * 3_600 + 59), "3 d 7 h");
        assert_eq!(format_uptime(5 * 3_600 + 12 * 60), "5 h 12 m");
        assert_eq!(format_uptime(12 * 60 + 5), "12 m");
        assert_eq!(format_uptime(30), "0 m");
    }

    #[test]
    fn rates_switch_from_kb_to_mb_at_one_mib() {
        assert_eq!(format_rate(0.0), ("0".to_string(), "KB/s"));
        assert_eq!(format_rate(310.0 * 1024.0), ("310".to_string(), "KB/s"));
        assert_eq!(format_rate(4.2 * 1024.0 * 1024.0), ("4.2".to_string(), "MB/s"));
        assert_eq!(format_rate(150.0 * 1024.0 * 1024.0), ("150".to_string(), "MB/s"));
    }

    #[test]
    fn thousands_are_grouped() {
        assert_eq!(group_thousands(999), "999");
        assert_eq!(group_thousands(1000), "1,000");
        assert_eq!(group_thousands(1_234_567), "1,234,567");
    }

    #[test]
    fn ghz_has_one_decimal_and_hides_unknown() {
        assert_eq!(format_ghz(4599.0), "4.6 GHz");
        assert_eq!(format_ghz(0.0), "");
    }
}
