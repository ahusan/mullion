mod model;

#[cfg(windows)]
mod win32;

pub use model::{MonitorInfo, Range};

use mullion_module_api::lock_or_recover;
use std::sync::{Arc, Mutex};
use mullion_module_api::{Module, ModuleError};

pub struct DisplayControl {
    stats: Arc<Mutex<Vec<MonitorInfo>>>,
    #[cfg(windows)]
    poller: Option<win32::PollerHandle>,
    #[cfg(not(windows))]
    running: bool,
}

impl Default for DisplayControl {
    fn default() -> Self {
        Self {
            stats: Arc::new(Mutex::new(Vec::new())),
            #[cfg(windows)]
            poller: None,
            #[cfg(not(windows))]
            running: false,
        }
    }
}

impl DisplayControl {
    /// Latest known brightness/contrast for every physical monitor - a
    /// cheap mutex read, not a live DDC/CI query (see `win32`'s poller for
    /// why). Empty until the module's first poll completes.
    pub fn list_monitors(&self) -> Vec<MonitorInfo> {
        lock_or_recover(&self.stats).clone()
    }

    #[cfg(windows)]
    pub fn set_brightness(&self, id: usize, value: u32) {
        if let Some(poller) = &self.poller {
            poller.set_brightness(id, value);
        }
    }

    #[cfg(not(windows))]
    pub fn set_brightness(&self, _id: usize, _value: u32) {}

    #[cfg(windows)]
    pub fn set_contrast(&self, id: usize, value: u32) {
        if let Some(poller) = &self.poller {
            poller.set_contrast(id, value);
        }
    }

    #[cfg(not(windows))]
    pub fn set_contrast(&self, _id: usize, _value: u32) {}
}

impl Module for DisplayControl {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn name(&self) -> &'static str {
        "display_control"
    }

    #[cfg(windows)]
    fn init(&mut self) -> Result<(), ModuleError> {
        if self.poller.is_some() {
            return Ok(());
        }
        self.poller = Some(win32::spawn(self.stats.clone())?);
        #[cfg(debug_assertions)]
        {
            let monitors = self.list_monitors();
            eprintln!("display_control: {} physical monitor(s)", monitors.len());
            for m in &monitors {
                eprintln!(
                    "  - {} (brightness {:?}, contrast {:?})",
                    m.name, m.brightness, m.contrast
                );
            }
        }
        Ok(())
    }

    #[cfg(not(windows))]
    fn init(&mut self) -> Result<(), ModuleError> {
        self.running = true;
        Ok(())
    }

    #[cfg(windows)]
    fn shutdown(&mut self) {
        if let Some(poller) = self.poller.take() {
            poller.stop();
        }
        *lock_or_recover(&self.stats) = Vec::new();
    }

    #[cfg(not(windows))]
    fn shutdown(&mut self) {
        self.running = false;
    }

    #[cfg(windows)]
    fn is_running(&self) -> bool {
        self.poller.is_some()
    }

    #[cfg(not(windows))]
    fn is_running(&self) -> bool {
        self.running
    }
}
