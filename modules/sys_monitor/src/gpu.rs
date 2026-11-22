use nvml_wrapper::enum_wrappers::device::TemperatureSensor;
use nvml_wrapper::Nvml;

/// GPU temperature (and utilization, as a fallback for PDH's GPU Engine
/// counters) via NVML. NVIDIA-only - there's no vendor-neutral public
/// Windows API for temperature, and AMD's equivalent (ADL) has no polished
/// Rust binding. Every method here is
/// best-effort: a missing/incompatible driver or a non-NVIDIA GPU just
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

    /// (utilization percent, temperature Celsius) for the first GPU.
    /// Multi-GPU systems only report the first device for now. Both values
    /// are whole-integer at the driver level (NVML itself reports no finer
    /// grain) - unlike RAM's `dwMemoryLoad`, there's no byte-level ratio to
    /// derive a more precise percentage from, so this is a hardware/driver
    /// ceiling rather than something to fix here.
    pub fn sample(&self) -> Option<(f32, f32)> {
        let device = self.nvml.device_by_index(0).ok()?;
        let percent = device.utilization_rates().ok()?.gpu as f32;
        let temp_c = device.temperature(TemperatureSensor::Gpu).ok()? as f32;
        Some((percent, temp_c))
    }
}
