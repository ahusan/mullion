use vorssaint_module_api::{Module, ModuleError};

#[derive(Default)]
pub struct Switcher {
    running: bool,
}

impl Module for Switcher {
    fn name(&self) -> &'static str {
        "switcher"
    }

    fn init(&mut self) -> Result<(), ModuleError> {
        // TODO(build order step 6): EnumWindows + DwmRegisterThumbnail + WinEventHook, built on window_snap's hotkey layer.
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
