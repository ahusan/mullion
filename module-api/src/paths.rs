use std::path::PathBuf;

/// `%APPDATA%\mullion` on Windows - the one directory this app keeps state
/// in, shared by `config.toml` and `mullion.log`.
///
/// Falls back to `$XDG_CONFIG_HOME` / `~/.config` off-Windows purely so the
/// settings and diagnostics layers stay exercisable from a non-Windows dev
/// shell (`cargo test` under WSL).
pub fn config_dir() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        return PathBuf::from(appdata).join("mullion");
    }

    let base = std::env::var("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".to_string()))
                .join(".config")
        });
    base.join("mullion")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_dir_is_named_mullion() {
        assert_eq!(config_dir().file_name().unwrap(), "mullion");
    }

    #[test]
    fn config_dir_is_absolute_or_falls_back_to_relative() {
        // On Windows it is under %APPDATA%; on a dev host it is under
        // $XDG_CONFIG_HOME or ~/.config. Only the last-resort "." fallback
        // is relative, and that only happens with no HOME set at all.
        let dir = config_dir();
        assert!(dir.is_absolute() || dir.starts_with("."));
    }
}
