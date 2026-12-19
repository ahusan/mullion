mod settings;
pub use settings::Settings;
mod stats;

#[cfg(windows)]
mod poller;

#[cfg(windows)]
pub use poller::{DistroStats, VmInfo};
pub use stats::{parse_wsl_list, DistroInfo};
#[cfg(windows)]
use stats::record_cpu_history;

#[cfg(windows)]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(windows)]
use std::sync::{Arc, Mutex};
#[cfg(windows)]
use std::time::Duration;
use mullion_module_api::{Module, ModuleError};

pub struct WslMonitor {
    #[cfg_attr(not(windows), allow(dead_code))]
    settings: Settings,
    #[cfg(windows)]
    stats: Arc<Mutex<Vec<poller::DistroStats>>>,
    #[cfg(windows)]
    vm: Arc<Mutex<poller::VmInfo>>,
    /// A "Free cache" run is under way.
    #[cfg(windows)]
    freeing: Arc<AtomicBool>,
    #[cfg(windows)]
    poller: Option<poller::PollerHandle>,
    #[cfg(not(windows))]
    running: bool,
}

impl WslMonitor {
    pub fn new(settings: Settings) -> Self {
        Self {
            settings,
            #[cfg(windows)]
            stats: Arc::new(Mutex::new(Vec::new())),
            #[cfg(windows)]
            vm: Arc::new(Mutex::new(poller::VmInfo::default())),
            #[cfg(windows)]
            freeing: Arc::new(AtomicBool::new(false)),
            #[cfg(windows)]
            poller: None,
            #[cfg(not(windows))]
            running: false,
        }
    }
}

impl Default for WslMonitor {
    fn default() -> Self {
        Self::new(Settings::default())
    }
}

impl WslMonitor {
    /// Latest per-distro snapshot, for a future WSL panel UI. Empty until
    /// the module has been running long enough for its first poll, or if no
    /// distros are currently running.
    #[cfg(windows)]
    pub fn current(&self) -> Vec<poller::DistroStats> {
        mullion_module_api::lock_or_recover(&self.stats).clone()
    }

    #[cfg(windows)]
    pub fn vm(&self) -> VmInfo {
        mullion_module_api::lock_or_recover(&self.vm).clone()
    }

    #[cfg(windows)]
    pub fn freeing(&self) -> bool {
        self.freeing.load(Ordering::Relaxed)
    }

    /// Frees the VM's file cache in the background (a couple of seconds);
    /// `freeing` is true until it's done. Does nothing with no distro
    /// running, or while a run is already under way.
    #[cfg(windows)]
    pub fn free_cache(&self) {
        let Some(distro) = self.current().into_iter().next().map(|d| d.name) else { return };
        if self.freeing.swap(true, Ordering::Relaxed) {
            return;
        }
        let freeing = self.freeing.clone();
        std::thread::spawn(move || {
            poller::drop_caches(&distro);
            freeing.store(false, Ordering::Relaxed);
        });
    }

    /// Opens `.wslconfig` in Notepad, which offers to create it if missing.
    #[cfg(windows)]
    pub fn open_wslconfig(&self) {
        if let Some(path) = poller::wslconfig_path() {
            let _ = std::process::Command::new("notepad.exe").arg(path).spawn();
        }
    }
}

impl Module for WslMonitor {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn name(&self) -> &'static str {
        "wsl_monitor"
    }

    /// Opt-in only - defaults to disabled in `config.toml` (see
    /// `mullion_core::settings`). This must only ever be called after the
    /// user explicitly enables the module; it never polls on its own.
    #[cfg(windows)]
    fn init(&mut self) -> Result<(), ModuleError> {
        if self.poller.is_some() {
            return Ok(());
        }
        self.poller = Some(poller::spawn(
            self.stats.clone(),
            self.vm.clone(),
            Duration::from_secs(self.settings.poll_interval_secs),
        ));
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
        mullion_module_api::lock_or_recover(&self.stats).clear();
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
