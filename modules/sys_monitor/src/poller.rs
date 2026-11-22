use mullion_module_api::lock_or_recover;
use crate::gpu::GpuSource;
use crate::history;
use crate::pdh::PdhQuery;
use crate::stats::{DiskStats, GpuStats, NetworkStats, SystemStats};
use crate::MonitorState;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use mullion_module_api::ModuleError;
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::Performance::PDH_HCOUNTER;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

pub struct PollerHandle {
    stop_tx: mpsc::Sender<()>,
    join: Option<JoinHandle<()>>,
}

impl PollerHandle {
    pub fn stop(mut self) {
        let _ = self.stop_tx.send(());
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

/// Every counter this module tracks, held together so `run`'s loop body is
/// just "collect, then read each of these" instead of juggling loose
/// handles.
struct Counters {
    query: PdhQuery,
    cpu: PDH_HCOUNTER,
    cpu_threads: Option<PDH_HCOUNTER>,
    disk_read: Option<PDH_HCOUNTER>,
    disk_write: Option<PDH_HCOUNTER>,
    net_down: Vec<PDH_HCOUNTER>,
    net_up: Vec<PDH_HCOUNTER>,
    gpu_3d: Option<PDH_HCOUNTER>,
    cpu_base_mhz: Option<PDH_HCOUNTER>,
    cpu_performance: Option<PDH_HCOUNTER>,
}

impl Counters {
    unsafe fn open() -> Result<Self, ModuleError> {
        let query = PdhQuery::open()?;
        // "% Processor Utility" is what Task Manager shows: it accounts for
        // boost and parked cores, where "% Processor Time" reads low on
        // modern CPUs. It can exceed 100 under turbo; `clamp_percent` caps
        // it. Older Windows builds lack it, hence the fallback.
        let cpu = query
            .add("\\Processor Information(_Total)\\% Processor Utility")
            .or_else(|| query.add("\\Processor(_Total)\\% Processor Time"))
            .ok_or_else(|| ModuleError("CPU counter unavailable".to_string()))?;
        // The same, per logical processor, for the CPU card's thread bars.
        let cpu_threads = query
            .add("\\Processor Information(*)\\% Processor Utility")
            .or_else(|| query.add("\\Processor(*)\\% Processor Time"));
        // Primes the rate counters' baseline sample - the CPU counter and
        // the Bytes/sec counters below only report a meaningful value from
        // the second collection onward.
        query.collect();

        let disk_read = query.add("\\PhysicalDisk(_Total)\\Disk Read Bytes/sec");
        let disk_write = query.add("\\PhysicalDisk(_Total)\\Disk Write Bytes/sec");
        // No "_Total" instance exists for Network Interface, unlike
        // PhysicalDisk - sum across the physical adapters present at
        // startup instead.
        let physical = crate::stats::is_physical_adapter;
        let net_down = query.add_wildcard("\\Network Interface(*)\\Bytes Received/sec", physical);
        let net_up = query.add_wildcard("\\Network Interface(*)\\Bytes Sent/sec", physical);

        // Vendor-neutral (AMD/Intel/NVIDIA) and what Task Manager shows.
        // Absent before Windows 10 1709, where NVML is the only source left.
        let gpu_3d = query.add("\\GPU Engine(*engtype_3D)\\Utilization Percentage");

        // The clock Task Manager shows is the base frequency times the
        // performance percentage (above 100 while boosting).
        let cpu_base_mhz = query.add("\\Processor Information(_Total)\\Processor Frequency");
        let cpu_performance =
            query.add("\\Processor Information(_Total)\\% Processor Performance");

        Ok(Self {
            query,
            cpu,
            cpu_threads,
            gpu_3d,
            cpu_base_mhz,
            cpu_performance,
            disk_read,
            disk_write,
            net_down,
            net_up,
        })
    }

    unsafe fn sample(&self) -> (f32, DiskStats, NetworkStats) {
        self.query.collect();

        let cpu_percent = crate::stats::clamp_percent(self.query.value(self.cpu));

        let (used_bytes, total_bytes) = read_disk_capacity();
        let disk = DiskStats {
            used_bytes,
            total_bytes,
            read_bytes_per_sec: self.disk_read.map(|c| self.query.value(c)).unwrap_or(0.0),
            write_bytes_per_sec: self.disk_write.map(|c| self.query.value(c)).unwrap_or(0.0),
        };

        let network = NetworkStats {
            down_bytes_per_sec: self.query.sum(&self.net_down),
            up_bytes_per_sec: self.query.sum(&self.net_up),
        };

        (cpu_percent, disk, network)
    }

    /// Reads values from the last `sample()`'s collect; empty if unknown.
    unsafe fn cpu_threads(&self) -> Vec<f32> {
        self.cpu_threads
            .map(|c| crate::stats::thread_loads(&self.query.array(c)))
            .unwrap_or_default()
    }

    /// Reads values from the last `sample()`'s collect; 0 if unknown.
    unsafe fn cpu_mhz(&self) -> f32 {
        match (self.cpu_base_mhz, self.cpu_performance) {
            (Some(base), Some(performance)) => crate::stats::effective_mhz(
                self.query.value(base),
                self.query.value(performance),
            ),
            _ => 0.0,
        }
    }

    /// Reads values from the last `sample()`'s collect.
    unsafe fn gpu_percent(&self) -> Option<f32> {
        self.gpu_3d
            .map(|c| crate::stats::busiest_adapter_percent(&self.query.array(c)))
    }
}

/// Spawns the background thread that owns the PDH query and NVML handle,
/// sampling every `poll_interval` and writing snapshots into `state`.
/// Blocks until the PDH query is open (or failed to open), so a caller
/// never observes a half-started module. GPU stats are strictly best-effort
/// and never block or fail startup - see `GpuSource::open`.
pub fn spawn(
    state: Arc<Mutex<MonitorState>>,
    poll_interval: Duration,
) -> Result<PollerHandle, ModuleError> {
    let (stop_tx, stop_rx) = mpsc::channel::<()>();
    let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
    let join = std::thread::spawn(move || unsafe { run(state, stop_rx, ready_tx, poll_interval) });

    match ready_rx.recv() {
        Ok(Ok(())) => Ok(PollerHandle {
            stop_tx,
            join: Some(join),
        }),
        Ok(Err(reason)) => Err(ModuleError(reason)),
        Err(_) => Err(ModuleError(
            "sys_monitor poller thread exited before starting".to_string(),
        )),
    }
}

unsafe fn run(
    state: Arc<Mutex<MonitorState>>,
    stop_rx: mpsc::Receiver<()>,
    ready_tx: mpsc::Sender<Result<(), String>>,
    poll_interval: Duration,
) {
    let counters = match Counters::open() {
        Ok(counters) => counters,
        Err(e) => {
            let _ = ready_tx.send(Err(e.0));
            return;
        }
    };
    let gpu_source = GpuSource::open();
    let adapter_perf = crate::adapter_perf::AdapterPerf::open();
    lock_or_recover(&state).adapter_kind = read_adapter_kind();
    let _ = ready_tx.send(Ok(()));

    loop {
        match stop_rx.recv_timeout(poll_interval) {
            Ok(()) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {
                let (cpu_percent, disk, network) = counters.sample();
                let (ram_used_bytes, ram_total_bytes, ram_percent) =
                    read_ram().unwrap_or((0, 0, 0.0));

                // Load from PDH and temperature from WDDM, both for any
                // vendor; NVML stands in for either where Windows has none,
                // and adds watts, which Windows doesn't report (0 = unknown).
                let nvml = gpu_source.as_ref().and_then(GpuSource::sample);
                let pdh_percent = counters.gpu_percent();
                let wddm = adapter_perf.read();
                let gpu = GpuStats {
                    available: pdh_percent.is_some() || nvml.is_some(),
                    percent: pdh_percent.or(nvml.map(|(percent, _, _)| percent)).unwrap_or(0.0),
                    temp_c: wddm.temp_c.or(nvml.map(|(_, temp_c, _)| temp_c)).unwrap_or(0.0),
                    power_w: nvml.map(|(_, _, power_w)| power_w).unwrap_or(0.0),
                    power_percent: wddm.power_percent.unwrap_or(0.0),
                };

                #[cfg(debug_assertions)]
                {
                    // GiB (2^30), matching how RAM capacity and Windows itself report "GB" -
                    // dividing by 1e9 (decimal) makes a 32 GB kit read as ~34 GB.
                    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
                    const MB: f64 = 1024.0 * 1024.0;
                    eprintln!(
                        "sys_monitor: cpu {cpu_percent:.1}%, ram {ram_percent:.1}% ({:.2}/{:.2} GB), gpu {}{:.1}%/{:.0}C, net {:.0}/{:.0} KB/s, disk {:.2}/{:.2} GB {:.1}/{:.1} MB/s r/w",
                        ram_used_bytes as f64 / GIB,
                        ram_total_bytes as f64 / GIB,
                        if gpu.available { "" } else { "(unavailable) " },
                        gpu.percent,
                        gpu.temp_c,
                        network.down_bytes_per_sec / 1024.0,
                        network.up_bytes_per_sec / 1024.0,
                        disk.used_bytes as f64 / GIB,
                        disk.total_bytes as f64 / GIB,
                        disk.read_bytes_per_sec / MB,
                        disk.write_bytes_per_sec / MB,
                    );
                }

                let sample = SystemStats {
                    cpu_percent,
                    cpu_mhz: counters.cpu_mhz(),
                    ram_used_bytes,
                    ram_total_bytes,
                    ram_percent,
                    gpu,
                    network,
                    disk,
                };
                let cpu_threads = counters.cpu_threads();

                let mut state = lock_or_recover(&state);
                state.cpu_threads = cpu_threads;
                history::push_capped(&mut state.history, history::HISTORY_CAPACITY, sample);
                state.totals = history::accumulate_session_totals(
                    state.totals,
                    network,
                    disk,
                    poll_interval.as_secs_f64(),
                );
                state.current = Some(sample);
            }
        }
    }
}

/// `dwMemoryLoad` is a whole-integer 0-100 percentage - too coarse for a
/// smooth sparkline, and it can disagree with a percentage computed from
/// the exact byte counts returned alongside it. Deriving the percentage
/// from `ullTotalPhys`/`ullAvailPhys` instead keeps every consumer (the
/// numeric readout, the memory-pressure threshold, and the sparkline)
/// reading the same precise value.
unsafe fn read_ram() -> windows::core::Result<(u64, u64, f32)> {
    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        dwMemoryLoad: 0,
        ullTotalPhys: 0,
        ullAvailPhys: 0,
        ullTotalPageFile: 0,
        ullAvailPageFile: 0,
        ullTotalVirtual: 0,
        ullAvailVirtual: 0,
        ullAvailExtendedVirtual: 0,
    };
    GlobalMemoryStatusEx(&mut status)?;
    let used = status.ullTotalPhys.saturating_sub(status.ullAvailPhys);
    let percent = if status.ullTotalPhys > 0 {
        (used as f64 / status.ullTotalPhys as f64 * 100.0) as f32
    } else {
        0.0
    };
    Ok((used, status.ullTotalPhys, percent))
}

/// Used/total bytes on the system drive (`%SystemDrive%`, almost always
/// `C:`). `(0, 0)` on failure - treated as "no data yet" by the dashboard,
/// same as any other not-sampled-yet stat.
unsafe fn read_disk_capacity() -> (u64, u64) {
    let path = format!(
        "{}\\",
        std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_string())
    );
    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();

