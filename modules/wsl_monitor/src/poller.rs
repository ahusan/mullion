use crate::stats::{
    cpu_percent, parse_df_output, parse_proc_meminfo, parse_proc_stat, parse_wsl_list, CpuTimes,
};
use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

/// Opt-in only (see settings::ModuleToggles default), and real per-poll
/// overhead (one `wsl.exe` process per running distro every cycle) - so
/// this stays on the slower end of the plan's suggested 2-5s range.
const POLL_INTERVAL: Duration = Duration::from_secs(3);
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
    pub ram_total_kb: u64,
    pub disk_used_bytes: u64,
    pub disk_total_bytes: u64,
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

/// Takes the snapshot lock, recovering it if a previous holder panicked.
///
/// The alternative - `.unwrap()` - escalates one transient panic into a
/// permanent outage: the mutex stays poisoned, so every later dashboard
/// refresh panics on the UI thread too. The value behind it is a plain
/// cached snapshot with no invariant that a panic could leave half-applied,
/// so taking it back is safe; a stale or empty reading beats killing the app.
pub fn lock_stats(stats: &Mutex<Vec<DistroStats>>) -> MutexGuard<'_, Vec<DistroStats>> {
    stats.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn spawn(stats: Arc<Mutex<Vec<DistroStats>>>) -> PollerHandle {
    let (stop_tx, stop_rx) = mpsc::channel::<()>();
    let join = std::thread::spawn(move || run(stats, stop_rx));
    PollerHandle {
        stop_tx,
        join: Some(join),
    }
}

fn run(stats: Arc<Mutex<Vec<DistroStats>>>, stop_rx: mpsc::Receiver<()>) {
    let mut previous_cpu: HashMap<String, CpuTimes> = HashMap::new();

    loop {
        let snapshot = poll_once(&mut previous_cpu);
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
        *lock_stats(&stats) = snapshot;

        match stop_rx.recv_timeout(POLL_INTERVAL) {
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
        ram_total_kb: mem.total_kb,
        disk_used_bytes: disk.used_bytes,
        disk_total_bytes: disk.total_bytes,
    })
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
