use vorssaint_module_api::{Module, ModuleError};

/// Opt-in only — defaults to disabled in `config.toml` (see `vorssaint_core::settings`).
/// `init()` must only ever be called after the user explicitly enables this module;
/// it should never spawn WSL shell calls or polling on its own.
#[derive(Default)]
pub struct WslMonitor {
    running: bool,
}

impl Module for WslMonitor {
    fn name(&self) -> &'static str {
        "wsl_monitor"
    }

    fn init(&mut self) -> Result<(), ModuleError> {
        // TODO(build order step 8): `wsl --list --verbose` discovery + per-distro
        // /proc/stat, /proc/meminfo polling (2-5s interval), cross-referenced against
        // sys_monitor's PDH-based Vmmem figure.
        self.running = true;
        Ok(())
    }

    fn shutdown(&mut self) {
        self.running = false;
    }

    fn is_running(&self) -> bool {
        self.running
    }
}
