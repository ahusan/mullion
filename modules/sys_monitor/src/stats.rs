#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SystemStats {
    pub cpu_percent: f32,
    pub ram_used_bytes: u64,
    pub ram_total_bytes: u64,
    pub ram_percent: f32,
    pub gpu: GpuStats,
    pub network: NetworkStats,
    pub disk: DiskStats,
}

/// GPU utilization + temperature via NVML - NVIDIA-only, since neither has
/// a vendor-neutral public Windows API (AMD's equivalent is ADL, a separate
/// SDK with no polished Rust binding). `available` is false on a
/// non-NVIDIA machine, an NVIDIA machine with a very old driver, or any
/// other NVML init failure - never a startup error for the module.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct GpuStats {
    pub available: bool,
    pub percent: f32,
    pub temp_c: f32,
}

/// Combined throughput across every network adapter PDH reports - there's
/// no built-in "_Total" instance for `Network Interface` the way there is
/// for `PhysicalDisk`, so this is a sum over whatever adapters were present
/// when the module started (see `pdh::PdhQuery::add_wildcard`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct NetworkStats {
    pub down_bytes_per_sec: f64,
    pub up_bytes_per_sec: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DiskStats {
    pub used_bytes: u64,
    pub total_bytes: u64,
    pub read_bytes_per_sec: f64,
    pub write_bytes_per_sec: f64,
}

// Only called from windows-gated pollers - genuinely unused elsewhere.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn clamp_percent(value: f64) -> f32 {
    value.clamp(0.0, 100.0) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_out_of_range_percentages() {
        assert_eq!(clamp_percent(-5.0), 0.0);
        assert_eq!(clamp_percent(150.0), 100.0);
        assert_eq!(clamp_percent(42.5), 42.5);
    }
}
