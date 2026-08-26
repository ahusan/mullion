use vorssaint_module_api::{Module, ModuleError};

#[derive(Default)]
pub struct WindowSnap {
    running: bool,
}

impl Module for WindowSnap {
    fn name(&self) -> &'static str {
        "window_snap"
    }

    fn init(&mut self) -> Result<(), ModuleError> {
        // TODO(build order step 5): SetWindowPos + EnumDisplayMonitors + shared hotkey layer.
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
