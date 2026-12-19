use mullion_module_api::lock_or_recover;
use crate::stats::{
    cpu_percent, parse_df_output, parse_proc_meminfo, parse_proc_stat, parse_wsl_list, CpuTimes,
};
use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// Opt-in only (see settings::ModuleToggles default), and real per-poll
/// overhead (one `wsl.exe` process per running distro every cycle) - so
/// this stays on the slower end of the plan's suggested 2-5s range.
const SPLIT_MARKER: &str = "---MULLION-SPLIT---";

/// Mullion is a GUI-subsystem process and so owns no console. Without this
/// flag Windows gives every `wsl.exe` we spawn a brand-new console window,
/// which takes the foreground - and core's panel reads a foreground it
/// doesn't own as "the user clicked away" and hides itself
/// (`foreground_is_own_process`). That fired once per poll, so enabling
/// this module made the panel impossible to keep on screen.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct DistroStats {
    pub name: String,
    pub cpu_percent: f32,
    pub ram_used_kb: u64,
    /// Files Linux kept in memory after reading them; see `MemInfo::cache_kb`.
    pub ram_cache_kb: u64,
    pub ram_total_kb: u64,
    pub disk_used_bytes: u64,
    pub disk_total_bytes: u64,
    /// Recent CPU %, oldest first, for the panel's sparkline.
    pub cpu_history: Vec<f32>,
}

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

/// The VM as Windows sees it, rather than from inside a distro.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VmInfo {
    /// vmmemWSL's working set: the figure Task Manager shows. `None` when
    /// it can't be read, or on WSL builds whose VM is the shared `vmmem`.
    pub windows_bytes: Option<u64>,
    /// `.wslconfig` already frees the cache on idle; see `drops_cache_on_idle`.
    pub drops_cache_on_idle: bool,
}

pub fn spawn(
    stats: Arc<Mutex<Vec<DistroStats>>>,
    vm: Arc<Mutex<VmInfo>>,
    poll_interval: Duration,
) -> PollerHandle {
    let (stop_tx, stop_rx) = mpsc::channel::<()>();
    let join = std::thread::spawn(move || run(stats, vm, stop_rx, poll_interval));
    PollerHandle {
        stop_tx,
        join: Some(join),
    }
}

