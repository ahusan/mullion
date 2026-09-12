//! Keeps exactly one copy of the app alive per logged-in user.
//!
//! Without this, a second launch (autostart racing a manual start, or just a
//! double-click on an app that lives in the tray rather than the taskbar)
//! produces two tray icons, two sets of pollers, and a second
//! `RegisterHotKey` that silently loses to the first - leaving hotkeys
//! apparently dead.
//!
//! The second instance hands off instead of exiting silently: it signals a
//! named event and quits, and the running instance opens its panel. That
//! makes re-launching the app behave like clicking the tray icon, which is
//! what someone who forgot it was already running actually wants.
//!
//! Deliberately an event rather than a broadcast window message - the
//! running instance can check it from the timer it already runs, with no
//! window procedure to subclass. Same reasoning as the dismiss timer in
//! `main.rs`.

/// Held for the process's lifetime; dropping it releases the claim.
pub struct InstanceGuard {
    #[cfg(windows)]
    _mutex: win32::OwnedHandle,
    #[cfg(windows)]
    show_event: win32::OwnedHandle,
}

pub enum Claim {
    /// This process is the only instance, and owns the guard.
    Acquired(InstanceGuard),
    /// Another instance is already running and has been asked to show its
    /// panel. The caller should exit immediately.
    AlreadyRunning,
}

#[cfg(windows)]
pub fn claim() -> Claim {
    win32::claim()
}

#[cfg(not(windows))]
pub fn claim() -> Claim {
    Claim::Acquired(InstanceGuard {})
}

impl InstanceGuard {
    /// True if another launch asked us to surface the panel since the last
    /// check. Auto-resets, so each request is reported exactly once.
    #[cfg(windows)]
    pub fn take_show_request(&self) -> bool {
        win32::event_is_signalled(&self.show_event)
    }

    #[cfg(not(windows))]
    pub fn take_show_request(&self) -> bool {
        false
    }
}

#[cfg(windows)]
mod win32 {
    use super::{Claim, InstanceGuard};
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, HANDLE, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{
        CreateEventW, CreateMutexW, OpenEventW, SetEvent, WaitForSingleObject, EVENT_MODIFY_STATE,
    };

    /// `Local\` scopes both objects to the current logon session, so two
    /// different users on the same machine each get their own instance
    /// rather than blocking each other.
    const MUTEX_NAME: &str = r"Local\Mullion.SingleInstance";
    const SHOW_EVENT_NAME: &str = r"Local\Mullion.ShowPanel";

    /// A `HANDLE` that closes itself. The mutex claim has to outlive
    /// `claim()` for the whole run, so its lifetime is tied to a value
    /// rather than left to a stray `CloseHandle` call.
    pub struct OwnedHandle(HANDLE);

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            // `fallback_guard` parks a null handle here when the OS refused
            // us one; closing that is invalid and raises under a debugger.
            if self.0.is_invalid() {
                return;
            }
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn claim() -> Claim {
        let name = wide(MUTEX_NAME);
        let mutex = unsafe { CreateMutexW(None, true, PCWSTR(name.as_ptr())) };

        // `CreateMutexW` succeeds either way when the name already exists -
        // only the last error distinguishes "we created it" from "we opened
        // someone else's", so it must be read before any other call.
        let already_running = mutex.is_ok()
            && unsafe { windows::Win32::Foundation::GetLastError() } == ERROR_ALREADY_EXISTS;

        let mutex = match mutex {
            Ok(handle) => OwnedHandle(handle),
            // Without a working mutex we can't tell whether we're alone.
            // Starting anyway beats refusing to launch at all.
            Err(_) => return Claim::Acquired(fallback_guard()),
        };

        if already_running {
            signal_existing_instance();
            return Claim::AlreadyRunning;
        }

        let event_name = wide(SHOW_EVENT_NAME);
        // Auto-reset: waiting on it consumes the signal, so each launch is
        // reported to the running instance exactly once.
        let show_event = match unsafe {
            CreateEventW(None, false, false, PCWSTR(event_name.as_ptr()))
        } {
            Ok(handle) => OwnedHandle(handle),
            Err(_) => return Claim::Acquired(fallback_guard()),
        };

        Claim::Acquired(InstanceGuard {
            _mutex: mutex,
            show_event,
        })
    }

    /// Best-effort nudge; a failure here just means the already-running copy
    /// stays in the tray without opening, which is not worth reporting.
    fn signal_existing_instance() {
        let name = wide(SHOW_EVENT_NAME);
        unsafe {
            if let Ok(handle) = OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(name.as_ptr())) {
                let _ = SetEvent(handle);
                let _ = CloseHandle(handle);
            }
        }
    }

    pub fn event_is_signalled(event: &OwnedHandle) -> bool {
        unsafe { WaitForSingleObject(event.0, 0) == WAIT_OBJECT_0 }
    }

    /// Used only when the OS refuses us a mutex or event. The app runs
    /// normally; it just can't detect or accept a second launch.
    fn fallback_guard() -> InstanceGuard {
        InstanceGuard {
            _mutex: OwnedHandle(HANDLE::default()),
            show_event: OwnedHandle(HANDLE::default()),
        }
    }
}
