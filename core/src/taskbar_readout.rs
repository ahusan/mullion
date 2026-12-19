//! Live numbers drawn into their own tray icons, so CPU, RAM and GPU
//! temperature sit on the taskbar next to the clock and can be read at a
//! glance while another app has the screen.

use sys_monitor::SystemStats;

/// Stats that fit in a tray icon, in Settings' display order and the order
/// the icons are added. Network and disk don't: their numbers need units.
pub const READOUTS: &[(&str, &str)] = &[
    ("cpu", "CPU usage"),
    ("ram", "RAM usage"),
    ("gpu", "GPU temperature"),
];

/// What one icon shows: a few characters drawn into the icon, and its
/// hover tooltip, which names the stat the bare number belongs to.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub text: String,
    pub tooltip: String,
}

/// `None` stats (no sample yet) and a GPU with no temperature sensor show a
/// dash rather than a stale or made-up number.
pub fn reading(key: &str, stats: Option<&SystemStats>) -> Reading {
    let (name, value) = match key {
        "cpu" => ("CPU", stats.map(|s| (format!("{:.0}", s.cpu_percent), "%"))),
        "ram" => ("RAM", stats.map(|s| (format!("{:.0}", s.ram_percent), "%"))),
        "gpu" => (
            "GPU",
            stats
                .filter(|s| s.gpu.temp_c > 0.0)
                .map(|s| (format!("{:.0}\u{b0}", s.gpu.temp_c), "C")),
        ),
        _ => ("", None),
    };
    match value {
        Some((text, unit)) => Reading { tooltip: format!("{name} {text}{unit}"), text },
        None => Reading { text: "\u{2013}".into(), tooltip: format!("{name} \u{2013} no reading") },
    }
}

/// Each stat's digit colour, so the bare numbers can be told apart, and
/// the dot beside its toggle in Settings: Okabe-Ito sky blue, reddish
/// purple and orange, which stay distinct under the common
/// colour-blindnesses. Light taskbars get darker shades of the same three
/// for contrast.
pub fn ink(key: &str, light_taskbar: bool) -> [u8; 3] {
    match (key, light_taskbar) {
        ("cpu", false) => [0x56, 0xb4, 0xe9],
        ("cpu", true) => [0x00, 0x62, 0x9b],
        ("ram", false) => [0xcc, 0x79, 0xa7],
        ("ram", true) => [0x9c, 0x3d, 0x74],
        ("gpu", false) => [0xe6, 0x9f, 0x00],
        ("gpu", true) => [0xa8, 0x50, 0x00],
        (_, false) => [0xff; 3],
        (_, true) => [0x1a; 3],
    }
}

/// `{GUID}\rest` into the GUID (braces kept) and the rest; `None` for a
/// plain path.
pub fn split_known_folder(path: &str) -> Option<(&str, &str)> {
    let close = path.strip_prefix('{')?.find('}')? + 1;
    let rest = path[close + 1..].strip_prefix('\\')?;
    Some((&path[..=close], rest))
}

#[cfg(windows)]
pub use win32::Icons;

