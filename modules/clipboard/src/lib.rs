use vorssaint_module_api::{Module, ModuleError};

#[derive(Default)]
pub struct Clipboard {
    running: bool,
}

impl Module for Clipboard {
    fn name(&self) -> &'static str {
        "clipboard"
    }

    fn init(&mut self) -> Result<(), ModuleError> {
        // TODO(build order step 2): WM_CLIPBOARDUPDATE listener + snippet store.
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
