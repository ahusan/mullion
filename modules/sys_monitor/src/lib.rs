use vorssaint_module_api::{Module, ModuleError};

#[derive(Default)]
pub struct SysMonitor {
    running: bool,
}

impl Module for SysMonitor {
    fn name(&self) -> &'static str {
        "sys_monitor"
    }

    fn init(&mut self) -> Result<(), ModuleError> {
        // TODO(build order step 4): PDH counters for CPU/RAM, NVAPI for GPU (fallback if unsupported).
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
