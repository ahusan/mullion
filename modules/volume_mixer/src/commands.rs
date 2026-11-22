//! Volume-change commands and the two pieces of pure logic that make a
//! slider feel right: coalescing a drag's burst of commands, and letting a
//! just-written value outrank a stale hardware read.
//!
//! Deliberately free of any Windows dependency so both can be unit-tested
//! from a plain dev shell - see `poller` for the COM thread that uses them.

use crate::model::MixerSnapshot;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// How long a locally-written value outranks anything a hardware read
/// reports for the same target. Deliberately longer than the poller's
/// interval, so at least one full poll cycle is suppressed after a write and
/// a slider can never be yanked backwards by an in-flight read.
pub const ECHO_WINDOW: Duration = Duration::from_millis(600);

/// What a command addresses: the endpoint itself, or one app's session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Target {
    Master,
    Session(u32),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Command {
    SetVolume(Target, f32),
    SetMuted(Target, bool),
    Stop,
}

/// Keeps only the newest command per (target, kind), preserving the order in
/// which each target was first seen so the result is deterministic.
///
/// A drag emits `changed` far faster than COM retires writes, so without
/// this the worker slowly replays every intermediate position after the user
/// has already let go.
pub fn coalesce(batch: Vec<Command>) -> Vec<Command> {
    let mut order: Vec<(Target, bool)> = Vec::new();
    let mut latest: HashMap<(Target, bool), Command> = HashMap::new();

    for command in batch {
        // `is_mute` splits the two kinds so a volume change and a mute
        // change to the same target don't cancel each other out.
        let key = match command {
            Command::SetVolume(target, _) => (target, false),
            Command::SetMuted(target, _) => (target, true),
            Command::Stop => continue,
        };
        if !latest.contains_key(&key) {
            order.push(key);
        }
        latest.insert(key, command);
    }

    order
        .into_iter()
        .filter_map(|key| latest.remove(&key))
        .collect()
}

/// Remembers what this app wrote recently, so a hardware read taken before
/// the write landed can't undo it in the UI.
#[derive(Default)]
pub struct EchoGuard {
    volume: HashMap<Target, (f32, Instant)>,
    muted: HashMap<Target, (bool, Instant)>,
}

impl EchoGuard {
    pub fn record(&mut self, command: Command, now: Instant) {
        match command {
            Command::SetVolume(target, level) => {
                self.volume.insert(target, (level, now));
            }
            Command::SetMuted(target, muted) => {
                self.muted.insert(target, (muted, now));
            }
            Command::Stop => {}
        }
    }

    pub fn prune(&mut self, now: Instant) {
        self.volume
            .retain(|_, (_, at)| now.duration_since(*at) < ECHO_WINDOW);
        self.muted
            .retain(|_, (_, at)| now.duration_since(*at) < ECHO_WINDOW);
    }

