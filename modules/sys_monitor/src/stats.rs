#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SystemStats {
    pub cpu_percent: f32,
    /// Current effective clock in MHz; 0 when the counters are missing.
    pub cpu_mhz: f32,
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
/// Effective CPU clock: the base `Processor Frequency` scaled by
/// `% Processor Performance` (which exceeds 100 under boost), to whole MHz.
pub fn effective_mhz(base_mhz: f64, performance_percent: f64) -> f32 {
    (base_mhz * performance_percent / 100.0).round() as f32
}

/// The panel's label for an adapter's `IfType`: 71 is IEEE 802.11, 6 is
/// Ethernet. Anything else (loopback, tunnels, cellular) has no label.
pub fn adapter_kind(if_type: u32) -> Option<&'static str> {
    match if_type {
        71 => Some("Wi-Fi"),
        6 => Some("Ethernet"),
        _ => None,
    }
}

pub fn clamp_percent(value: f64) -> f32 {
    value.clamp(0.0, 100.0) as f32
}

/// Whether a `Network Interface` counter path names a real adapter.
/// Hyper-V/WSL virtual switches, loopback and tunnel pseudo-interfaces carry
/// traffic the physical NIC already counted, so including them inflates the
/// total - roughly doubling it while WSL is busy.
/// ponytail: name heuristic; switch to GetIfTable2's InterfaceAndOperStatusFlags.HardwareInterface if a real NIC ever gets filtered.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn is_physical_adapter(counter_path: &str) -> bool {
    const VIRTUAL: &[&str] = &["vethernet", "hyper-v", "loopback", "isatap", "teredo", "wsl"];
    let path = counter_path.to_ascii_lowercase();
    !VIRTUAL.iter().any(|marker| path.contains(marker))
}

/// GPU load from `\GPU Engine(*engtype_3D)\Utilization Percentage`
/// instances, the vendor-neutral source Task Manager uses. Instances are
/// per process; the adapter's load is their sum, and with an iGPU plus a
/// dGPU the figure shown is the busier adapter's (keyed by its `luid_..`).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn busiest_adapter_percent<S: AsRef<str>>(instances: &[(S, f64)]) -> f32 {
    let mut per_adapter: Vec<(&str, f64)> = Vec::new();
    for (name, value) in instances {
        let name = name.as_ref();
        let adapter = name
            .find("luid_")
            .map(|start| {
                let rest = &name[start..];
                &rest[..rest.find("_phys").unwrap_or(rest.len())]
            })
            .unwrap_or(name);
        match per_adapter.iter_mut().find(|(id, _)| *id == adapter) {
            Some((_, total)) => *total += value,
            None => per_adapter.push((adapter, *value)),
        }
    }
    let busiest = per_adapter.iter().map(|(_, total)| *total).fold(0.0, f64::max);
    clamp_percent(busiest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_is_base_scaled_by_performance() {
        assert_eq!(effective_mhz(3000.0, 153.3), 4599.0);
        assert_eq!(effective_mhz(0.0, 120.0), 0.0);
    }

    #[test]
    fn adapter_kinds() {
        assert_eq!(adapter_kind(71), Some("Wi-Fi"));
        assert_eq!(adapter_kind(6), Some("Ethernet"));
        assert_eq!(adapter_kind(24), None); // loopback
    }

    #[test]
    fn gpu_percent_is_the_busiest_adapters_3d_load() {
        // One "GPU Engine" instance per process per engine; Task Manager's
        // figure is the sum across processes on one adapter. An iGPU and a
        // dGPU are separate adapters (luids), not one 120% GPU.
        let instances = [
            ("pid_100_luid_0x00000000_0x0000D1A2_phys_0_eng_0_engtype_3D", 30.0),
            ("pid_200_luid_0x00000000_0x0000D1A2_phys_0_eng_0_engtype_3D", 25.0),
            ("pid_300_luid_0x00000000_0x0000E9F0_phys_0_eng_0_engtype_3D", 40.0),
        ];
        assert_eq!(busiest_adapter_percent(&instances), 55.0);
        assert_eq!(busiest_adapter_percent::<&str>(&[]), 0.0);
        assert_eq!(
            busiest_adapter_percent(&[("pid_1_luid_0x0_0x1_phys_0_eng_0_engtype_3D", 180.0)]),
            100.0
        );
    }

    #[test]
    fn counts_physical_adapters_only() {
        // Hyper-V/WSL virtual switches forward the host's own traffic, so
        // summing them alongside the real NIC double-counts it.
        for path in [
            "\\Network Interface(Intel[R] Ethernet Connection I219-V)\\Bytes Received/sec",
            "\\Network Interface(Intel[R] Wi-Fi 6 AX201 160MHz)\\Bytes Sent/sec",
        ] {
            assert!(is_physical_adapter(path), "{path}");
        }
        for path in [
            "\\Network Interface(vEthernet [WSL])\\Bytes Received/sec",
            "\\Network Interface(vEthernet [Default Switch])\\Bytes Received/sec",
            "\\Network Interface(Hyper-V Virtual Ethernet Adapter)\\Bytes Sent/sec",
            "\\Network Interface(Software Loopback Interface 1)\\Bytes Sent/sec",
            "\\Network Interface(isatap.{1234})\\Bytes Sent/sec",
            "\\Network Interface(Teredo Tunneling Pseudo-Interface)\\Bytes Sent/sec",
        ] {
            assert!(!is_physical_adapter(path), "{path}");
        }
    }

    #[test]
    fn clamps_out_of_range_percentages() {
        assert_eq!(clamp_percent(-5.0), 0.0);
        assert_eq!(clamp_percent(150.0), 100.0);
        assert_eq!(clamp_percent(42.5), 42.5);
    }
}
