mod layout;
mod mru;

#[cfg(windows)]
mod win32;

use vorssaint_module_api::{Module, ModuleError};

#[cfg(windows)]
use vorssaint_hotkeys::HotkeyManager;

#[derive(Default)]
pub struct Switcher {
    #[cfg(windows)]
    handle: Option<win32::SwitcherHandle>,
    #[cfg(not(windows))]
    running: bool,
}

impl Module for Switcher {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn name(&self) -> &'static str {
        "switcher"
    }

    #[cfg(windows)]
    fn init(&mut self) -> Result<(), ModuleError> {
        if self.handle.is_some() {
            return Ok(());
        }
        let manager = HotkeyManager::shared()?;
        self.handle = Some(win32::spawn(&manager)?);
        Ok(())
    }

    #[cfg(not(windows))]
    fn init(&mut self) -> Result<(), ModuleError> {
        self.running = true;
        Ok(())
    }

    #[cfg(windows)]
    fn shutdown(&mut self) {
        if let Some(handle) = self.handle.take() {
            handle.stop();
        }
    }

    #[cfg(not(windows))]
    fn shutdown(&mut self) {
        self.running = false;
    }

    #[cfg(windows)]
    fn is_running(&self) -> bool {
        self.handle.is_some()
    }

    #[cfg(not(windows))]
    fn is_running(&self) -> bool {
        self.running
    }
}
