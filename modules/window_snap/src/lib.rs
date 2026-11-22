mod zones;

pub use zones::SnapZone;

#[cfg(windows)]
mod win32;

use mullion_hotkeys::Binding;
use mullion_module_api::{Module, ModuleError};

#[cfg(windows)]
use mullion_hotkeys::{HotkeyHandle, HotkeyManager};

pub struct WindowSnap {
    #[cfg_attr(not(windows), allow(dead_code))]
    bindings: [(Binding, SnapZone); 4],
    #[cfg(windows)]
    handles: Vec<HotkeyHandle>,
    #[cfg(not(windows))]
    running: bool,
}

impl WindowSnap {
    pub fn new(bindings: [(Binding, SnapZone); 4]) -> Self {
        Self {
            bindings,
            #[cfg(windows)]
            handles: Vec::new(),
            #[cfg(not(windows))]
            running: false,
        }
    }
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
        self.handles = win32::register_all(&manager, self.bindings)?;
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