    /// Overwrites `snapshot` with any value written locally inside the echo
    /// window. Targets that have since disappeared are simply skipped.
    pub fn apply(&self, snapshot: &mut MixerSnapshot, now: Instant) {
        let fresh = |at: &Instant| now.duration_since(*at) < ECHO_WINDOW;

        if let Some((level, at)) = self.volume.get(&Target::Master) {
            if fresh(at) {
                snapshot.master_volume = *level;
            }
        }
        if let Some((muted, at)) = self.muted.get(&Target::Master) {
            if fresh(at) {
                snapshot.master_muted = *muted;
            }
        }
        for session in snapshot.sessions.iter_mut() {
            let target = Target::Session(session.pid);
            if let Some((level, at)) = self.volume.get(&target) {
                if fresh(at) {
                    session.volume = *level;
                }
            }
            if let Some((muted, at)) = self.muted.get(&target) {
                if fresh(at) {
                    session.muted = *muted;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::AudioSession;

    fn session(pid: u32, volume: f32, muted: bool) -> AudioSession {
        AudioSession::new(pid, format!("app{pid}.exe"), None, volume, muted, None)
    }

    #[test]
    fn coalesce_keeps_only_the_last_value_per_target() {
        let out = coalesce(vec![
            Command::SetVolume(Target::Session(1), 0.1),
            Command::SetVolume(Target::Session(1), 0.5),
            Command::SetVolume(Target::Session(1), 0.9),
        ]);
        assert_eq!(out, vec![Command::SetVolume(Target::Session(1), 0.9)]);
    }

    #[test]
    fn coalesce_keeps_volume_and_mute_separately() {
        let out = coalesce(vec![
            Command::SetVolume(Target::Session(1), 0.4),
            Command::SetMuted(Target::Session(1), true),
        ]);
        assert_eq!(
            out,
            vec![
                Command::SetVolume(Target::Session(1), 0.4),
                Command::SetMuted(Target::Session(1), true),
            ]
        );
    }

    #[test]
    fn coalesce_keeps_distinct_targets_in_first_seen_order() {
        let out = coalesce(vec![
            Command::SetVolume(Target::Session(2), 0.1),
            Command::SetVolume(Target::Master, 0.2),
            Command::SetVolume(Target::Session(2), 0.3),
        ]);
        assert_eq!(
            out,
            vec![
                Command::SetVolume(Target::Session(2), 0.3),
                Command::SetVolume(Target::Master, 0.2),
            ]
        );
    }

    #[test]
    fn coalesce_drops_stop_commands() {
        // `Stop` is handled before coalescing; it must not survive into the
        // applied batch and be hit by the `unreachable!`.
        assert!(coalesce(vec![Command::Stop]).is_empty());
    }

    /// The regression this whole module exists for: a poll that reports a
    /// stale value must not move a slider the user just set.
    #[test]
    fn a_recent_local_write_outranks_a_stale_read() {
        let now = Instant::now();
        let mut echo = EchoGuard::default();
        echo.record(Command::SetVolume(Target::Session(7), 0.85), now);

        let mut snapshot = MixerSnapshot {
            master_volume: 0.5,
            master_muted: false,
            sessions: vec![session(7, 0.20, false)],
            ..Default::default()
        };
        echo.apply(&mut snapshot, now);

        assert_eq!(snapshot.sessions[0].volume, 0.85);
    }

    #[test]
    fn hardware_wins_again_once_the_echo_window_passes() {
        let written_at = Instant::now();
        let mut echo = EchoGuard::default();
        echo.record(Command::SetVolume(Target::Session(7), 0.85), written_at);

        let later = written_at + ECHO_WINDOW + Duration::from_millis(1);
        let mut snapshot = MixerSnapshot {
            master_volume: 0.5,
            master_muted: false,
            sessions: vec![session(7, 0.20, false)],
            ..Default::default()
        };
        echo.apply(&mut snapshot, later);

        assert_eq!(
            snapshot.sessions[0].volume, 0.20,
            "a change made outside this app must be picked up once the window expires"
        );
    }

    #[test]
    fn suppression_covers_master_volume_and_mute() {
        let now = Instant::now();
        let mut echo = EchoGuard::default();
        echo.record(Command::SetVolume(Target::Master, 0.3), now);
        echo.record(Command::SetMuted(Target::Master, true), now);

        let mut snapshot = MixerSnapshot {
            master_volume: 0.9,
            master_muted: false,
            sessions: Vec::new(),
            ..Default::default()
        };
        echo.apply(&mut snapshot, now);

        assert_eq!(snapshot.master_volume, 0.3);
        assert!(snapshot.master_muted);
    }

    #[test]
    fn suppression_leaves_untouched_sessions_alone() {
        let now = Instant::now();
        let mut echo = EchoGuard::default();
        echo.record(Command::SetVolume(Target::Session(7), 0.85), now);

        let mut snapshot = MixerSnapshot {
            master_volume: 0.5,
            master_muted: false,
            sessions: vec![session(7, 0.2, false), session(8, 0.4, false)],
            ..Default::default()
        };
        echo.apply(&mut snapshot, now);

        assert_eq!(snapshot.sessions[1].volume, 0.4);
    }

    #[test]
    fn prune_drops_only_expired_entries() {
        let old = Instant::now();
        let mut echo = EchoGuard::default();
        echo.record(Command::SetVolume(Target::Session(1), 0.5), old);

        let later = old + ECHO_WINDOW + Duration::from_millis(1);
        echo.record(Command::SetVolume(Target::Session(2), 0.6), later);
        echo.prune(later);

        assert!(!echo.volume.contains_key(&Target::Session(1)));
        assert!(echo.volume.contains_key(&Target::Session(2)));
    }
}
