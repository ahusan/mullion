mod zones;

#[cfg(windows)]
mod win32;

use vorssaint_module_api::{Module, ModuleError};

#[cfg(windows)]
use vorssaint_hotkeys::{HotkeyHandle, HotkeyManager};

#[derive(Default)]
pub struct WindowSnap {
    #[cfg(windows)]
    handles: Vec<HotkeyHandle>,
    #[cfg(not(windows))]
    running: bool,
}

impl Module for WindowSnap {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn name(&self) -> &'static str {
        "window_snap"
    }

    #[cfg(windows)]
    fn init(&mut self) -> Result<(), ModuleError> {
        if !self.handles.is_empty() {
            return Ok(());
        }
        let manager = HotkeyManager::shared()?;
        self.handles = win32::register_all(&manager)?;
        Ok(())
    }

    #[cfg(not(windows))]
    fn init(&mut self) -> Result<(), ModuleError> {
        self.running = true;
        Ok(())
    }

    #[cfg(windows)]
    fn shutdown(&mut self) {
        // Dropping each handle unregisters its hotkey.
        self.handles.clear();
    }

    #[cfg(not(windows))]
    fn shutdown(&mut self) {
        self.running = false;
    }

    #[cfg(windows)]
    fn is_running(&self) -> bool {
        !self.handles.is_empty()
    }

    #[cfg(not(windows))]
    fn is_running(&self) -> bool {
        self.running
    }
}
