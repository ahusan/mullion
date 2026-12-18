//! "Keep awake": stops Windows sleeping, turning the screen off or starting
//! the screen saver, for a while or until turned off. Lasts only as long as
//! Mullion runs, so a forgotten session can't outlive a restart.

use std::time::{Duration, Instant};

/// The tray menu's choices after "Off", in order: label and length, `None`
/// meaning until turned off.
pub const CHOICES: &[(&str, Option<Duration>)] = &[
    ("30 minutes", Some(Duration::from_secs(30 * 60))),
    ("1 hour", Some(Duration::from_secs(60 * 60))),
    ("2 hours", Some(Duration::from_secs(2 * 60 * 60))),
    ("Until I turn it off", None),
];

#[derive(Debug, Default, Clone, Copy, PartialEq)]
enum State {
    #[default]
    Off,
    Until(Instant),
    Indefinitely,
}

#[derive(Debug, Default)]
pub struct KeepAwake {
    state: State,
}

impl KeepAwake {
    /// Starts, or restarts, a session of `length` (`None`: until stopped).
    pub fn start(&mut self, length: Option<Duration>, now: Instant) {
        self.state = match length {
            Some(length) => State::Until(now + length),
            None => State::Indefinitely,
        };
        apply(true);
    }

    pub fn stop(&mut self) {
        if self.state != State::Off {
            self.state = State::Off;
            apply(false);
        }
    }

    /// Ends a timed session whose time is up; true when it just ended.
    pub fn expire(&mut self, now: Instant) -> bool {
        if matches!(self.state, State::Until(end) if now >= end) {
            self.stop();
            return true;
        }
        false
    }

    /// "42 min left", "1 h 5 min left", "on" (until turned off), or `None`
    /// when off. Minutes round up, so the last minute reads "1 min left".
    pub fn status(&self, now: Instant) -> Option<String> {
        match self.state {
            State::Off => None,
            State::Indefinitely => Some("on".into()),
            State::Until(end) => {
                let minutes = end.saturating_duration_since(now).as_secs().div_ceil(60);
                Some(match (minutes / 60, minutes % 60) {
                    (0, m) => format!("{m} min left"),
                    (h, 0) => format!("{h} h left"),
                    (h, m) => format!("{h} h {m} min left"),
                })
            }
        }
    }
}

/// Tells Windows the system and display are in use. The state belongs to
/// the calling thread, so this runs on the UI thread, which lives as long
/// as the app; `ES_CONTINUOUS` alone hands control back to the idle timers.
#[cfg(windows)]
fn apply(on: bool) {
    use windows::Win32::System::Power::{
        SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
    };
    let flags = if on {
        ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED
    } else {
        ES_CONTINUOUS
    };
    unsafe { SetThreadExecutionState(flags) };
}

#[cfg(not(windows))]
fn apply(_on: bool) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_timed_session_counts_down_and_ends() {
        let start = Instant::now();
        let mut awake = KeepAwake::default();
        assert_eq!(awake.status(start), None);

        awake.start(Some(Duration::from_secs(90 * 60)), start);
        assert_eq!(awake.status(start).as_deref(), Some("1 h 30 min left"));
        let later = start + Duration::from_secs(89 * 60 + 30);
        assert_eq!(awake.status(later).as_deref(), Some("1 min left"));
        assert!(!awake.expire(later));

        let done = start + Duration::from_secs(90 * 60);
        assert!(awake.expire(done), "ends when the time is up");
        assert_eq!(awake.status(done), None);
        assert!(!awake.expire(done), "and only once");
    }

    #[test]
    fn until_turned_off_never_expires() {
        let start = Instant::now();
        let mut awake = KeepAwake::default();
        awake.start(None, start);
        assert!(!awake.expire(start + Duration::from_secs(48 * 3600)));
        assert_eq!(awake.status(start).as_deref(), Some("on"));
        awake.stop();
        assert_eq!(awake.status(start), None);
    }
}
