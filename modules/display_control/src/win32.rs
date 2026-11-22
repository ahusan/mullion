use mullion_module_api::lock_or_recover;
use crate::model::{clean_description, MonitorInfo, Range};
use std::collections::HashMap;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use mullion_module_api::ModuleError;
use windows::core::BOOL;
use windows::Win32::Devices::Display::{
    DestroyPhysicalMonitors, GetMonitorBrightness, GetMonitorContrast,
    GetNumberOfPhysicalMonitorsFromHMONITOR, GetPhysicalMonitorsFromHMONITOR, SetMonitorBrightness,
    SetMonitorContrast, PHYSICAL_MONITOR,
};
use windows::Win32::Foundation::{HANDLE, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR};

/// DDC/CI is a real hardware round-trip (tens to hundreds of milliseconds,
/// not the sub-millisecond cost of this app's other data sources), so it's
/// never called from the UI thread. This poll interval only exists to pick
/// up changes made at a monitor's own physical buttons - our own slider
/// updates the cache immediately on a successful `Set*`, without waiting
/// for the next tick.
const POLL_INTERVAL: Duration = Duration::from_secs(5);

pub struct PollerHandle {
    command_tx: mpsc::Sender<Command>,
    join: Option<JoinHandle<()>>,
}

enum Command {
    SetBrightness(usize, u32),
    SetContrast(usize, u32),
    Stop,
}

impl PollerHandle {
    /// Fire-and-forget: applies on the worker thread, which owns every
    /// physical monitor handle and updates the shared cache on success.
    /// Not turned into a synchronous round-trip on purpose - see this
    /// module's top-level doc comment.
    pub fn set_brightness(&self, id: usize, value: u32) {
        let _ = self.command_tx.send(Command::SetBrightness(id, value));
    }

    pub fn set_contrast(&self, id: usize, value: u32) {
        let _ = self.command_tx.send(Command::SetContrast(id, value));
    }

