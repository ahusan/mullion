mod settings;
pub use settings::Settings;
mod commands;
mod model;

#[cfg(windows)]
mod com;
#[cfg(windows)]
mod friendly_name;
#[cfg(windows)]
mod poller;

pub use commands::{Command, Target};
pub use model::{AudioSession, MixerSnapshot};

use mullion_module_api::lock_or_recover;
use std::sync::{Arc, Mutex};
use mullion_module_api::{Module, ModuleError};

/// Per-app and master volume control.
///
/// Every read here is a mutex read of a cached snapshot and every write is a
/// non-blocking post to the module's worker thread - no COM ever runs on the
/// caller's thread. See `poller` for why that matters.
pub struct VolumeMixer {
    state: Arc<Mutex<MixerSnapshot>>,
    #[cfg(windows)]
    poller: Option<poller::PollerHandle>,
    #[cfg(not(windows))]
    running: bool,
}

impl Default for VolumeMixer {
    fn default() -> Self {
        Self {
            state: Arc::new(Mutex::new(MixerSnapshot::default())),
            #[cfg(windows)]
            poller: None,
            #[cfg(not(windows))]
            running: false,
        }
    }
}

impl VolumeMixer {
    /// Master volume plus every active session, as of the worker's last
    /// poll. A cheap clone of cached state, safe to call from the UI thread
    /// on every frame - not a live Core Audio query.
    pub fn snapshot(&self) -> MixerSnapshot {
        lock_or_recover(&self.state).clone()
    }

    /// Current playback sessions, one per app producing sound.
    pub fn list_sessions(&self) -> Vec<AudioSession> {
        lock_or_recover(&self.state).sessions.clone()
    }

    pub fn set_volume(&self, pid: u32, level: f32) {
        self.send(Command::SetVolume(
            Target::Session(pid),
            model::clamp_volume(level),
        ));
    }

    pub fn set_muted(&self, pid: u32, muted: bool) {
        self.send(Command::SetMuted(Target::Session(pid), muted));
    }

    pub fn set_master_volume(&self, level: f32) {
        self.send(Command::SetVolume(
            Target::Master,
            model::clamp_volume(level),
        ));
    }

    pub fn set_master_muted(&self, muted: bool) {
        self.send(Command::SetMuted(Target::Master, muted));
    }

    #[cfg(windows)]
    fn send(&self, command: Command) {
        if let Some(poller) = &self.poller {
            poller.send(command);
        }
    }

    #[cfg(not(windows))]
    fn send(&self, _command: Command) {}
}

impl Module for VolumeMixer {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn name(&self) -> &'static str {
        "volume_mixer"
    }

    #[cfg(windows)]
    fn init(&mut self) -> Result<(), ModuleError> {
        if self.poller.is_some() {
            return Ok(());
        }
        self.poller = Some(poller::spawn(self.state.clone())?);
        #[cfg(debug_assertions)]
        {
            let sessions = self.list_sessions();
            eprintln!("volume_mixer: {} active session(s)", sessions.len());
            for s in &sessions {
                eprintln!(
                    "  - {} [{}] (pid {}), volume {:.2}, muted {}",
                    s.display_name, s.process_name, s.pid, s.volume, s.muted
                );
            }
        }
        Ok(())
    }

    #[cfg(not(windows))]
    fn init(&mut self) -> Result<(), ModuleError> {
        self.running = true;
        Ok(())
    }

    #[cfg(windows)]
    fn shutdown(&mut self) {
        if let Some(poller) = self.poller.take() {
            poller.stop();
        }
        *lock_or_recover(&self.state) = MixerSnapshot::default();
    }

    #[cfg(not(windows))]
    fn shutdown(&mut self) {
        self.running = false;
    }

    #[cfg(windows)]
    fn is_running(&self) -> bool {
        self.poller.is_some()
    }

    #[cfg(not(windows))]
    fn is_running(&self) -> bool {
        self.running
    }
}
