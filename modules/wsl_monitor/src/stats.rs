// MemInfo/DiskUsage and their parsers are only consumed from poller.rs,
// which is cfg(windows)-gated - genuinely unused elsewhere outside this
// module's own tests.
#![cfg_attr(not(windows), allow(dead_code))]

use std::collections::{HashMap, VecDeque};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DistroInfo {
    pub name: String,
    pub is_default: bool,
    pub running: bool,
    pub wsl_version: u8,
}

/// Samples kept per distro for its CPU sparkline: two minutes at the
/// default 3 s poll.
pub const CPU_HISTORY_LEN: usize = 40;

/// Appends each running distro's CPU % to its history and returns the
/// histories, oldest first, in `samples` order. Distros missing from
/// `samples` (stopped since the last poll) are forgotten.
pub fn record_cpu_history(
    history: &mut HashMap<String, VecDeque<f32>>,
    samples: &[(&str, f32)],
) -> Vec<Vec<f32>> {
    history.retain(|name, _| samples.iter().any(|(n, _)| n == name));
    samples
        .iter()
        .map(|&(name, cpu)| {
            let series = history.entry(name.to_string()).or_default();
            if series.len() == CPU_HISTORY_LEN {
                series.pop_front();
            }
            series.push_back(cpu);
            series.iter().copied().collect()
        })
        .collect()
}

/// Parses `wsl --list --verbose` output. Skips the header (and any blank
/// line) implicitly, since neither has a numeric third column - no need to
/// hardcode "skip the first line", which would be fragile against locale/
/// spacing differences.
pub fn parse_wsl_list(output: &str) -> Vec<DistroInfo> {
    output.lines().filter_map(parse_wsl_list_line).collect()
}