    pub fn stop(mut self) {
        let _ = self.command_tx.send(Command::Stop);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

/// Spawns the background thread that owns every physical monitor handle,
/// polls brightness/contrast into `stats` every `POLL_INTERVAL`, and
/// applies `Set*` commands in between polls. Blocks until the initial
/// enumeration finishes (or fails), so a caller never observes a
/// half-started module.
pub fn spawn(stats: Arc<Mutex<Vec<MonitorInfo>>>) -> Result<PollerHandle, ModuleError> {
    let (command_tx, command_rx) = mpsc::channel::<Command>();
    let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
    let join = std::thread::spawn(move || run(stats, command_rx, ready_tx));

    match ready_rx.recv() {
        Ok(Ok(())) => Ok(PollerHandle {
            command_tx,
            join: Some(join),
        }),
        Ok(Err(reason)) => Err(ModuleError(reason)),
        Err(_) => Err(ModuleError(
            "display_control poller thread exited before starting".to_string(),
        )),
    }
}

fn run(
    stats: Arc<Mutex<Vec<MonitorInfo>>>,
    command_rx: mpsc::Receiver<Command>,
    ready_tx: mpsc::Sender<Result<(), String>>,
) {
    let (physical, connections) = match enumerate_physical_monitors() {
        Ok(found) => found,
        Err(e) => {
            let _ = ready_tx.send(Err(e.0));
            return;
        }
    };
    let names: Vec<String> = physical.iter().map(describe).collect();
    *lock_or_recover(&stats) = list(&physical, &names, &connections, &[]);
    let _ = ready_tx.send(Ok(()));

    loop {
        let first = match command_rx.recv_timeout(POLL_INTERVAL) {
            Ok(cmd) => cmd,
            Err(RecvTimeoutError::Timeout) => {
                let previous = lock_or_recover(&stats).clone();
                *lock_or_recover(&stats) = list(&physical, &names, &connections, &previous);
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => break,
        };

        // A slider drag fires many `changed` events, each queuing a
        // command far faster than DDC/CI can keep up - draining the whole
        // backlog and keeping only the latest value per (monitor, metric)
        // avoids slowly replaying every intermediate value after the user
        // has already let go, and keeps a queued Stop from being stuck
        // behind that backlog.
        let mut batch = vec![first];
        while let Ok(next) = command_rx.try_recv() {
            batch.push(next);
        }
        if batch.iter().any(|c| matches!(c, Command::Stop)) {
            break;
        }

        let mut latest_brightness: HashMap<usize, u32> = HashMap::new();
        let mut latest_contrast: HashMap<usize, u32> = HashMap::new();
        for cmd in batch {
            match cmd {
                Command::SetBrightness(id, value) => {
                    latest_brightness.insert(id, value);
                }
                Command::SetContrast(id, value) => {
                    latest_contrast.insert(id, value);
                }
                Command::Stop => unreachable!("handled above"),
            }
        }

        for (&id, &value) in &latest_brightness {
            apply(&physical, id, value, SetMonitorBrightness, "SetMonitorBrightness");
        }
        for (&id, &value) in &latest_contrast {
            apply(&physical, id, value, SetMonitorContrast, "SetMonitorContrast");
        }

        // Optimistic: reflect exactly what was just requested instead of
        // paying for another slow DDC/CI read-back right away. The next
        // periodic poll corrects this if the monitor clamped or rounded to
        // something else.
        let mut current = lock_or_recover(&stats);
        for m in current.iter_mut() {
            if let Some(&value) = latest_brightness.get(&m.id) {
                if let Some(range) = m.brightness.as_mut() {
                    range.current = value;
                }
            }
            if let Some(&value) = latest_contrast.get(&m.id) {
                if let Some(range) = m.contrast.as_mut() {
                    range.current = value;
                }
            }
        }
    }

    if !physical.is_empty() {
        unsafe {
            let _ = DestroyPhysicalMonitors(&physical);
        }
    }
}

type VcpSet = unsafe fn(HANDLE, u32) -> i32;

#[cfg_attr(not(debug_assertions), allow(unused_variables))]
fn apply(physical: &[PHYSICAL_MONITOR], id: usize, value: u32, set: VcpSet, name: &str) {
    let Some(monitor) = physical.get(id) else {
        return;
    };
    let ok = unsafe { set(monitor.hPhysicalMonitor, value) };
    if ok == 0 {
        #[cfg(debug_assertions)]
        eprintln!("display_control: {name} failed for monitor {id}");
    }
}

/// A single DDC/CI read occasionally fails transiently even on a monitor
/// that supports it (especially right after a write) - falling back to the
/// last known value on failure, rather than `None`, avoids the slider
/// flickering away and back on every hiccup. `previous` is empty on the
/// very first call, so a monitor that has never once answered correctly
/// still reports unavailable.
fn list(
    physical: &[PHYSICAL_MONITOR],
    names: &[String],
    connections: &[Option<String>],
    previous: &[MonitorInfo],
) -> Vec<MonitorInfo> {
    physical
        .iter()
        .enumerate()
        .map(|(id, monitor)| {
            let prev = previous.iter().find(|m| m.id == id);
            MonitorInfo {
                id,
                name: names[id].clone(),
                connection: connections[id].clone(),
                brightness: query_range(monitor.hPhysicalMonitor, GetMonitorBrightness)
                    .or_else(|| prev.and_then(|p| p.brightness)),
                contrast: query_range(monitor.hPhysicalMonitor, GetMonitorContrast)
                    .or_else(|| prev.and_then(|p| p.contrast)),
            }
        })
        .collect()
}

fn describe(monitor: &PHYSICAL_MONITOR) -> String {
    // Copies the (packed, possibly-misaligned) field out by value first -
    // taking a reference directly into a packed struct's field is UB.
    let raw: [u16; 128] = monitor.szPhysicalMonitorDescription;
    let len = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
    clean_description(&String::from_utf16_lossy(&raw[..len]))
}

/// `GetMonitorBrightness`/`GetMonitorContrast` share this exact signature -
/// passed in directly rather than duplicating this function per metric.
type VcpQuery = unsafe fn(HANDLE, *mut u32, *mut u32, *mut u32) -> i32;

fn query_range(handle: HANDLE, query: VcpQuery) -> Option<Range> {
    let mut min = 0u32;
    let mut current = 0u32;
    let mut max = 0u32;
    let ok = unsafe { query(handle, &mut min, &mut current, &mut max) };
    if ok == 0 {
        return None;
    }
    Some(Range { min, current, max })
}

/// Every physical monitor, with each one's connection label alongside (a
/// monitor shares its HMONITOR's connector).
type Enumerated = (Vec<PHYSICAL_MONITOR>, Vec<Option<String>>);

#[cfg_attr(not(debug_assertions), allow(unused_variables))]
fn enumerate_physical_monitors() -> Result<Enumerated, ModuleError> {
    let hmonitors = enumerate_hmonitors()?;
    let mut physical = Vec::new();
    let mut connections = Vec::new();
    for hmonitor in hmonitors {
        match physical_monitors_for(hmonitor) {
            Ok(mut monitors) => {
                let connection = connection_for(hmonitor);
                connections.extend(std::iter::repeat_n(connection, monitors.len()));
                physical.append(&mut monitors);
            }
            Err(e) => {
                #[cfg(debug_assertions)]
                eprintln!("display_control: skipping a display: {e}");
            }
        }
    }
    Ok((physical, connections))
}

/// "HDMI", "DisplayPort"…: matches the monitor's GDI device name
/// (`\\.\DISPLAY1`) against the active display-config paths' source names
/// and labels that path's output technology.
fn connection_for(hmonitor: HMONITOR) -> Option<String> {
    use windows::Win32::Devices::Display::{
        DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig,
        DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_MODE_INFO,
        DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME, QDC_ONLY_ACTIVE_PATHS,
    };
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFOEXW};

    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if !unsafe { GetMonitorInfoW(hmonitor, &mut info.monitorInfo) }.as_bool() {
        return None;
    }
    let device = info.szDevice;

    let (mut path_count, mut mode_count) = (0u32, 0u32);
    unsafe { GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count) }
        .ok()
        .ok()?;
    let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
    let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
    unsafe {
        QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut path_count,
            paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            None,
        )
    }
    .ok()
    .ok()?;
    paths.truncate(path_count as usize);

