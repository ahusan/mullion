use crate::layout::{fit_preserving_aspect, Size};
use crate::mru::MruList;
use std::cell::RefCell;
use std::sync::mpsc;
use std::thread::JoinHandle;
use mullion_hotkeys::{Binding, HotkeyHandle, HotkeyManager};
use mullion_module_api::ModuleError;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmRegisterThumbnail, DwmUnregisterThumbnail, DwmUpdateThumbnailProperties,
    DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_VISIBLE,
};
use windows::Win32::Graphics::Gdi::{GetStockObject, DKGRAY_BRUSH, HBRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
#[cfg(debug_assertions)]
use windows::Win32::UI::WindowsAndMessaging::GetWindowTextW;
use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumWindows,
    GetForegroundWindow, GetMessageW, GetShellWindow, GetSystemMetrics, GetWindow,
    GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW, IsWindow, IsWindowVisible, KillTimer,
    LoadCursorW, PeekMessageW, PostThreadMessageW, RegisterClassW, SetForegroundWindow, SetTimer,
    ShowWindow, TranslateMessage, EVENT_SYSTEM_FOREGROUND, GWL_EXSTYLE, GW_OWNER, IDC_ARROW, MSG,
    PM_NOREMOVE, SM_CXSCREEN, SM_CYSCREEN, SW_HIDE, SW_SHOWNOACTIVATE, WINEVENT_OUTOFCONTEXT,
    WM_APP, WM_TIMER, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

#[cfg(debug_assertions)]
unsafe fn window_title(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let len = GetWindowTextW(hwnd, &mut buf).max(0) as usize;
    String::from_utf16_lossy(&buf[..len])
}

const OVERLAY_WIDTH: i32 = 360;
const OVERLAY_HEIGHT: i32 = 220;
const OVERLAY_MARGIN: i32 = 12;
const OVERLAY_DURATION_MS: u32 = 900;
const SWITCH_TIMER_ID: usize = 1;

/// Wakes the loop to drain a pending "switch to the next MRU window" request.
const WM_SWITCH_WAKE: u32 = WM_APP + 1;
/// Tells the loop to tear down and exit.
const WM_SWITCH_SHUTDOWN: u32 = WM_APP + 2;

struct SwitcherState {
    mru: MruList,
    /// How many steps deep into the MRU a switch press currently targets.
    /// Advances on every press so repeated taps walk further into history
    /// instead of always landing on the same entry; resets to 0 only on a
    /// *genuine* external foreground change (see `expected_self_activation`).
    cycle_offset: usize,
    /// Set right before this module calls `SetForegroundWindow` itself, so
    /// `win_event_proc` can tell "the user just switched windows" apart from
    /// "our own switch action just landed" - the latter must not re-promote
    /// the target (which would collapse cycling into a 2-window toggle) or
    /// reset `cycle_offset` (which would abandon the in-progress cycle).
    expected_self_activation: Option<isize>,
}

impl SwitcherState {
    fn new() -> Self {
        Self {
            mru: MruList::new(),
            cycle_offset: 0,
            expected_self_activation: None,
        }
    }
}

thread_local! {
    static STATE: RefCell<SwitcherState> = RefCell::new(SwitcherState::new());
}

pub struct SwitcherHandle {
    thread_id: u32,
    join: Option<JoinHandle<()>>,
    // Never read directly - keeping it alive is what keeps the hotkey registered.
    #[allow(dead_code)]
    hotkey: HotkeyHandle,
}

impl SwitcherHandle {
    pub fn stop(mut self) {
        unsafe {
            let _ = PostThreadMessageW(
                self.thread_id,
                WM_SWITCH_SHUTDOWN,
                WPARAM(0),
                windows::Win32::Foundation::LPARAM(0),
            );
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

pub fn spawn(hotkeys: &HotkeyManager, binding: Binding) -> Result<SwitcherHandle, ModuleError> {
    let (switch_tx, switch_rx) = mpsc::channel::<()>();
    let (ready_tx, ready_rx) = mpsc::channel::<Result<u32, String>>();
    let join = std::thread::spawn(move || unsafe { run(switch_rx, ready_tx) });

    let thread_id = match ready_rx.recv() {
        Ok(Ok(id)) => id,
        Ok(Err(reason)) => return Err(ModuleError(reason)),
        Err(_) => {
            return Err(ModuleError(
                "switcher worker thread exited before starting".to_string(),
            ))
        }
    };

    let hotkey = hotkeys.register(binding.modifiers, binding.vkey, move || {
        let _ = switch_tx.send(());
        unsafe {
            let _ = PostThreadMessageW(
                thread_id,
                WM_SWITCH_WAKE,
                WPARAM(0),
                windows::Win32::Foundation::LPARAM(0),
            );
        }
    })?;

    Ok(SwitcherHandle {
        thread_id,
        join: Some(join),
        hotkey,
    })
}

unsafe fn run(switch_rx: mpsc::Receiver<()>, ready_tx: mpsc::Sender<Result<u32, String>>) {
    let mut priming_msg = MSG::default();
    let _ = PeekMessageW(&mut priming_msg, None, 0, 0, PM_NOREMOVE);

    let class_name: Vec<u16> = "MullionSwitcherOverlay\0".encode_utf16().collect();
    let hinstance = match GetModuleHandleW(PCWSTR::null()) {
        Ok(module) => module.into(),
        Err(e) => {
            let _ = ready_tx.send(Err(format!("GetModuleHandleW failed: {e}")));
            return;
        }
    };

    // Without an explicit cursor, the window class defaults to none, which
    // leaves whatever cursor (e.g. a lingering "busy" spinner) was last
    // active rather than showing a normal arrow when hovered.
    let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();

    let window_class = WNDCLASSW {
        lpfnWndProc: Some(overlay_wndproc),
        hInstance: hinstance,
        lpszClassName: PCWSTR(class_name.as_ptr()),
        hCursor: cursor,
        hbrBackground: HBRUSH(GetStockObject(DKGRAY_BRUSH).0),
        ..Default::default()
    };
    RegisterClassW(&window_class);

    let screen_width = GetSystemMetrics(SM_CXSCREEN);
    let screen_height = GetSystemMetrics(SM_CYSCREEN);

    let overlay = match CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        PCWSTR(class_name.as_ptr()),
        PCWSTR::null(),
        WS_POPUP,
        (screen_width - OVERLAY_WIDTH) / 2,
        (screen_height - OVERLAY_HEIGHT) / 2,
        OVERLAY_WIDTH,
        OVERLAY_HEIGHT,
        None,
        None,
        Some(hinstance),
        None,
    ) {
        Ok(hwnd) => hwnd,
        Err(e) => {
            let _ = ready_tx.send(Err(format!("CreateWindowExW failed: {e}")));
            return;
        }
    };

    let hook = SetWinEventHook(
        EVENT_SYSTEM_FOREGROUND,
        EVENT_SYSTEM_FOREGROUND,
        None,
        Some(win_event_proc),
        0,
        0,
        WINEVENT_OUTOFCONTEXT,
    );

    let mut initial: Vec<isize> = Vec::new();
    let _ = EnumWindows(
        Some(enum_windows_callback),
        LPARAM(std::ptr::addr_of_mut!(initial) as isize),
    );
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.mru.seed(initial);
        let foreground = GetForegroundWindow();
        if is_switchable(foreground) {
            state.mru.promote(foreground.0 as isize);
        }
        #[cfg(debug_assertions)]
        {
            eprintln!("switcher: initial tracked windows:");
            for id in state.mru.debug_entries() {
                eprintln!("  - \"{}\"", window_title(HWND(id as *mut _)));
            }
        }
    });

    let _ = ready_tx.send(Ok(GetCurrentThreadId()));

    let mut active_thumbnail: Option<isize> = None;
    let mut pending_target: Option<isize> = None;
    // SetTimer(hwnd=None, ...) creates a thread-associated timer, for which
    // Windows does not guarantee the ID it hands back matches the nIDEvent
    // you requested - the actual WM_TIMER's wParam only ever matches
    // whatever SetTimer's *return value* was, so that's what we track here.
    let mut active_timer: Option<usize> = None;
    let mut msg = MSG::default();

    loop {
        let got_message = GetMessageW(&mut msg, None, 0, 0);
        if !got_message.as_bool() {
            break;
        }

        match msg.message {
            WM_SWITCH_WAKE => {
                while switch_rx.try_recv().is_ok() {
                    #[cfg(debug_assertions)]
                    STATE.with(|state| {
                        let state = state.borrow();
                        eprintln!(
                            "switcher: press (cycle_offset={}), tracked windows:",
                            state.cycle_offset
                        );
                        for id in state.mru.debug_entries() {
                            eprintln!("  - \"{}\"", window_title(HWND(id as *mut _)));
                        }
                    });

                    let target = STATE.with(|state| {
                        let mut state = state.borrow_mut();
                        let offset = state.cycle_offset;
                        state
                            .mru
                            .nth_target(offset, |id| IsWindow(Some(HWND(id as *mut _))).as_bool())
                    });
                    let Some(target_id) = target else { continue };

                    STATE.with(|state| {
                        let mut state = state.borrow_mut();
                        state.expected_self_activation = Some(target_id);
                        state.cycle_offset += 1;
                    });

                    #[cfg(debug_assertions)]
                    eprintln!(
                        "switcher: switching to \"{}\"",
                        window_title(HWND(target_id as *mut _))
                    );

                    if let Some(old) = active_thumbnail.take() {
                        let _ = DwmUnregisterThumbnail(old);
                    }
                    let target_hwnd = HWND(target_id as *mut _);
                    if let Ok(thumbnail) = DwmRegisterThumbnail(overlay, target_hwnd) {
                        // DWM stretches the source to exactly fill rcDestination -
                        // compute an aspect-preserving fit within the available
                        // area instead of just handing it the full area, or a
                        // source window with a different aspect ratio renders
                        // visibly skewed.
                        let mut source_rect = RECT::default();
                        let source_size = if GetWindowRect(target_hwnd, &mut source_rect).is_ok() {
                            Size {
                                width: source_rect.right - source_rect.left,
                                height: source_rect.bottom - source_rect.top,
                            }
                        } else {
                            Size {
                                width: OVERLAY_WIDTH - 2 * OVERLAY_MARGIN,
                                height: OVERLAY_HEIGHT - 2 * OVERLAY_MARGIN,
                            }
                        };
                        let available = Size {
                            width: OVERLAY_WIDTH - 2 * OVERLAY_MARGIN,
                            height: OVERLAY_HEIGHT - 2 * OVERLAY_MARGIN,
                        };
                        let fit = fit_preserving_aspect(available, source_size);

                        let props = DWM_THUMBNAIL_PROPERTIES {
                            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY,
                            rcDestination: RECT {
                                left: OVERLAY_MARGIN + fit.x,
                                top: OVERLAY_MARGIN + fit.y,
                                right: OVERLAY_MARGIN + fit.x + fit.width,
                                bottom: OVERLAY_MARGIN + fit.y + fit.height,
                            },
                            opacity: 255,
                            fVisible: true.into(),
                            ..Default::default()
                        };
                        let _ = DwmUpdateThumbnailProperties(thumbnail, &props);
                        let _ = ShowWindow(overlay, SW_SHOWNOACTIVATE);
                        if let Some(old_timer) = active_timer.take() {
                            let _ = KillTimer(None, old_timer);
                        }
                        active_thumbnail = Some(thumbnail);
                        pending_target = Some(target_id);
                        active_timer =
                            Some(SetTimer(None, SWITCH_TIMER_ID, OVERLAY_DURATION_MS, None));
                    }
                }
            }
            WM_TIMER if Some(msg.wParam.0) == active_timer => {
                if let Some(timer) = active_timer.take() {
                    let _ = KillTimer(None, timer);
                }
                if let Some(thumbnail) = active_thumbnail.take() {
                    let _ = DwmUnregisterThumbnail(thumbnail);
                }
                let _ = ShowWindow(overlay, SW_HIDE);
                if let Some(target_id) = pending_target.take() {
                    let target_hwnd = HWND(target_id as *mut _);
                    #[cfg(debug_assertions)]
                    eprintln!("switcher: activating \"{}\"", window_title(target_hwnd));
                    let _ = SetForegroundWindow(target_hwnd);
                }
            }
            WM_SWITCH_SHUTDOWN => break,
            _ => {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    if let Some(thumbnail) = active_thumbnail {
        let _ = DwmUnregisterThumbnail(thumbnail);
    }
    let _ = UnhookWinEvent(hook);
    let _ = DestroyWindow(overlay);
}

unsafe extern "system" fn overlay_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

#[cfg_attr(not(debug_assertions), allow(unused_variables))]
unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    if !is_switchable(hwnd) {
        return;
    }
    let id = hwnd.0 as isize;

    let is_self_triggered = STATE.with(|state| {
        let mut state = state.borrow_mut();
        if state.expected_self_activation == Some(id) {
            state.expected_self_activation = None;
            true
        } else {
            state.mru.promote(id);
            state.cycle_offset = 0;
            false
        }
    });

    #[cfg(debug_assertions)]
    if !is_self_triggered {
        eprintln!("switcher: foreground -> \"{}\"", window_title(hwnd));
    }
}

unsafe extern "system" fn enum_windows_callback(hwnd: HWND, lparam: LPARAM) -> windows::core::BOOL {
    let ids = &mut *(lparam.0 as *mut Vec<isize>);
    if is_switchable(hwnd) {
        ids.push(hwnd.0 as isize);
    }
    true.into()
}

/// The standard alt-tab-style heuristic: visible, titled, not a tool window,
/// not owned by another window (dialogs/popups), and not the shell/desktop
/// window itself.
unsafe fn is_switchable(hwnd: HWND) -> bool {
    if hwnd.0.is_null() || hwnd == GetShellWindow() {
        return false;
    }
    if !IsWindowVisible(hwnd).as_bool() {
        return false;
    }
    // Mullion's own windows are skipped, and before any title call: reading
    // the title of a window on Mullion's UI thread sends that thread a
    // message, and the UI thread may be blocked in `spawn` or `stop` waiting
    // for this one - a deadlock that hung the app when the switcher was
    // turned on from Settings.
    let mut owner_pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut owner_pid));
    if owner_pid == GetCurrentProcessId() {
        return false;
    }
    if GetWindowTextLengthW(hwnd) == 0 {
        return false;
    }
    let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
    if ex_style & WS_EX_TOOLWINDOW.0 != 0 {
        return false;
    }
    GetWindow(hwnd, GW_OWNER).is_err()
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::w;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
    };

    /// Turning the switcher on from Settings hung Mullion: the worker read
    /// the title of the open Settings window, which sends a message to the
    /// UI thread - the thread blocked in `spawn` waiting for that worker.
    #[test]
    fn mullions_own_windows_are_never_switchable() {
        unsafe {
            let own = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("Mullion Settings"),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                0,
                0,
                200,
                100,
                None,
                None,
                None,
                None,
            )
            .expect("create a test window");
            let switchable = is_switchable(own);
            let _ = DestroyWindow(own);
            assert!(!switchable, "a window this process owns must be skipped before any title call");
        }
    }
}