#[cfg(windows)]
mod win32 {
    use windows::core::{w, PCWSTR, PWSTR};
    use windows::Win32::System::Com::{CLSIDFromString, CoTaskMemFree};
    use windows::Win32::UI::Shell::{SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject,
        GetTextExtentPoint32W, SelectObject, SetBkMode, SetTextAlign, SetTextColor, TextOutW,
        ANTIALIASED_QUALITY, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CLIP_DEFAULT_PRECIS,
        DEFAULT_CHARSET, DIB_RGB_COLORS, FW_BOLD, HFONT, OUT_TT_PRECIS, TA_BASELINE, TA_CENTER,
        TRANSPARENT,
    };
    use windows::Win32::Foundation::{COLORREF, SIZE};
    use windows::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, RegSetKeyValueW, HKEY,
        HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_DWORD, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSMICON};

    use super::{ink, reading, Reading, READOUTS};
    use std::time::{Duration, Instant};
    use sys_monitor::SystemStats;

    /// How long after an icon appears to keep looking for its registry
    /// entry, which Explorer writes a moment after the icon is added.
    const PROMOTE_WINDOW: Duration = Duration::from_secs(10);

    struct Slot {
        key: &'static str,
        icon: tray_icon::TrayIcon,
        visible: bool,
        drawn: Option<(Reading, bool)>,
    }

    /// One tray icon per entry in `READOUTS`, created once at startup and
    /// shown or hidden from then on rather than re-created. Re-creating
    /// would give each icon a new id, which Windows treats as a brand-new
    /// icon and puts back in the overflow.
    pub struct Icons {
        slots: Vec<Slot>,
        promote_until: Instant,
        /// Off while Mullion's hover card is up, which replaces them.
        tips: bool,
    }

    impl Default for Icons {
        fn default() -> Self {
            Self::new()
        }
    }

    impl Icons {
        pub fn new() -> Self {
            let slots = READOUTS
                .iter()
                .filter_map(|&(key, _)| {
                    let icon = tray_icon::TrayIconBuilder::new()
                        .with_icon(render("\u{2013}", ink(key, light_taskbar())))
                        .build()
                        .ok()?;
                    let _ = icon.set_visible(false);
                    Some(Slot { key, icon, visible: false, drawn: None })
                })
                .collect();
            Self { slots, promote_until: Instant::now() + PROMOTE_WINDOW, tips: true }
        }

        /// Shows the enabled readouts with fresh numbers and hides the
        /// rest, or all of them while System Monitor is off. Redraws only
        /// when a number or the taskbar's light/dark mode changed.
        pub fn update(&mut self, enabled: &[String], monitor_on: bool, stats: Option<&SystemStats>) {
            let light = light_taskbar();
            for slot in &mut self.slots {
                let show = monitor_on && enabled.iter().any(|k| k == slot.key);
                if show != slot.visible {
                    let _ = slot.icon.set_visible(show);
                    slot.visible = show;
                    if show {
                        self.promote_until = Instant::now() + PROMOTE_WINDOW;
                    }
                }
                if !show {
                    continue;
                }
                let now = (reading(slot.key, stats), light);
                if slot.drawn.as_ref() != Some(&now) {
                    let _ = slot.icon.set_icon(Some(render(&now.0.text, ink(slot.key, light))));
                    if self.tips {
                        let _ = slot.icon.set_tooltip(Some(&now.0.tooltip));
                    }
                    slot.drawn = Some(now);
                }
            }
            if Instant::now() < self.promote_until {
                promote();
            }
        }

        /// Blanks the tooltips, or puts back the last reading's.
        pub fn set_tips(&mut self, on: bool) {
            self.tips = on;
            for slot in &self.slots {
                let tip = slot.drawn.as_ref().filter(|_| on).map(|(r, _)| r.tooltip.as_str());
                let _ = slot.icon.set_tooltip(tip);
            }
        }
    }

    /// Whether the taskbar is light. It follows Windows' mode, which is
    /// separate from the apps' mode, so a dark-app/light-taskbar setup
    /// still gets dark digits.
    fn light_taskbar() -> bool {
        let mut value = 0u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        let read = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
                w!("SystemUsesLightTheme"),
                RRF_RT_REG_DWORD,
                None,
                Some(&mut value as *mut u32 as *mut _),
                Some(&mut size),
            )
        };
        // Missing (older builds) means dark, Windows 10's default taskbar.
        read.is_ok() && value != 0
    }

    /// `text` as a tray icon: antialiased Segoe UI, as large as fits the
    /// icon's width, its digits centred vertically. Drawn at the tray's
    /// real size so Windows never rescales the glyphs into a blur.
    fn render(text: &str, ink: [u8; 3]) -> tray_icon::Icon {
        let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16);
        let coverage = unsafe { draw_coverage(text, size) };
        let rgba = coverage
            .iter()
            .flat_map(|&alpha| [ink[0], ink[1], ink[2], alpha])
            .collect();
        tray_icon::Icon::from_rgba(rgba, size as u32, size as u32)
            .expect("buffer is size x size RGBA")
    }

    /// White text on a black DIB; GDI writes no alpha, so the grey level of
    /// each pixel is its coverage.
    unsafe fn draw_coverage(text: &str, size: i32) -> Vec<u8> {
        let wide: Vec<u16> = text.encode_utf16().collect();
        let dc = CreateCompatibleDC(None);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size, // top-down rows
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let Ok(bitmap) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            let _ = DeleteDC(dc);
            return vec![0; (size * size) as usize];
        };
        let old_bitmap = SelectObject(dc, bitmap.into());
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLORREF(0x00ff_ffff));
        SetTextAlign(dc, TA_CENTER | TA_BASELINE);

        // Largest em height whose text fits the width, from a touch over
        // the icon's height (digits are ~0.7 em tall) down to half of it.
        let mut em = size * 5 / 4;
        let font = loop {
            let font = bold_font(em);
            let old = SelectObject(dc, font.into());
            let mut extent = SIZE::default();
            let _ = GetTextExtentPoint32W(dc, &wide, &mut extent);
            SelectObject(dc, old);
            if extent.cx <= size || em <= size / 2 {
                break font;
            }
            let _ = DeleteObject(font.into());
            em -= 1;
        };
        let old_font = SelectObject(dc, font.into());
        // Segoe UI's digits are 0.7 em tall: centre that band, not the
        // whole cell, which would sit the digits high over empty descent.
        let baseline = (size + em * 7 / 10) / 2;
        let _ = TextOutW(dc, size / 2, baseline, &wide);

        let pixels = std::slice::from_raw_parts(bits as *const u8, (size * size * 4) as usize);
        let coverage = pixels.as_chunks::<4>().0.iter().map(|bgra| bgra[0].max(bgra[1]).max(bgra[2])).collect();

        SelectObject(dc, old_font);
        SelectObject(dc, old_bitmap);
        let _ = DeleteObject(font.into());
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(dc);
        coverage
    }

    unsafe fn bold_font(em: i32) -> HFONT {
        CreateFontW(
            -em, // negative: em height, not cell height
            0,
            0,
            0,
            FW_BOLD.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_TT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            ANTIALIASED_QUALITY,
            0,
            w!("Segoe UI"),
        )
    }

    /// Windows 11 (22H2+) remembers each tray icon under
    /// `HKCU\Control Panel\NotifyIconSettings\<id>`, and shows it on the
    /// taskbar rather than in the ^ overflow when `IsPromoted` is 1. The
    /// subkey only appears after the icon is first added, a moment later,
    /// so the caller retries for a few seconds after startup. Explorer
    /// watches these keys, so the icons move out at once.
    ///
    /// Only entries with no `IsPromoted` at all are touched: a 0 means the
    /// user hid the icon themselves, and that choice stands. Windows 10 has
    /// no such key (only an all-or-nothing switch), so there it does nothing.
    ///
    /// Not a documented API - Microsoft's line is that only the user can
    /// promote an icon. If a Windows update changes it, the icons simply
    /// stay in the overflow until the user drags them out.
    fn promote() {
        let Ok(exe) = std::env::current_exe() else { return };
        let exe = exe.to_string_lossy().to_lowercase();
        unsafe {
            let mut root = HKEY::default();
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                w!(r"Control Panel\NotifyIconSettings"),
                None,
                KEY_READ | KEY_SET_VALUE,
                &mut root,
            )
            .is_err()
            {
                return;
            }
            let mut name = [0u16; 64];
            for index in 0.. {
                let mut len = name.len() as u32;
                let found = RegEnumKeyExW(
                    root,
                    index,
                    Some(PWSTR(name.as_mut_ptr())),
                    &mut len,
                    None,
                    None,
                    None,
                    None,
                );
                if found.is_err() {
                    break; // ERROR_NO_MORE_ITEMS, or a name that isn't the usual number
                }
                let subkey = PCWSTR(name.as_ptr());
                let ours = read_string(root, subkey, w!("ExecutablePath"))
                    .and_then(|path| expand_known_folder(&path))
                    .is_some_and(|path| path.to_lowercase() == exe);
                if ours && read_dword(root, subkey, w!("IsPromoted")).is_none() {
                    let one = 1u32.to_le_bytes();
                    let _ = RegSetKeyValueW(
                        root,
                        subkey,
                        w!("IsPromoted"),
                        REG_DWORD.0,
                        Some(one.as_ptr().cast()),
                        one.len() as u32,
                    );
                }
            }
            let _ = RegCloseKey(root);
        }
    }

    unsafe fn read_dword(key: HKEY, subkey: PCWSTR, value: PCWSTR) -> Option<u32> {
        let mut data = 0u32;
        let mut size = 4u32;
        RegGetValueW(key, subkey, value, RRF_RT_REG_DWORD, None, Some((&mut data as *mut u32).cast()), Some(&mut size))
            .is_ok()
            .then_some(data)
    }

    unsafe fn read_string(key: HKEY, subkey: PCWSTR, value: PCWSTR) -> Option<String> {
        let mut buffer = [0u16; 1024];
        let mut size = (buffer.len() * 2) as u32;
        RegGetValueW(key, subkey, value, RRF_RT_REG_SZ, None, Some(buffer.as_mut_ptr().cast()), Some(&mut size))
            .ok()
            .ok()?;
        let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
        Some(String::from_utf16_lossy(&buffer[..len]))
    }

    /// Explorer stores paths inside a known folder with the folder's GUID
    /// in its place: `{F1B32785-...}\Programs\Mullion\mullion.exe`.
    fn expand_known_folder(path: &str) -> Option<String> {
        let Some((guid, rest)) = super::split_known_folder(path) else {
            return Some(path.to_string());
        };
        let wide: Vec<u16> = guid.encode_utf16().chain(Some(0)).collect();
        unsafe {
            let id = CLSIDFromString(PCWSTR(wide.as_ptr())).ok()?;
            let folder = SHGetKnownFolderPath(&id, KF_FLAG_DEFAULT, None).ok()?;
            let expanded = folder.to_string().ok();
            CoTaskMemFree(Some(folder.0 as *const _));
            Some(format!("{}\\{rest}", expanded?))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readings_round_and_name_their_stat() {
        let mut stats = SystemStats { cpu_percent: 41.6, ram_percent: 100.0, ..Default::default() };
        stats.gpu.temp_c = 61.4;
        assert_eq!(reading("cpu", Some(&stats)), Reading { text: "42".into(), tooltip: "CPU 42%".into() });
        assert_eq!(reading("ram", Some(&stats)).text, "100");
        assert_eq!(reading("gpu", Some(&stats)), Reading { text: "61\u{b0}".into(), tooltip: "GPU 61\u{b0}C".into() });
    }

    #[test]
    fn splits_known_folder_paths_only() {
        assert_eq!(
            split_known_folder(r"{F1B32785-6FBA-4FCF-9D55-7B8E7F157091}\Programs\Mullion\mullion.exe"),
            Some(("{F1B32785-6FBA-4FCF-9D55-7B8E7F157091}", r"Programs\Mullion\mullion.exe"))
        );
        assert_eq!(split_known_folder(r"C:\Tools\mullion.exe"), None);
    }

    #[test]
    fn missing_readings_show_a_dash() {
        let no_sensor = SystemStats::default();
        assert_eq!(reading("gpu", Some(&no_sensor)).text, "\u{2013}");
        assert_eq!(reading("cpu", None).text, "\u{2013}");
    }
}
