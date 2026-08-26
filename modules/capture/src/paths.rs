// Only called from win32.rs, which is cfg(windows)-gated - genuinely unused
// elsewhere outside this module's own tests.
#![cfg_attr(not(windows), allow(dead_code))]

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// `<base_dir>/vorssaint-capture-<unix-seconds>.png`. Takes an explicit
/// timestamp (rather than reading the clock itself) so it's testable.
pub fn capture_file_path(base_dir: &Path, timestamp: SystemTime) -> PathBuf {
    let seconds = timestamp
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    base_dir.join(format!("vorssaint-capture-{seconds}.png"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn builds_expected_filename() {
        let path = capture_file_path(
            Path::new("/captures"),
            UNIX_EPOCH + Duration::from_secs(1_700_000_000),
        );
        assert_eq!(
            path,
            Path::new("/captures/vorssaint-capture-1700000000.png")
        );
    }

    #[test]
    fn different_timestamps_produce_different_paths() {
        let a = capture_file_path(Path::new("/captures"), UNIX_EPOCH + Duration::from_secs(1));
        let b = capture_file_path(Path::new("/captures"), UNIX_EPOCH + Duration::from_secs(2));
        assert_ne!(a, b);
    }

    #[test]
    fn respects_base_dir() {
        let path = capture_file_path(Path::new("/somewhere/else"), UNIX_EPOCH);
        assert!(path.starts_with("/somewhere/else"));
    }
}
