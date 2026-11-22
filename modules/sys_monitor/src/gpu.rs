use nvml_wrapper::enum_wrappers::device::TemperatureSensor;
use nvml_wrapper::Nvml;

/// GPU load, temperature and power via NVML, NVIDIA only. Power is the one
/// place it leads, being in watts; for load and temperature it is the
/// fallback where Windows' own sources (PDH GPU Engine counters,
/// `adapter_perf`) have nothing, e.g. before Windows 10 2004. Every method
/// here is best-effort: a missing/incompatible driver or a non-NVIDIA GPU just
/// means no GPU stats, never a module startup failure.
pub struct GpuSource {
    nvml: Nvml,
}

impl GpuSource {
    #[cfg_attr(not(debug_assertions), allow(unused_variables))]
    pub fn open() -> Option<Self> {
        match Nvml::init() {
            Ok(nvml) => Some(Self { nvml }),
            Err(e) => {
                #[cfg(debug_assertions)]
                eprintln!("sys_monitor: NVML unavailable, GPU stats disabled: {e}");
                None
            }
        }
    }

    /// (utilization percent, temperature Celsius, power watts) for the
    /// first GPU. Power is 0 where the card doesn't report it.
    /// Multi-GPU systems only report the first device for now. Both values
    /// are whole-integer at the driver level (NVML itself reports no finer
    /// grain) - unlike RAM's `dwMemoryLoad`, there's no byte-level ratio to
    /// derive a more precise percentage from, so this is a hardware/driver
    /// ceiling rather than something to fix here.
    pub fn sample(&self) -> Option<(f32, f32, f32)> {
        let device = self.nvml.device_by_index(0).ok()?;
        let percent = device.utilization_rates().ok()?.gpu as f32;
        let temp_c = device.temperature(TemperatureSensor::Gpu).ok()? as f32;
        let power_w = device.power_usage().map(|mw| mw as f32 / 1000.0).unwrap_or(0.0);
        Some((percent, temp_c, power_w))
    }
}
