use crate::stats::{DiskStats, NetworkStats, SystemStats};
use std::collections::VecDeque;

/// How many past samples `SysMonitor` keeps for sparkline history - 60
/// samples at the poller's 2-second interval is 2 minutes, enough to show
/// a real trend without the buffer growing unbounded.
// Only read from the windows-gated poller - genuinely unused elsewhere.
#[cfg_attr(not(windows), allow(dead_code))]
pub const HISTORY_CAPACITY: usize = 60;

/// Pushes `sample` onto the back of `buf`, evicting the oldest entry
/// first if `buf` is already at `cap` - a plain ring-buffer discipline,
/// oldest-first iteration order preserved.
// Only called from the windows-gated poller - genuinely unused elsewhere.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn push_capped(buf: &mut VecDeque<SystemStats>, cap: usize, sample: SystemStats) {
    if buf.len() >= cap {
        buf.pop_front();
    }
    buf.push_back(sample);
}

/// Bytes transferred/read/written since the module started, accumulated
/// tick by tick since none of the PDH counters this module reads are
/// cumulative - they're all `.../sec` rate counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SessionTotals {
    pub net_down_bytes: u64,
    pub net_up_bytes: u64,
    pub disk_read_bytes: u64,
    pub disk_write_bytes: u64,
}

/// Adds one tick's worth of transferred bytes (`rate * elapsed_secs`) to
/// `totals`. Integrating a rate sample over the poll interval like this
/// carries some error versus a true cumulative counter, which is an
/// accepted tradeoff here - none of the underlying PDH counters expose a
/// true running total, only instantaneous rates.
// Only called from the windows-gated poller - genuinely unused elsewhere.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn accumulate_session_totals(
    totals: SessionTotals,
    network: NetworkStats,
    disk: DiskStats,
    elapsed_secs: f64,
) -> SessionTotals {
    SessionTotals {
        net_down_bytes: totals.net_down_bytes
            + (network.down_bytes_per_sec * elapsed_secs) as u64,
        net_up_bytes: totals.net_up_bytes + (network.up_bytes_per_sec * elapsed_secs) as u64,
        disk_read_bytes: totals.disk_read_bytes
            + (disk.read_bytes_per_sec * elapsed_secs) as u64,
        disk_write_bytes: totals.disk_write_bytes
            + (disk.write_bytes_per_sec * elapsed_secs) as u64,
    }
}

/// A coarse read on memory pressure, since Windows has no single API
/// exposing a pressure level the way macOS does - this is a plain
/// threshold on `ram_percent` (already computed by `read_ram`), not a
/// real OS-reported signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryPressure {
    Normal,
    Caution,
    Critical,
}

impl MemoryPressure {
    pub fn as_str(self) -> &'static str {
        match self {
            MemoryPressure::Normal => "Normal",
            MemoryPressure::Caution => "Caution",
            MemoryPressure::Critical => "Critical",
        }
    }
}

pub fn memory_pressure(ram_percent: f32) -> MemoryPressure {
    if ram_percent > 90.0 {
        MemoryPressure::Critical
    } else if ram_percent >= 70.0 {
        MemoryPressure::Caution
    } else {
        MemoryPressure::Normal
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(cpu_percent: f32) -> SystemStats {
        SystemStats {
            cpu_percent,
            ..Default::default()
        }
    }

    #[test]
    fn keeps_every_sample_under_capacity() {
        let mut buf = VecDeque::new();
        push_capped(&mut buf, 3, sample(1.0));
        push_capped(&mut buf, 3, sample(2.0));
        assert_eq!(
            buf.iter().map(|s| s.cpu_percent).collect::<Vec<_>>(),
            vec![1.0, 2.0]
        );
    }

    #[test]
    fn evicts_the_oldest_sample_once_over_capacity() {
        let mut buf = VecDeque::new();
        push_capped(&mut buf, 2, sample(1.0));
        push_capped(&mut buf, 2, sample(2.0));
        push_capped(&mut buf, 2, sample(3.0));
        assert_eq!(
            buf.iter().map(|s| s.cpu_percent).collect::<Vec<_>>(),
            vec![2.0, 3.0]
        );
    }

    #[test]
    fn accumulates_bytes_across_multiple_ticks() {
        let network = NetworkStats {
            down_bytes_per_sec: 1000.0,
            up_bytes_per_sec: 500.0,
        };
        let disk = DiskStats {
            used_bytes: 0,
            total_bytes: 0,
            read_bytes_per_sec: 2000.0,
            write_bytes_per_sec: 100.0,
        };
        let totals = accumulate_session_totals(SessionTotals::default(), network, disk, 2.0);
        let totals = accumulate_session_totals(totals, network, disk, 2.0);
        assert_eq!(totals.net_down_bytes, 4000);
        assert_eq!(totals.net_up_bytes, 2000);
        assert_eq!(totals.disk_read_bytes, 8000);
        assert_eq!(totals.disk_write_bytes, 400);
    }

    #[test]
    fn memory_pressure_is_normal_below_seventy_percent() {
        assert_eq!(memory_pressure(69.9), MemoryPressure::Normal);
    }

    #[test]
    fn memory_pressure_is_caution_at_the_seventy_percent_boundary() {
        assert_eq!(memory_pressure(70.0), MemoryPressure::Caution);
    }

    #[test]
    fn memory_pressure_is_caution_at_ninety_percent() {
        assert_eq!(memory_pressure(90.0), MemoryPressure::Caution);
    }

    #[test]
    fn memory_pressure_is_critical_above_ninety_percent() {
        assert_eq!(memory_pressure(90.1), MemoryPressure::Critical);
    }
}
