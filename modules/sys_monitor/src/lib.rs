mod history;
mod stats;

#[cfg(windows)]
mod gpu;
#[cfg(windows)]
mod pdh;
#[cfg(windows)]
mod poller;

pub use stats::{DiskStats, GpuStats, NetworkStats, SystemStats};

use std::sync::{Arc, Mutex};
use vorssaint_module_api::{Module, ModuleError};

pub struct SysMonitor {
    stats: Arc<Mutex<Option<SystemStats>>>,
    #[cfg(windows)]
    poller: Option<poller::PollerHandle>,
    #[cfg(not(windows))]
    running: bool,
}

impl Default for SysMonitor {
    fn default() -> Self {
        Self {
            stats: Arc::new(Mutex::new(None)),
            #[cfg(windows)]
            poller: None,
            #[cfg(not(windows))]
            running: false,
        }
    }
}

impl SysMonitor {
    /// Latest CPU/RAM/GPU snapshot, for a future tray display. `None` until
    /// the module has been running long enough for its first sample.
    pub fn current(&self) -> Option<SystemStats> {
        *self.stats.lock().unwrap()
    }
}

impl Module for SysMonitor {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn name(&self) -> &'static str {
        "sys_monitor"
    }

    #[cfg(windows)]
    fn init(&mut self) -> Result<(), ModuleError> {
        if self.poller.is_some() {
            return Ok(());
        }
        self.poller = Some(poller::spawn(self.stats.clone())?);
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
        *self.stats.lock().unwrap() = None;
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
