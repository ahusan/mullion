use vorssaint_module_api::{Module, ModuleError};

#[derive(Default)]
pub struct Capture {
    running: bool,
}

impl Module for Capture {
    fn name(&self) -> &'static str {
        "capture"
    }

    fn init(&mut self) -> Result<(), ModuleError> {
        // TODO(build order step 7): Windows.Graphics.Capture (WinRT).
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
