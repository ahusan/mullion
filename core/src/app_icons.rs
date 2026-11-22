//! App icons for the panel's mixer rows: the exe's own icon, or a lettered
//! tile in a colour derived from the app's name when there is none.

/// Tile colours for apps with no readable icon, `0xRRGGBB`; white letters
/// stay legible on each.
const TILE_PALETTE: [u32; 8] = [
    0x1db954, 0x5865f2, 0xff7139, 0x495057, 0xe03131, 0x0ca678, 0x7048e8, 0xd6336c,
];

/// A stable colour for `display_name` (FNV-1a over its bytes, so the same
/// app keeps its colour across runs) and the letter to draw on it.
pub fn fallback_tile(display_name: &str) -> (u32, String) {
    let hash = display_name
        .bytes()
        .fold(0x811c_9dc5u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193));
    let letter = display_name
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_else(|| "?".to_string());
    (TILE_PALETTE[hash as usize % TILE_PALETTE.len()], letter)
}

/// The exe's first icon at `size` px as straight-alpha RGBA rows, with its
/// real width and height. `None` if the file has no icon or can't be read.
#[cfg(windows)]
pub fn icon_rgba(exe_path: &str, size: u32) -> Option<(u32, u32, Vec<u8>)> {
    use windows::core::HSTRING;
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC,
    };
    use windows::Win32::UI::Shell::SHDefExtractIconW;
    use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};

    /// A 32bpp top-down copy of `bitmap`, `width` x `height`, BGRA.
    unsafe fn read_bits(dc: HDC, bitmap: HBITMAP, width: i32, height: i32) -> Option<Vec<u8>> {
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = vec![0u8; (width * height * 4) as usize];
        let lines = GetDIBits(
            dc,
            bitmap,
            0,
            height as u32,
            Some(bits.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        (lines == height).then_some(bits)
    }

    unsafe {
        let mut icon = HICON::default();
        SHDefExtractIconW(&HSTRING::from(exe_path), 0, 0, Some(&mut icon), None, size).ok().ok()?;
        if icon.is_invalid() {
            return None;
        }
        let mut parts = ICONINFO::default();
        let have_parts = GetIconInfo(icon, &mut parts).is_ok();
        let _ = DestroyIcon(icon);
        if !have_parts {
            return None;
        }

        let mut bitmap = BITMAP::default();
        let described = GetObjectW(
            parts.hbmColor.into(),
            std::mem::size_of::<BITMAP>() as i32,
            Some((&mut bitmap as *mut BITMAP).cast()),
        ) != 0;
        let dc = CreateCompatibleDC(None);
        let (width, height) = (bitmap.bmWidth, bitmap.bmHeight);
        let mut rgba = if described && width > 0 && height > 0 {
            read_bits(dc, parts.hbmColor, width, height)
        } else {
            None
        };
        // Icons without an alpha channel carry their shape in the mask:
        // black (0) is opaque, white is transparent.
        if let Some(pixels) = rgba.as_mut() {
            if pixels.chunks(4).all(|px| px[3] == 0) {
                match read_bits(dc, parts.hbmMask, width, height) {
                    Some(mask) => {
                        for (px, m) in pixels.chunks_mut(4).zip(mask.chunks(4)) {
                            px[3] = if m[0] == 0 { 255 } else { 0 };
                        }
                    }
                    None => rgba = None,
                }
            }
        }
        let _ = DeleteDC(dc);
        let _ = DeleteObject(parts.hbmColor.into());
        let _ = DeleteObject(parts.hbmMask.into());

        let mut pixels = rgba?;
        for px in pixels.chunks_mut(4) {
            px.swap(0, 2); // BGRA -> RGBA
        }
        Some((width as u32, height as u32, pixels))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_tile_is_stable_and_lettered() {
        let (colour, letter) = fallback_tile("Spotify");
        assert_eq!(fallback_tile("Spotify").0, colour, "same name, same colour");
        assert_eq!(letter, "S");
        assert_eq!(fallback_tile("").1, "?");
        assert_eq!(fallback_tile("pid 1234").1, "P");
    }

    #[test]
    fn different_names_spread_over_the_palette() {
        let colours: std::collections::HashSet<u32> = ["Spotify", "Discord", "Chrome", "Teams", "Zoom", "Steam"]
            .iter()
            .map(|name| fallback_tile(name).0)
            .collect();
        assert!(colours.len() > 2, "six apps should not share one or two colours");
    }

    #[cfg(windows)]
    #[test]
    fn extracts_explorers_icon() {
        let (w, h, rgba) = icon_rgba(r"C:\Windows\explorer.exe", 32).unwrap();
        assert_eq!((w, h), (32, 32));
        assert_eq!(rgba.len(), 32 * 32 * 4);
        assert!(rgba.chunks(4).any(|px| px[3] > 0), "icon must not be fully transparent");
    }

    #[cfg(windows)]
    #[test]
    fn a_missing_exe_has_no_icon() {
        assert!(icon_rgba(r"C:\no\such\app.exe", 32).is_none());
    }
}
