mod settings;
pub use settings::Settings;
mod paths;
mod folder;
pub use folder::Shot;
mod thumbs;

#[cfg(windows)]
mod win32;

use mullion_hotkeys::Binding;
use mullion_module_api::{Module, ModuleError};

#[cfg(windows)]
use std::path::PathBuf;
#[cfg(windows)]
use mullion_hotkeys::HotkeyManager;

pub struct Capture {
    #[cfg_attr(not(windows), allow(dead_code))]
    settings: Settings,
    #[cfg_attr(not(windows), allow(dead_code))]
    binding: Binding,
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
        .join("Mullion Captures")
}

impl Capture {
    pub fn new(settings: Settings, binding: Binding) -> Self {
        Self {
            settings,
            binding,
            #[cfg(windows)]
            handle: None,
            #[cfg(not(windows))]
            running: false,
        }
    }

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
        let output_dir = self
            .settings
            .output_dir
            .clone()
            .unwrap_or_else(default_output_dir);
        self.handle = Some(win32::spawn(&manager, output_dir, self.binding)?);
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

#[cfg(all(test, windows))]
mod hotkey_tests {
    use super::*;
    use mullion_hotkeys::{HotkeyManager, Modifiers};

    /// A chord another action (or app) already holds must cost only the
    /// hotkey: the module still starts, so "Capture now" keeps working.
    #[test]
    fn starts_even_when_its_chord_is_taken() {
        let chord = Binding::new(Modifiers { ctrl: true, alt: true, shift: true, win: true }, 0x7B);
        let manager = HotkeyManager::shared().unwrap();
        let _held = manager.register(chord.modifiers, chord.vkey, || {}).unwrap();

        let mut capture = Capture::new(Settings::default(), chord);
        assert!(capture.init().is_ok());
        assert!(capture.is_running());
        capture.shutdown();
    }
}
