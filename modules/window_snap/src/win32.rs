use crate::zones::{Rect, SnapZone};
use mullion_hotkeys::{Binding, HotkeyHandle, HotkeyManager};
use mullion_module_api::ModuleError;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, IsZoomed, SetWindowPos, ShowWindow, SWP_NOACTIVATE, SWP_NOZORDER,
    SW_RESTORE,
};

/// Registers all four snap hotkeys. A single combo already taken by another
/// app is logged and skipped rather than failing the whole module - only
/// erroring out if every registration failed.
pub fn register_all(
    manager: &HotkeyManager,
    bindings: [(Binding, SnapZone); 4],
) -> Result<Vec<HotkeyHandle>, ModuleError> {
    let mut handles = Vec::new();
    let mut failures = Vec::new();

    for (binding, zone) in bindings {
        match manager.register(binding.modifiers, binding.vkey, move || {
            snap_foreground_window(zone)
        }) {
            Ok(handle) => handles.push(handle),
            Err(e) => failures.push(e.0),
        }
    }

    if handles.is_empty() && !failures.is_empty() {
        return Err(ModuleError(format!(
            "failed to register any window_snap hotkeys: {}",
            failures.join("; ")
        )));
    }
    for failure in &failures {
        mullion_module_api::diagnostics::log(&format!("window_snap: {failure}"));
    }
    Ok(handles)
}

fn snap_foreground_window(zone: SnapZone) {
    unsafe {
        let hwnd = GetForegroundWindow();

        if IsZoomed(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }

        let Some(work_area) = monitor_work_area(hwnd) else {
            return;
        };
        let target = zone.target_rect(work_area);

        let _ = SetWindowPos(
            hwnd,
            None,
            target.x,
            target.y,
            target.width,
            target.height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

unsafe fn monitor_work_area(hwnd: HWND) -> Option<Rect> {
    let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !GetMonitorInfoW(monitor, &mut info).as_bool() {
        return None;
    }
    let work = info.rcWork;
    Some(Rect {
        x: work.left,
        y: work.top,
        width: work.right - work.left,
        height: work.bottom - work.top,
    })
}
