//! Frosted-glass panel backdrop: DWM draws acrylic behind a see-through
//! Slint window. Falls back to a solid panel wherever that isn't possible.

/// `value` is the `EnableTransparency` DWORD from the Personalize key.
/// Windows treats a missing value as on.
pub fn transparency_enabled_from(value: Option<u32>) -> bool {
    value != Some(0)
}

/// Whether "Transparency effects" is on in Windows' colour settings.
#[cfg(windows)]
pub fn transparency_enabled() -> bool {
    use windows::core::w;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let mut value = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("EnableTransparency"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut core::ffi::c_void),
            Some(&mut size),
        )
    };
    transparency_enabled_from(status.is_ok().then_some(value))
}

/// winit keeps the system-menu styles on a frameless window, and puts them
/// back each time the window is shown; once the frame is extended over the
/// client area, DWM would draw minimise, maximise and close buttons over
/// the panel. Call on every show.
#[cfg(windows)]
pub fn strip_caption_buttons(hwnd: windows::Win32::Foundation::HWND) {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_STYLE, SWP_FRAMECHANGED,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WS_MAXIMIZEBOX, WS_MINIMIZEBOX,
        WS_SYSMENU,
    };
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let without = style & !((WS_SYSMENU.0 | WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0) as isize);
        if without != style {
            SetWindowLongPtrW(hwnd, GWL_STYLE, without);
            let flags = SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
            let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, flags);
        }
    }
}

/// Asks DWM for a dark, rounded acrylic backdrop behind `hwnd`. Returns
/// true only if the backdrop itself was accepted (Windows 11 22H2+); the
/// other calls are best-effort. The frameless panel also needs
/// `strip_caption_buttons`; framed windows keep theirs.
#[cfg(windows)]
pub fn apply(hwnd: windows::Win32::Foundation::HWND) -> bool {
    use windows::Win32::Graphics::Dwm::{
        DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMSBT_TRANSIENTWINDOW,
        DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DWMWINDOWATTRIBUTE,
    };
    use windows::Win32::UI::Controls::MARGINS;

    fn set<T>(hwnd: windows::Win32::Foundation::HWND, attr: DWMWINDOWATTRIBUTE, value: T) -> bool {
        unsafe {
            DwmSetWindowAttribute(
                hwnd,
                attr,
                &value as *const T as *const core::ffi::c_void,
                std::mem::size_of::<T>() as u32,
            )
        }
        .is_ok()
    }

    set(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, windows::core::BOOL::from(true));
    set(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND);
    let margins = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
    let _ = unsafe { DwmExtendFrameIntoClientArea(hwnd, &margins) };
    let ok = set(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_TRANSIENTWINDOW);
    if !ok {
        mullion_module_api::diagnostics::log("glass: DWM backdrop not available, using the solid panel");
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transparency_is_on_unless_windows_says_zero() {
        assert!(transparency_enabled_from(None), "missing key = Windows default, on");
        assert!(transparency_enabled_from(Some(1)));
        assert!(!transparency_enabled_from(Some(0)));
    }
}
