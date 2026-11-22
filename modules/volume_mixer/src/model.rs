/// Master (system-wide) volume plus every active per-app session, fetched
/// together so the mixer panel's poll only needs one COM round-trip.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MixerSnapshot {
    pub master_volume: f32,
    pub master_muted: bool,
    pub sessions: Vec<AudioSession>,
    /// The output device's friendly name ("Speakers (Realtek Audio)");
    /// empty if Windows didn't say.
    pub device_name: String,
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
    /// Full path to the executable, for its icon; `None` when the process
    /// can't be opened (protected or already gone).
    pub image_path: Option<String>,
}

impl AudioSession {
    pub fn new(
        pid: u32,
        process_name: String,
        friendly_name: Option<String>,
        volume: f32,
        muted: bool,
        image_path: Option<String>,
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
            image_path,
        }
    }
}

pub fn display_name_from_process(process_name: &str) -> String {
    process_name
        .strip_suffix(".exe")
        .unwrap_or(process_name)
        .to_string()
}

/// Folds sessions from the same executable into one row: Windows hands
/// Chrome or Discord several sessions, but the user wants one slider per app.
/// The row keeps the group's lowest pid as its key (stable across polls
/// whatever the enumeration order), the loudest volume (what is actually
/// heard), and is muted only if every session is. Writes to that pid go to
/// the whole group - see `Device::with_session_volume`.
pub fn group_by_process(sessions: Vec<AudioSession>) -> Vec<AudioSession> {
    let mut grouped: Vec<AudioSession> = Vec::new();
    for session in sessions {
        match grouped
            .iter_mut()
            .find(|g| g.process_name == session.process_name)
        {
            Some(group) => {
                group.pid = group.pid.min(session.pid);
                group.volume = group.volume.max(session.volume);
                group.muted &= session.muted;
                if group.image_path.is_none() {
                    group.image_path = session.image_path;
                }
            }
            None => grouped.push(session),
        }
    }
    grouped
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
        let session = AudioSession::new(1234, "discord.exe".to_string(), None, 1.4, false, None);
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
            None,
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
            None,
        );
        assert_eq!(session.display_name, "chrome");
    }

    fn session(pid: u32, name: &str, volume: f32, muted: bool) -> AudioSession {
        AudioSession::new(pid, name.to_string(), None, volume, muted, None)
    }

    #[test]
    fn groups_an_apps_sessions_into_one_row() {
        // Chrome and Discord open several sessions; one slider per app is
        // what the user means, keyed by the lowest pid so the row is stable
        // however Windows orders the enumeration.
        let grouped = group_by_process(vec![
            session(30, "chrome.exe", 0.5, true),
            session(10, "spotify.exe", 0.8, false),
            session(20, "chrome.exe", 0.7, true),
        ]);
        assert_eq!(grouped.len(), 2);
        let chrome = grouped.iter().find(|s| s.process_name == "chrome.exe").unwrap();
        assert_eq!(chrome.pid, 20);
        assert_eq!(chrome.volume, 0.7, "the loudest session is what the user hears");
        assert!(chrome.muted);
    }

    #[test]
    fn a_group_keeps_the_first_known_image_path() {
        // A protected session can hide its path; the app's icon should
        // still come from whichever session exposed one.
        let mut hidden = session(1, "chrome.exe", 0.5, false);
        hidden.image_path = None;
        let mut known = session(2, "chrome.exe", 0.5, false);
        known.image_path = Some("C:\\chrome.exe".into());
        let grouped = group_by_process(vec![hidden, known]);
        assert_eq!(grouped[0].image_path, Some("C:\\chrome.exe".into()));
    }

    #[test]
    fn a_group_is_muted_only_if_every_session_is() {
        let grouped = group_by_process(vec![
            session(1, "discord.exe", 1.0, true),
            session(2, "discord.exe", 1.0, false),
        ]);
        assert!(!grouped[0].muted);
    }
}