fn run(
    stats: Arc<Mutex<Vec<DistroStats>>>,
    vm: Arc<Mutex<VmInfo>>,
    stop_rx: mpsc::Receiver<()>,
    poll_interval: Duration,
) {
    let mut previous_cpu: HashMap<String, CpuTimes> = HashMap::new();
    let mut cpu_history = HashMap::new();

    loop {
        let mut snapshot = poll_once(&mut previous_cpu);
        let samples: Vec<(&str, f32)> =
            snapshot.iter().map(|d| (d.name.as_str(), d.cpu_percent)).collect();
        let histories = crate::record_cpu_history(&mut cpu_history, &samples);
        for (distro, history) in snapshot.iter_mut().zip(histories) {
            distro.cpu_history = history;
        }
        #[cfg(debug_assertions)]
        for distro in &snapshot {
            eprintln!(
                "wsl_monitor: {} - cpu {:.1}%, ram {}/{} MB, disk {}/{} GB",
                distro.name,
                distro.cpu_percent,
                distro.ram_used_kb / 1024,
                distro.ram_total_kb / 1024,
                distro.disk_used_bytes / 1_000_000_000,
                distro.disk_total_bytes / 1_000_000_000,
            );
        }
        *lock_or_recover(&stats) = snapshot;
        *lock_or_recover(&vm) = VmInfo {
            windows_bytes: vmmem_working_set(),
            drops_cache_on_idle: wslconfig_path()
                .and_then(|path| std::fs::read_to_string(path).ok())
                .is_some_and(|text| crate::stats::drops_cache_on_idle(&text)),
        };

        match stop_rx.recv_timeout(poll_interval) {
            Ok(()) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

fn poll_once(previous_cpu: &mut HashMap<String, CpuTimes>) -> Vec<DistroStats> {
    let Some(list_output) = run_wsl(["--list", "--verbose"]) else {
        return Vec::new();
    };
    let distros = parse_wsl_list(&decode_wsl_output(&list_output));

    distros
        .into_iter()
        .filter(|d| d.running)
        .filter_map(|distro| poll_distro(&distro.name, previous_cpu))
        .collect()
}

fn poll_distro(name: &str, previous_cpu: &mut HashMap<String, CpuTimes>) -> Option<DistroStats> {
    let script = format!(
        "cat /proc/stat; echo {SPLIT_MARKER}; cat /proc/meminfo; echo {SPLIT_MARKER}; df -B1 / 2>/dev/null"
    );
    let output = run_wsl(["-d", name, "sh", "-c", &script])?;
    // Output from a command run *inside* the distro is the Linux side's raw
    // UTF-8 bytes (unlike wsl.exe's own native messages, e.g. --list, which
    // are UTF-16LE - a long-standing, documented quirk of wsl.exe itself).
    let text = String::from_utf8_lossy(&output).into_owned();
    let mut sections = text.split(SPLIT_MARKER);
    let stat_section = sections.next()?;
    let meminfo_section = sections.next()?;
    let df_section = sections.next().unwrap_or_default();

    let curr_cpu = parse_proc_stat(stat_section)?;
    let cpu = previous_cpu
        .get(name)
        .map(|prev| cpu_percent(prev, &curr_cpu))
        .unwrap_or(0.0);
    previous_cpu.insert(name.to_string(), curr_cpu);

    let mem = parse_proc_meminfo(meminfo_section)?;
    let disk = parse_df_output(df_section).unwrap_or_default();

    Some(DistroStats {
        name: name.to_string(),
        cpu_percent: cpu,
        ram_used_kb: mem.used_kb(),
        ram_cache_kb: mem.cache_kb(),
        ram_total_kb: mem.total_kb,
        disk_used_bytes: disk.used_bytes,
        disk_total_bytes: disk.total_bytes,
        cpu_history: Vec::new(),
    })
}

/// Writes out pending data, then drops the page cache and compacts memory,
/// so the VM returns the freed pages to Windows over the next ~20s. Runs
/// in `distro` (any running one: they share the VM's kernel) so it never
/// boots a stopped one. Running programs' own memory is untouched.
pub fn drop_caches(distro: &str) {
    let _ = run_wsl([
        "-d",
        distro,
        "-u",
        "root",
        "-e",
        "sh",
        "-c",
        "sync; echo 3 > /proc/sys/vm/drop_caches; echo 1 > /proc/sys/vm/compact_memory",
    ]);
}

/// `%USERPROFILE%\.wslconfig`, where WSL reads its VM settings.
pub fn wslconfig_path() -> Option<std::path::PathBuf> {
    std::env::var_os("USERPROFILE").map(|home| std::path::Path::new(&home).join(".wslconfig"))
}

/// vmmemWSL's working set, from the system's process list - the source
/// Task Manager uses. Opening the process itself to ask is refused: it's
/// a minimal process that hosts the VM.
fn vmmem_working_set() -> Option<u64> {
    use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessInformation};
    use windows::Win32::System::WindowsProgramming::SYSTEM_PROCESS_INFORMATION;

    // The list's size isn't known up front: grow until it fits. u64s keep
    // the buffer aligned for the entries read out of it.
    let mut buffer = vec![0u64; 64 * 1024];
    loop {
        let mut needed = 0u32;
        let bytes = (buffer.len() * 8) as u32;
        let status = unsafe {
            NtQuerySystemInformation(SystemProcessInformation, buffer.as_mut_ptr().cast(), bytes, &mut needed)
        };
        if status.is_ok() {
            break;
        }
        if needed <= bytes {
            return None; // a failure other than "buffer too small"
        }
        buffer.resize(needed as usize / 8 + 8 * 1024, 0);
    }

    let mut offset = 0usize;
    loop {
        // SAFETY: the OS wrote a chain of entries into the buffer, each at
        // `offset` and linked by NextEntryOffset, the last one being 0.
        let entry = unsafe { &*buffer.as_ptr().cast::<u8>().add(offset).cast::<SYSTEM_PROCESS_INFORMATION>() };
        let name = &entry.ImageName;
        if !name.Buffer.is_null() {
            let units = unsafe { std::slice::from_raw_parts(name.Buffer.0, name.Length as usize / 2) };
            if String::from_utf16_lossy(units).eq_ignore_ascii_case("vmmemWSL") {
                return Some(entry.WorkingSetSize as u64);
            }
        }
        if entry.NextEntryOffset == 0 {
            return None;
        }
        offset += entry.NextEntryOffset as usize;
    }
}

fn run_wsl<const N: usize>(args: [&str; N]) -> Option<Vec<u8>> {
    Command::new("wsl.exe")
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()
        .and_then(|out| out.status.success().then_some(out.stdout))
}

/// `wsl.exe`'s own native output (e.g. `--list`) is UTF-16LE, optionally
/// with a BOM, when its stdout isn't a real console - a well-known quirk,
/// distinct from output produced *inside* a distro (plain UTF-8).
fn decode_wsl_output(bytes: &[u8]) -> String {
    let without_bom = bytes.strip_prefix(&[0xFF, 0xFE]).unwrap_or(bytes);
    if without_bom.len().is_multiple_of(2) && looks_like_utf16le(without_bom) {
        let units: Vec<u16> = without_bom
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| u16::from_le_bytes(pair))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

/// Heuristic: real UTF-16LE ASCII text has a `\0` in every odd byte
/// position. Guards against misdetecting genuinely UTF-8 output as UTF-16.
fn looks_like_utf16le(bytes: &[u8]) -> bool {
    !bytes.is_empty() && bytes.as_chunks::<2>().0.iter().take(16).all(|c| c[1] == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_utf16le_with_bom() {
        let mut bytes = vec![0xFF, 0xFE];
        for unit in "hi".encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(decode_wsl_output(&bytes), "hi");
    }

    #[test]
    fn decodes_utf16le_without_bom() {
        let bytes: Vec<u8> = "ok".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        assert_eq!(decode_wsl_output(&bytes), "ok");
    }

    #[test]
    fn falls_back_to_utf8_for_plain_text() {
        assert_eq!(decode_wsl_output(b"plain utf8 text"), "plain utf8 text");
    }
}
