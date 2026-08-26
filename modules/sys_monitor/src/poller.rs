use crate::cpu::PdhCpuQuery;
use crate::stats::{GpuStats, SystemStats};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use vorssaint_module_api::ModuleError;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

const POLL_INTERVAL: Duration = Duration::from_secs(2);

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

/// Spawns the background thread that owns the PDH query and samples CPU/RAM
/// every `POLL_INTERVAL`, writing snapshots into `stats`. Blocks until the
/// PDH query is open (or failed to open), so a caller never observes a
/// half-started module.
pub fn spawn(stats: Arc<Mutex<Option<SystemStats>>>) -> Result<PollerHandle, ModuleError> {
    let (stop_tx, stop_rx) = mpsc::channel::<()>();
    let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
    let join = std::thread::spawn(move || unsafe { run(stats, stop_rx, ready_tx) });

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
    stats: Arc<Mutex<Option<SystemStats>>>,
    stop_rx: mpsc::Receiver<()>,
    ready_tx: mpsc::Sender<Result<(), String>>,
) {
    let cpu_query = match PdhCpuQuery::open() {
        Ok(query) => query,
        Err(e) => {
            let _ = ready_tx.send(Err(e.0));
            return;
        }
    };
    let _ = ready_tx.send(Ok(()));

    loop {
        match stop_rx.recv_timeout(POLL_INTERVAL) {
            Ok(()) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {
                let cpu_percent = cpu_query.sample().unwrap_or(0.0);
                let (ram_used_bytes, ram_total_bytes, ram_percent) =
                    read_ram().unwrap_or((0, 0, 0.0));
                #[cfg(debug_assertions)]
                {
                    // GiB (2^30), matching how RAM capacity and Windows itself report "GB" -
                    // dividing by 1e9 (decimal) makes a 32 GB kit read as ~34 GB.
                    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
                    eprintln!(
                        "sys_monitor: cpu {cpu_percent:.1}%, ram {ram_percent:.1}% ({:.2}/{:.2} GB)",
                        ram_used_bytes as f64 / GIB,
                        ram_total_bytes as f64 / GIB
                    );
                }
                *stats.lock().unwrap() = Some(SystemStats {
                    cpu_percent,
                    ram_used_bytes,
                    ram_total_bytes,
                    ram_percent,
                    gpu: GpuStats::Unsupported,
                });
            }
        }
    }
}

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
    Ok((used, status.ullTotalPhys, status.dwMemoryLoad as f32))
}
