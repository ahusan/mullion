#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SystemStats {
    pub cpu_percent: f32,
    pub ram_used_bytes: u64,
    pub ram_total_bytes: u64,
    pub ram_percent: f32,
    pub gpu: GpuStats,
}

/// NVAPI (and equivalent AMD/Intel) GPU stats are vendor-specific SDKs, not
/// part of `windows-rs` — deferred past v0.1 per the project plan. Every
/// build reports `Unsupported` for now.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum GpuStats {
    #[default]
    Unsupported,
}

// Only called from cpu.rs, which is cfg(windows)-gated - genuinely unused elsewhere.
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