    paths.iter().find_map(|path| {
        let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
        source.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
        source.header.size = std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
        source.header.adapterId = path.sourceInfo.adapterId;
        source.header.id = path.sourceInfo.id;
        if unsafe { DisplayConfigGetDeviceInfo(&mut source.header) } != 0 {
            return None;
        }
        (source.viewGdiDeviceName == device).then(|| {
            crate::model::output_technology_label(path.targetInfo.outputTechnology.0)
                .map(str::to_string)
        })?
    })
}

unsafe extern "system" fn monitor_enum_proc(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let monitors = unsafe { &mut *(lparam.0 as *mut Vec<HMONITOR>) };
    monitors.push(hmonitor);
    BOOL(1)
}

fn enumerate_hmonitors() -> Result<Vec<HMONITOR>, ModuleError> {
    let mut monitors: Vec<HMONITOR> = Vec::new();
    let lparam = LPARAM(std::ptr::addr_of_mut!(monitors) as isize);
    let ok = unsafe { EnumDisplayMonitors(None, None, Some(monitor_enum_proc), lparam) };
    if !ok.as_bool() {
        return Err(ModuleError("EnumDisplayMonitors failed".to_string()));
    }
    Ok(monitors)
}

fn physical_monitors_for(hmonitor: HMONITOR) -> Result<Vec<PHYSICAL_MONITOR>, ModuleError> {
    let mut count = 0u32;
    unsafe { GetNumberOfPhysicalMonitorsFromHMONITOR(hmonitor, &mut count) }
        .map_err(|e| ModuleError(format!("GetNumberOfPhysicalMonitorsFromHMONITOR failed: {e}")))?;
    if count == 0 {
        return Ok(Vec::new());
    }

    let mut monitors = vec![PHYSICAL_MONITOR::default(); count as usize];
    unsafe { GetPhysicalMonitorsFromHMONITOR(hmonitor, &mut monitors) }
        .map_err(|e| ModuleError(format!("GetPhysicalMonitorsFromHMONITOR failed: {e}")))?;
    Ok(monitors)
}
