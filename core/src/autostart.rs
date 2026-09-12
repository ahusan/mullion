//! "Start Mullion when I sign in", via the per-user Run key.
//!
//! `HKCU\...\CurrentVersion\Run` rather than a scheduled task or the
//! per-machine `HKLM` equivalent: it needs no elevation, so both this
//! toggle and the installer's checkbox work without a UAC prompt, and it is
//! removed cleanly when the user uninstalls.
//!
//! The installer writes the same value, so the Settings checkbox and the
//! installer option are two views of one piece of state - reading the key
//! rather than caching the answer in `config.toml` is what keeps them from
//! disagreeing.

/// Value name under the Run key. Shared with `installer/nsis/mullion.nsi`;
/// changing it here means changing it there too.
pub const RUN_VALUE_NAME: &str = "Mullion";

#[cfg(windows)]
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// Whether this executable is currently registered to start at sign-in.
///
/// Compares against the running exe's own path, so a stale entry left by a
/// copy that was moved or deleted reads as "off" - which is the honest
/// answer, since that entry won't start *this* build.
#[cfg(windows)]
pub fn is_enabled() -> bool {
    let Some(expected) = command_line() else {
        return false;
    };
    win32::read_run_value()
        .map(|current| current.eq_ignore_ascii_case(&expected))
        .unwrap_or(false)
}

#[cfg(not(windows))]
pub fn is_enabled() -> bool {
    false
}

#[cfg(windows)]
pub fn set_enabled(enabled: bool) -> Result<(), String> {
    if enabled {
        let command = command_line().ok_or_else(|| "cannot locate this executable".to_string())?;
        win32::write_run_value(&command)
    } else {
        win32::delete_run_value()
    }
}

#[cfg(not(windows))]
pub fn set_enabled(_enabled: bool) -> Result<(), String> {
    Ok(())
}

/// The exe's own path, quoted. Quoting matters: the default install path
/// (`%LOCALAPPDATA%\Programs\Mullion`) is fine, but a user who moves the app
/// somewhere with a space in the name gets a silently broken autostart
/// entry otherwise.
#[cfg(windows)]
fn command_line() -> Option<String> {
    let path = std::env::current_exe().ok()?;
    Some(format!("\"{}\"", path.display()))
}

#[cfg(windows)]
mod win32 {
    use super::{RUN_KEY, RUN_VALUE_NAME};
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
        HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_SZ,
    };

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    struct OpenKey(HKEY);

    impl Drop for OpenKey {
        fn drop(&mut self) {
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }

    fn open(access: windows::Win32::System::Registry::REG_SAM_FLAGS) -> Option<OpenKey> {
        let path = wide(RUN_KEY);
        let mut key = HKEY::default();
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(path.as_ptr()),
                Some(0),
                access,
                &mut key,
            )
        };
        status.is_ok().then_some(OpenKey(key))
    }

    pub fn read_run_value() -> Option<String> {
        let key = open(KEY_READ)?;
        let name = wide(RUN_VALUE_NAME);

        let mut size: u32 = 0;
        let status = unsafe {
            RegQueryValueExW(
                key.0,
                PCWSTR(name.as_ptr()),
                None,
                None,
                None,
                Some(&mut size),
            )
        };
        if status.is_err() || size == 0 {
            return None;
        }

        let mut buffer = vec![0u8; size as usize];
        let status = unsafe {
            RegQueryValueExW(
                key.0,
                PCWSTR(name.as_ptr()),
                None,
                None,
                Some(buffer.as_mut_ptr()),
                Some(&mut size),
            )
        };
        if status.is_err() {
            return None;
        }

        // The stored value is UTF-16 and includes its NUL terminator, which
        // must not survive into the comparison against our own path.
        let words: Vec<u16> = buffer
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| u16::from_ne_bytes(pair))
            .collect();
        let end = words.iter().position(|&c| c == 0).unwrap_or(words.len());
        Some(String::from_utf16_lossy(&words[..end]))
    }

    pub fn write_run_value(command: &str) -> Result<(), String> {
        let key = open(KEY_WRITE).ok_or_else(|| "cannot open the Run key for writing".to_string())?;
        let name = wide(RUN_VALUE_NAME);
        let value = wide(command);
        let bytes = unsafe {
            std::slice::from_raw_parts(value.as_ptr().cast::<u8>(), std::mem::size_of_val(&value[..]))
        };

        unsafe { RegSetValueExW(key.0, PCWSTR(name.as_ptr()), None, REG_SZ, Some(bytes)) }
            .ok()
            .map_err(|e| format!("could not enable autostart: {e}"))
    }

    pub fn delete_run_value() -> Result<(), String> {
        let Some(key) = open(KEY_WRITE) else {
            // No Run key at all means nothing to remove.
            return Ok(());
        };
        let name = wide(RUN_VALUE_NAME);
        let status = unsafe { RegDeleteValueW(key.0, PCWSTR(name.as_ptr())) };
        if status.is_ok() || status == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            Err(format!("could not disable autostart: {status:?}"))
        }
    }
}
