use vorssaint_module_api::{Module, ModuleError};

#[derive(Default)]
pub struct VolumeMixer {
    running: bool,
}

impl Module for VolumeMixer {
    fn name(&self) -> &'static str {
        "volume_mixer"
    }

    fn init(&mut self) -> Result<(), ModuleError> {
        // TODO(build order step 3): IAudioSessionManager2 / ISimpleAudioVolume per-app mixer.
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
