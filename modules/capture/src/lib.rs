mod paths;

#[cfg(windows)]
mod win32;

use vorssaint_module_api::{Module, ModuleError};

#[cfg(windows)]
use std::path::PathBuf;
#[cfg(windows)]
use vorssaint_hotkeys::HotkeyManager;

#[derive(Default)]
pub struct Capture {
    #[cfg(windows)]
    handle: Option<win32::CaptureHandle>,
    #[cfg(not(windows))]
    running: bool,
}

#[cfg(windows)]
fn default_output_dir() -> PathBuf {
    std::env::var("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("Pictures")
        .join("Vorssaint Captures")
}

impl Capture {
    /// The capture panel's "Capture now" button.
    #[cfg(windows)]
    pub fn capture_now(&self) {
        if let Some(handle) = &self.handle {
            handle.trigger();
        }
    }

    #[cfg(not(windows))]
    pub fn capture_now(&self) {}

    /// Path of the most recent capture, for the panel to show/link to.
    #[cfg(windows)]
    pub fn last_path(&self) -> Option<PathBuf> {
        self.handle
            .as_ref()
            .and_then(win32::CaptureHandle::last_path)
    }

    #[cfg(not(windows))]
    pub fn last_path(&self) -> Option<std::path::PathBuf> {
        None
    }
}

impl Module for Capture {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn name(&self) -> &'static str {
        "capture"
    }

    #[cfg(windows)]
    fn init(&mut self) -> Result<(), ModuleError> {
        if self.handle.is_some() {
            return Ok(());
        }
        let manager = HotkeyManager::shared()?;
        self.handle = Some(win32::spawn(&manager, default_output_dir())?);
        Ok(())
    }

    #[cfg(not(windows))]
    fn init(&mut self) -> Result<(), ModuleError> {
        self.running = true;
        Ok(())
    }

    #[cfg(windows)]
    fn shutdown(&mut self) {
        self.handle = None;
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
