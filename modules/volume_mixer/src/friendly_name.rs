use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};

/// A lot of real-world binaries declare a translation in `\VarFileInfo\
/// Translation` that doesn't actually match where their strings live (a
/// long-standing, widely-documented quirk) - these two are the common
/// fallbacks every version-info reader ends up needing: US English with
/// Unicode and with the multilingual codepage.
const FALLBACK_TRANSLATIONS: [(u16, u16); 2] = [(0x0409, 0x04B0), (0x0409, 0x04E4)];

/// Best-effort "friendly" app name from a Win32 executable's embedded
/// version resource - the same `FileDescription` Windows' own volume
/// mixer and Task Manager show ("Google Chrome" instead of "chrome").
/// `None` for any file that lacks version info (portable/dev-built
/// binaries often do), which callers should treat as "fall back to the
/// process name", not an error.
pub fn friendly_app_name(path: &str) -> Option<String> {
    unsafe {
        let wide_path: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
        let wide_path = PCWSTR(wide_path.as_ptr());

        let size = GetFileVersionInfoSizeW(wide_path, None);
        if size == 0 {
            return None;
        }

        let mut buffer = vec![0u8; size as usize];
        GetFileVersionInfoW(wide_path, None, size, buffer.as_mut_ptr().cast()).ok()?;

        let mut translations = translations(&buffer);
        for fallback in FALLBACK_TRANSLATIONS {
            if !translations.contains(&fallback) {
                translations.push(fallback);
            }
        }

        for (lang, codepage) in translations {
            let found = string_value(&buffer, lang, codepage, "FileDescription")
                .or_else(|| string_value(&buffer, lang, codepage, "ProductName"))
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            if found.is_some() {
                return found;
            }
        }
        None
    }
}

/// Every (language, codepage) pair the file itself declares under this
/// well-known subblock - usually one, occasionally more.
unsafe fn translations(buffer: &[u8]) -> Vec<(u16, u16)> {
    let subblock: Vec<u16> = "\\VarFileInfo\\Translation"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    let mut ptr: *mut core::ffi::c_void = std::ptr::null_mut();
    let mut len: u32 = 0;
    let ok = unsafe {
        VerQueryValueW(
            buffer.as_ptr().cast(),
            PCWSTR(subblock.as_ptr()),
            &mut ptr,
            &mut len,
        )
    };
    if !ok.as_bool() || ptr.is_null() || len < 4 {
        return Vec::new();
    }

    // This block is a flat array of (WORD language, WORD codepage) pairs;
    // `len` here is genuinely in bytes (unlike the string case below).
    let words = unsafe { std::slice::from_raw_parts(ptr.cast::<u16>(), (len / 2) as usize) };
    words
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&[lang, codepage]| (lang, codepage))
        .collect()
}

unsafe fn string_value(buffer: &[u8], lang: u16, codepage: u16, key: &str) -> Option<String> {
    let subblock: Vec<u16> = format!("\\StringFileInfo\\{lang:04x}{codepage:04x}\\{key}")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    let mut ptr: *mut core::ffi::c_void = std::ptr::null_mut();
    let mut len: u32 = 0;
    let ok = unsafe {
        VerQueryValueW(
            buffer.as_ptr().cast(),
            PCWSTR(subblock.as_ptr()),
            &mut ptr,
            &mut len,
        )
    };
    if !ok.as_bool() || ptr.is_null() || len == 0 {
        return None;
    }

    // MSDN's documented units for a string value's `len` here (characters
    // vs. bytes, with/without the terminator) don't hold consistently
    // across real binaries - `len` is treated as a generous upper bound
    // and the read is truncated at the first embedded NUL instead of
    // trusting the exact count, which is what produced garbage/mojibake
    // for some apps when `len` overshot the real string.
    let text = unsafe { std::slice::from_raw_parts(ptr.cast::<u16>(), len as usize) };
    let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
    Some(String::from_utf16_lossy(&text[..end]))
}

/// Memoises `friendly_app_name` by executable path. Reading a version
/// resource means opening and parsing the exe off disk, which is far too
/// expensive to repeat for every audio session on every poll tick - and the
/// answer never changes for a given path while the app is running. A
/// negative result is cached too (as `None`), so binaries without version
/// info aren't re-read every tick either.
#[derive(Default)]
pub struct FriendlyNameCache {
    entries: std::collections::HashMap<String, Option<String>>,
}

impl FriendlyNameCache {
    pub fn get(&mut self, path: &str) -> Option<String> {
        if let Some(cached) = self.entries.get(path) {
            return cached.clone();
        }
        let resolved = friendly_app_name(path);
        self.entries.insert(path.to_string(), resolved.clone());
        resolved
    }
}