    let mut total_bytes = 0u64;
    let mut total_free_bytes = 0u64;
    let ok = GetDiskFreeSpaceExW(
        PCWSTR(wide.as_ptr()),
        None,
        Some(&mut total_bytes),
        Some(&mut total_free_bytes),
    );
    if ok.is_err() {
        return (0, 0);
    }
    (total_bytes.saturating_sub(total_free_bytes), total_bytes)
}

/// The kind of the first connected adapter that has a gateway, i.e. the
/// one carrying traffic: "Wi-Fi" or "Ethernet". Read once at startup.
fn read_adapter_kind() -> Option<&'static str> {
    use windows::Win32::NetworkManagement::IpHelper::{
        GetAdaptersAddresses, GAA_FLAG_INCLUDE_GATEWAYS, IP_ADAPTER_ADDRESSES_LH,
    };
    use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows::Win32::Networking::WinSock::AF_UNSPEC;

    let family = AF_UNSPEC.0 as u32;
    let mut size = 0u32;
    unsafe { GetAdaptersAddresses(family, GAA_FLAG_INCLUDE_GATEWAYS, None, None, &mut size) };
    // u64 elements keep the buffer aligned for IP_ADAPTER_ADDRESSES_LH.
    let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
    let head = buffer.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH;
    let status = unsafe {
        GetAdaptersAddresses(family, GAA_FLAG_INCLUDE_GATEWAYS, None, Some(head), &mut size)
    };
    if status != 0 {
        return None;
    }
    let mut current = head as *const IP_ADAPTER_ADDRESSES_LH;
    while let Some(adapter) = unsafe { current.as_ref() } {
        if adapter.OperStatus == IfOperStatusUp && !adapter.FirstGatewayAddress.is_null() {
            if let Some(kind) = crate::stats::adapter_kind(adapter.IfType) {
                return Some(kind);
            }
        }
        current = adapter.Next;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs against the real PDH of the machine running the tests (WSL
    /// interop runs the Windows test binary natively).
    #[test]
    fn counters_open_and_read_on_this_machine() {
        unsafe {
            let counters = Counters::open().unwrap();
            // Rate counters need two collects before they read non-zero.
            counters.sample();
            std::thread::sleep(Duration::from_millis(500));
            let (cpu, _, network) = counters.sample();
            let gpu = counters.gpu_percent();
            let threads = std::thread::available_parallelism().map_or(0, |n| n.get());
            assert_eq!(counters.cpu_threads().len(), threads, "one bar per logical processor");
            let instances = counters.gpu_3d.map(|c| counters.query.array(c).len());
            let mhz = counters.cpu_mhz();
            eprintln!(
                "cpu {cpu:.1}% at {mhz} MHz, gpu {gpu:?} over {instances:?} instances, net down {:.0} B/s via {:?}",
                network.down_bytes_per_sec,
                read_adapter_kind()
            );
            assert!((0.0..=100.0).contains(&cpu));
            assert!(mhz > 0.0, "CPU clock counters should read on any Windows 10+ machine");
            assert!(gpu.is_none_or(|p| (0.0..=100.0).contains(&p)));
        }
    }
}

