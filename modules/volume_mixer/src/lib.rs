mod model;

#[cfg(windows)]
mod com;
#[cfg(windows)]
mod friendly_name;

pub use model::{AudioSession, MixerSnapshot};

use vorssaint_module_api::{Module, ModuleError};

#[derive(Default)]
pub struct VolumeMixer {
    running: bool,
}

impl VolumeMixer {
    /// Current playback sessions (one per app producing sound), for a future
    /// mixer panel UI. Queries Core Audio fresh each call — cheap enough for
    /// human-interaction timescales and avoids caching COM interfaces across
    /// calls.
    #[cfg(windows)]
    pub fn list_sessions(&self) -> Result<Vec<AudioSession>, ModuleError> {
        com::list_sessions()
    }

    #[cfg(not(windows))]
    pub fn list_sessions(&self) -> Result<Vec<AudioSession>, ModuleError> {
        Err(ModuleError("volume_mixer is Windows-only".to_string()))
    }

    #[cfg(windows)]
    pub fn set_volume(&self, pid: u32, level: f32) -> Result<(), ModuleError> {
        com::set_volume(pid, level)
    }

    #[cfg(not(windows))]
    pub fn set_volume(&self, _pid: u32, _level: f32) -> Result<(), ModuleError> {
        Err(ModuleError("volume_mixer is Windows-only".to_string()))
    }

    #[cfg(windows)]
    pub fn set_muted(&self, pid: u32, muted: bool) -> Result<(), ModuleError> {
        com::set_muted(pid, muted)
    }

    #[cfg(not(windows))]
    pub fn set_muted(&self, _pid: u32, _muted: bool) -> Result<(), ModuleError> {
        Err(ModuleError("volume_mixer is Windows-only".to_string()))
    }

    /// Master volume plus every session in one call, for the mixer panel's
    /// poll loop - see `MixerSnapshot`.
    #[cfg(windows)]
    pub fn snapshot(&self) -> Result<MixerSnapshot, ModuleError> {
        com::snapshot()
    }

    #[cfg(not(windows))]
    pub fn snapshot(&self) -> Result<MixerSnapshot, ModuleError> {
        Err(ModuleError("volume_mixer is Windows-only".to_string()))
    }

    #[cfg(windows)]
    pub fn set_master_volume(&self, level: f32) -> Result<(), ModuleError> {
        com::set_master_volume(level)
    }

    #[cfg(not(windows))]
    pub fn set_master_volume(&self, _level: f32) -> Result<(), ModuleError> {
        Err(ModuleError("volume_mixer is Windows-only".to_string()))
    }

    #[cfg(windows)]
    pub fn set_master_muted(&self, muted: bool) -> Result<(), ModuleError> {
        com::set_master_muted(muted)
    }

    #[cfg(not(windows))]
    pub fn set_master_muted(&self, _muted: bool) -> Result<(), ModuleError> {
        Err(ModuleError("volume_mixer is Windows-only".to_string()))
    }
}

impl Module for VolumeMixer {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn name(&self) -> &'static str {
        "volume_mixer"
    }

    fn init(&mut self) -> Result<(), ModuleError> {
        // No persistent hook needed: sessions are queried on demand (see
        // list_sessions), so there's nothing to start beyond marking the
        // module available.
        #[cfg(all(windows, debug_assertions))]
        match self.list_sessions() {
            Ok(sessions) => {
                eprintln!("volume_mixer: {} active session(s)", sessions.len());
                for s in &sessions {
                    eprintln!(
                        "  - {} [{}] (pid {}), volume {:.2}, muted {}",
                        s.display_name, s.process_name, s.pid, s.volume, s.muted
                    );
                }
            }
            Err(e) => eprintln!("volume_mixer: failed to query sessions at startup: {e}"),
        }
        self.running = true;
        Ok(())
    }

    fn shutdown(&mut self) {
        self.running = false;
    }

    fn is_running(&self) -> bool {
        self.running
    }
}
