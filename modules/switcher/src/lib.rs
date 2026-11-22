mod layout;
mod mru;

#[cfg(windows)]
mod win32;

use mullion_hotkeys::Binding;
use mullion_module_api::{Module, ModuleError};

#[cfg(windows)]
use mullion_hotkeys::HotkeyManager;

pub struct Switcher {
    #[cfg_attr(not(windows), allow(dead_code))]
    binding: Binding,
    #[cfg(windows)]
    handle: Option<win32::SwitcherHandle>,
    #[cfg(not(windows))]
    running: bool,
}

impl Switcher {
    pub fn new(binding: Binding) -> Self {
        Self {
            binding,
            #[cfg(windows)]
            handle: None,
            #[cfg(not(windows))]
            running: false,
        }
    }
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
        self.handle = Some(win32::spawn(&manager, self.binding)?);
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