fn parse_wsl_list_line(line: &str) -> Option<DistroInfo> {
    let trimmed = line.trim();
    let (is_default, rest) = match trimmed.strip_prefix('*') {
        Some(rest) => (true, rest.trim_start()),
        None => (false, trimmed),
    };
    let mut tokens = rest.split_whitespace();
    let name = tokens.next()?.to_string();
    let state = tokens.next()?;
    let wsl_version: u8 = tokens.next()?.parse().ok()?;
    Some(DistroInfo {
        name,
        is_default,
        running: state.eq_ignore_ascii_case("running"),
        wsl_version,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CpuTimes {
    pub user: u64,
    pub nice: u64,
    pub system: u64,
    pub idle: u64,
    pub iowait: u64,
    pub irq: u64,
    pub softirq: u64,
    pub steal: u64,
}

impl CpuTimes {
    fn total(&self) -> u64 {
        self.user
            + self.nice
            + self.system
            + self.idle
            + self.iowait
            + self.irq
            + self.softirq
            + self.steal
    }

    fn idle_total(&self) -> u64 {
        self.idle + self.iowait
    }
}

/// Parses the aggregate `cpu ` line of `/proc/stat`.
pub fn parse_proc_stat(content: &str) -> Option<CpuTimes> {
    let line = content.lines().find(|l| l.starts_with("cpu "))?;
    let mut fields = line
        .split_whitespace()
        .skip(1)
        .map(|f| f.parse::<u64>().unwrap_or(0));
    Some(CpuTimes {
        user: fields.next()?,
        nice: fields.next()?,
        system: fields.next()?,
        idle: fields.next()?,
        iowait: fields.next().unwrap_or(0),
        irq: fields.next().unwrap_or(0),
        softirq: fields.next().unwrap_or(0),
        steal: fields.next().unwrap_or(0),
    })
}

/// CPU usage % between two `/proc/stat` samples - like sys_monitor's PDH
/// counter, `/proc/stat` reports cumulative ticks since boot, so a single
/// sample can't give a percentage; this needs the delta between two.
pub fn cpu_percent(prev: &CpuTimes, curr: &CpuTimes) -> f32 {
    let total_delta = curr.total().saturating_sub(prev.total());
    if total_delta == 0 {
        return 0.0;
    }
    let idle_delta = curr.idle_total().saturating_sub(prev.idle_total());
    let busy_delta = total_delta.saturating_sub(idle_delta);
    (busy_delta as f64 / total_delta as f64 * 100.0) as f32
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MemInfo {
    pub total_kb: u64,
    pub available_kb: u64,
    pub free_kb: u64,
}

impl MemInfo {
    pub fn used_kb(&self) -> u64 {
        self.total_kb.saturating_sub(self.available_kb)
    }

    /// Memory Linux could hand back at once - mostly files it kept after
    /// reading them. Defined as available minus free, so used + cache +
    /// free is exactly the total.
    pub fn cache_kb(&self) -> u64 {
        self.available_kb.saturating_sub(self.free_kb)
    }
}

pub fn parse_proc_meminfo(content: &str) -> Option<MemInfo> {
    let mut total_kb = None;
    let mut available_kb = None;
    let mut free_kb = None;
    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            total_kb = parse_kb_value(rest);
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            available_kb = parse_kb_value(rest);
        } else if let Some(rest) = line.strip_prefix("MemFree:") {
            free_kb = parse_kb_value(rest);
        }
    }
    let available_kb = available_kb.unwrap_or(0);
    Some(MemInfo {
        total_kb: total_kb?,
        available_kb,
        // No MemFree line: count none of the available memory as cache.
        free_kb: free_kb.unwrap_or(available_kb),
    })
}

fn parse_kb_value(rest: &str) -> Option<u64> {
    rest.split_whitespace().next()?.parse().ok()
}

/// Whether `.wslconfig` sets `autoMemoryReclaim=dropCache`, which frees
/// the cache whenever the VM goes idle. WSL reads it only under
/// `[experimental]`; the same key under `[wsl2]` is silently ignored.
pub fn drops_cache_on_idle(wslconfig: &str) -> bool {
    let mut section = String::new();
    for line in wslconfig.lines().map(str::trim) {
        if line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name.trim().to_ascii_lowercase();
        } else if let Some((key, value)) = line.split_once('=') {
            if section == "experimental" && key.trim().eq_ignore_ascii_case("autoMemoryReclaim") {
                return value.trim().eq_ignore_ascii_case("dropCache");
            }
        }
    }
    false
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DiskUsage {
    pub total_bytes: u64,
    pub used_bytes: u64,
}

/// Parses `df -B1 /` output (byte counts, not `-h`'s human-readable
/// suffixes - much simpler to parse and exact). Skips blank lines rather
/// than assuming the data row is at a fixed index: when this runs as one
/// section of a combined multi-command script (see poller.rs), the `echo`
/// separating sections leaves a leading blank line here.
pub fn parse_df_output(content: &str) -> Option<DiskUsage> {
    let mut lines = content.lines().filter(|line| !line.trim().is_empty());
    let _header = lines.next()?;
    let data_line = lines.next()?;
    let mut tokens = data_line.split_whitespace();
    let _filesystem = tokens.next()?;
    let total_bytes: u64 = tokens.next()?.parse().ok()?;
    let used_bytes: u64 = tokens.next()?.parse().ok()?;
    Some(DiskUsage {
        total_bytes,
        used_bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_history_keeps_the_newest_samples_per_running_distro() {
        let mut history = HashMap::new();
        for i in 0..CPU_HISTORY_LEN + 5 {
            let ubuntu = record_cpu_history(&mut history, &[("Ubuntu", i as f32), ("Debian", 1.0)]);
            assert_eq!(ubuntu[0].last(), Some(&(i as f32)));
        }
        let rows = record_cpu_history(&mut history, &[("Ubuntu", 99.0)]);
        assert_eq!(rows[0].len(), CPU_HISTORY_LEN, "capped");
        assert_eq!(rows[0].first(), Some(&6.0), "oldest samples drop off first");
        assert!(!history.contains_key("Debian"), "a stopped distro is forgotten");
    }

    #[test]
    fn parses_wsl_list_with_default_marker() {
        let output = "  NAME      STATE           VERSION\n* Ubuntu    Running         2\n  Debian    Stopped         2\n";
        let distros = parse_wsl_list(output);
        assert_eq!(
            distros,
            vec![
                DistroInfo {
                    name: "Ubuntu".into(),
                    is_default: true,
                    running: true,
                    wsl_version: 2
                },
                DistroInfo {
                    name: "Debian".into(),
                    is_default: false,
                    running: false,
                    wsl_version: 2
                },
            ]
        );
    }

    #[test]
    fn skips_blank_lines() {
        let output = "  NAME      STATE           VERSION\n\n* Ubuntu    Running         2\n";
        assert_eq!(parse_wsl_list(output).len(), 1);
    }

    #[test]
    fn parses_proc_stat_cpu_line() {
        let content = "cpu  100 0 200 700 0 0 0 0\ncpu0 50 0 100 350 0 0 0 0\n";
        let times = parse_proc_stat(content).unwrap();
        assert_eq!(
            times,
            CpuTimes {
                user: 100,
                nice: 0,
                system: 200,
                idle: 700,
                iowait: 0,
                irq: 0,
                softirq: 0,
                steal: 0
            }
        );
    }

    #[test]
    fn cpu_percent_from_deltas() {
        let prev = CpuTimes {
            user: 100,
            nice: 0,
            system: 200,
            idle: 700,
            ..Default::default()
        };
        // +100 busy (user), +100 idle over the interval -> 50% busy.
        let curr = CpuTimes {
            user: 200,
            nice: 0,
            system: 200,
            idle: 800,
            ..Default::default()
        };
        assert_eq!(cpu_percent(&prev, &curr), 50.0);
    }

    #[test]
    fn cpu_percent_is_zero_with_no_elapsed_time() {
        let times = CpuTimes {
            user: 100,
            idle: 700,
            ..Default::default()
        };
        assert_eq!(cpu_percent(&times, &times), 0.0);
    }

    #[test]
    fn parses_meminfo() {
        let content = "MemTotal:       16384000 kB\nMemFree:         2048000 kB\nMemAvailable:    8192000 kB\n";
        let mem = parse_proc_meminfo(content).unwrap();
        assert_eq!(mem.total_kb, 16384000);
        assert_eq!(mem.available_kb, 8192000);
        assert_eq!(mem.used_kb(), 8192000);
        assert_eq!(mem.cache_kb(), 6144000);
        assert_eq!(mem.used_kb() + mem.cache_kb() + mem.free_kb, mem.total_kb);
    }

    #[test]
    fn finds_drop_cache_only_under_experimental() {
        assert!(drops_cache_on_idle("[wsl2]\nmemory=8GB\n\n[experimental]\nautoMemoryReclaim = dropcache\n"));
        assert!(!drops_cache_on_idle("[experimental]\nautoMemoryReclaim=gradual\n"));
        assert!(!drops_cache_on_idle("[wsl2]\nautoMemoryReclaim=dropCache\n"));
        assert!(!drops_cache_on_idle("[experimental]\n# autoMemoryReclaim=dropCache\n"));
        assert!(!drops_cache_on_idle(""));
    }

    #[test]
    fn meminfo_without_memfree_reports_no_cache() {
        let mem = parse_proc_meminfo("MemTotal: 100 kB\nMemAvailable: 40 kB\n").unwrap();
        assert_eq!(mem.cache_kb(), 0);
    }

    #[test]
    fn parses_df_output() {
        let content = "Filesystem     1B-blocks       Used   Available Use% Mounted on\n/dev/sdc  1055762022400  111576202240 944185820160  11% /\n";
        let disk = parse_df_output(content).unwrap();
        assert_eq!(
            disk,
            DiskUsage {
                total_bytes: 1055762022400,
                used_bytes: 111576202240
            }
        );
    }

    #[test]
    fn parses_df_output_with_leading_blank_line() {
        // What this section of poller.rs's combined script actually looks
        // like: the echo separating sections leaves a leading blank line.
        let content = "\nFilesystem     1B-blocks       Used   Available Use% Mounted on\n/dev/sdc  1055762022400  111576202240 944185820160  11% /\n";
        let disk = parse_df_output(content).unwrap();
        assert_eq!(
            disk,
            DiskUsage {
                total_bytes: 1055762022400,
                used_bytes: 111576202240
            }
        );
    }
}
