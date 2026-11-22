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
    disk_read: Option<PDH_HCOUNTER>,
    disk_write: Option<PDH_HCOUNTER>,
    net_down: Vec<PDH_HCOUNTER>,
    net_up: Vec<PDH_HCOUNTER>,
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

        Ok(Self {
            query,
            cpu,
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
    let _ = ready_tx.send(Ok(()));

    loop {
        match stop_rx.recv_timeout(poll_interval) {
            Ok(()) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {
                let (cpu_percent, disk, network) = counters.sample();
                let (ram_used_bytes, ram_total_bytes, ram_percent) =
                    read_ram().unwrap_or((0, 0, 0.0));

                let gpu = gpu_source
                    .as_ref()
                    .and_then(GpuSource::sample)
                    .map(|(percent, temp_c)| GpuStats {
                        available: true,
                        percent,
                        temp_c,
                    })
                    .unwrap_or_default();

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
                    ram_used_bytes,
                    ram_total_bytes,
                    ram_percent,
                    gpu,
                    network,
                    disk,
                };

                let mut state = lock_or_recover(&state);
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
