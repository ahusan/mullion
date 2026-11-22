mod settings;
pub use settings::Settings;
mod history;
mod stats;

#[cfg(windows)]
mod adapter_perf;
#[cfg(windows)]
mod gpu;
#[cfg(windows)]
mod pdh;
#[cfg(windows)]
mod poller;

pub use history::{memory_pressure, MemoryPressure, SessionTotals};
pub use stats::{DiskStats, GpuStats, NetworkStats, SystemStats};

use mullion_module_api::lock_or_recover;
use std::collections::VecDeque;
#[cfg(windows)]
use std::time::Duration;
use std::sync::{Arc, Mutex};
use mullion_module_api::{Module, ModuleError};

/// Everything the poller thread updates each tick, behind one lock so a
/// reader always sees `current`/`history`/`totals` from the same tick
/// rather than three independently-updated pieces of state.
#[derive(Default)]
struct MonitorState {
    current: Option<SystemStats>,
    history: VecDeque<SystemStats>,
    totals: SessionTotals,
    adapter_kind: Option<&'static str>,
    /// Latest load per logical processor; not kept in history.
    cpu_threads: Vec<f32>,
}

pub struct SysMonitor {
    #[cfg_attr(not(windows), allow(dead_code))]
    settings: Settings,
    state: Arc<Mutex<MonitorState>>,
    #[cfg(windows)]
    poller: Option<poller::PollerHandle>,
    #[cfg(not(windows))]
    running: bool,
}

impl SysMonitor {
    pub fn new(settings: Settings) -> Self {
        Self {
            settings,
            state: Arc::new(Mutex::new(MonitorState::default())),
            #[cfg(windows)]
            poller: None,
            #[cfg(not(windows))]
            running: false,
        }
    }
}

impl Default for SysMonitor {
    fn default() -> Self {
        Self::new(Settings::default())
    }
}

impl SysMonitor {
    /// Latest CPU/RAM/GPU snapshot, for a future tray display. `None` until
    /// the module has been running long enough for its first sample.
    pub fn current(&self) -> Option<SystemStats> {
        lock_or_recover(&self.state).current
    }

    /// Up to `history::HISTORY_CAPACITY` past samples, oldest-first, for
    /// sparkline history. Empty until the module has enough ticks behind
    /// it to have pushed anything.
    pub fn history(&self) -> Vec<SystemStats> {
        lock_or_recover(&self.state).history.iter().copied().collect()
    }

    /// Load per logical processor (0-100) from the latest sample, in
    /// processor order. Empty until the first sample or where Windows has
    /// no per-processor counters.
    pub fn cpu_threads(&self) -> Vec<f32> {
        lock_or_recover(&self.state).cpu_threads.clone()
    }

    /// "Wi-Fi" or "Ethernet" for the connected adapter, once the poller
    /// has started; `None` if unknown.
    pub fn adapter_kind(&self) -> Option<&'static str> {
        lock_or_recover(&self.state).adapter_kind
    }

    /// Bytes transferred/read/written since the module started.
    pub fn session_totals(&self) -> SessionTotals {
        lock_or_recover(&self.state).totals
    }

    /// All three pieces of state under a single lock acquisition, so a
    /// dashboard refresh renders one poller tick rather than a mix of two -
    /// calling `current()` + `history()` + `session_totals()` separately
    /// takes and releases the lock three times, leaving room for the poller
    /// to tick in between. Callers that need only the latest sample (the
    /// tray tooltip) can keep using `current()`.
    pub fn snapshot(&self) -> (Option<SystemStats>, Vec<SystemStats>, SessionTotals) {
        let state = lock_or_recover(&self.state);
        (
            state.current,
            state.history.iter().copied().collect(),
            state.totals,
        )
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
        self.poller = Some(poller::spawn(
            self.state.clone(),
            Duration::from_secs(self.settings.poll_interval_secs),
        )?);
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
        *lock_or_recover(&self.state) = MonitorState::default();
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
