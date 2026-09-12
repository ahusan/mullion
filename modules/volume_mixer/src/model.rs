/// Master (system-wide) volume plus every active per-app session, fetched
/// together so the mixer panel's poll only needs one COM round-trip.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MixerSnapshot {
    pub master_volume: f32,
    pub master_muted: bool,
    pub sessions: Vec<AudioSession>,
}

/// One playback audio session, as shown in Windows' own volume mixer flyout.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioSession {
    pub pid: u32,
    /// Executable file name, e.g. "chrome.exe".
    pub process_name: String,
    /// The exe's own `FileDescription` ("Google Chrome") when it has one,
    /// otherwise `process_name` without the `.exe` suffix, for display.
    pub display_name: String,
    /// 0.0 (silent) to 1.0 (full volume).
    pub volume: f32,
    pub muted: bool,
}

impl AudioSession {
    pub fn new(
        pid: u32,
        process_name: String,
        friendly_name: Option<String>,
        volume: f32,
        muted: bool,
    ) -> Self {
        let display_name = friendly_name
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| display_name_from_process(&process_name));
        Self {
            pid,
            process_name,
            display_name,
            volume: clamp_volume(volume),
            muted,
        }
    }
}

pub fn display_name_from_process(process_name: &str) -> String {
    process_name
        .strip_suffix(".exe")
        .unwrap_or(process_name)
        .to_string()
}

pub fn clamp_volume(level: f32) -> f32 {
    level.clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_exe_suffix_for_display() {
        assert_eq!(display_name_from_process("chrome.exe"), "chrome");
        assert_eq!(display_name_from_process("spotify.exe"), "spotify");
    }

    #[test]
    fn leaves_names_without_exe_suffix_alone() {
        assert_eq!(display_name_from_process("firefox"), "firefox");
    }

    #[test]
    fn clamps_out_of_range_volume() {
        assert_eq!(clamp_volume(-0.5), 0.0);
        assert_eq!(clamp_volume(1.5), 1.0);
        assert_eq!(clamp_volume(0.42), 0.42);
    }

    #[test]
    fn new_session_derives_display_name_and_clamps_volume() {
        let session = AudioSession::new(1234, "discord.exe".to_string(), None, 1.4, false);
        assert_eq!(session.display_name, "discord");
        assert_eq!(session.volume, 1.0);
    }

    #[test]
    fn new_session_prefers_the_friendly_name_when_present() {
        let session = AudioSession::new(
            1234,
            "chrome.exe".to_string(),
            Some("Google Chrome".to_string()),
            0.5,
            false,
        );
        assert_eq!(session.display_name, "Google Chrome");
    }

    #[test]
    fn new_session_falls_back_to_process_name_for_a_blank_friendly_name() {
        let session = AudioSession::new(
            1234,
            "chrome.exe".to_string(),
            Some("   ".to_string()),
            0.5,
            false,
        );
        assert_eq!(session.display_name, "chrome");
    }
}
