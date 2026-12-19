//! Clipboard images in and out: the DIB layout Windows uses for `CF_DIB` /
//! `CF_DIBV5`, the registered `PNG` format, and the pixel hash that tells
//! two copies of the same picture apart from two different ones.

use image::{ImageFormat, RgbaImage};

const BI_RGB: u32 = 0;
const BI_BITFIELDS: u32 = 3;

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// A packed DIB (header, optional masks, pixels) as RGBA. Takes the 24- and
/// 32-bit layouts screenshots and apps use; anything else is `None`.
pub fn dib_to_rgba(dib: &[u8]) -> Option<RgbaImage> {
    let header_size = u32_at(dib, 0)? as usize;
    let width = u32_at(dib, 4)? as i32;
    let height = u32_at(dib, 8)? as i32;
    let bpp = u16_at(dib, 14)?;
    let compression = u32_at(dib, 16)?;
    let colours_used = u32_at(dib, 32)? as usize;
    if header_size < 40 || width <= 0 || height == 0 || !matches!(bpp, 24 | 32) {
        return None;
    }
    let mut offset = header_size;
    match compression {
        BI_RGB => {}
        // Masks sit at byte 40 either way: inside a V4/V5 header, or right
        // after a plain 40-byte one. Only the usual BGRA order is read.
        BI_BITFIELDS if bpp == 32 => {
            let masks = (u32_at(dib, 40)?, u32_at(dib, 44)?, u32_at(dib, 48)?);
            if masks != (0x00FF_0000, 0x0000_FF00, 0x0000_00FF) {
                return None;
            }
            // After a V4/V5 header the masks are already inside it, but
            // when Windows makes CF_DIBV5 from an app's plain bitmap it
            // writes them again after the header. Twelve bytes that spell
            // exactly the masks are that copy: as pixels they'd be a fully
            // transparent red, green and blue in a row.
            let repeated = || Some((u32_at(dib, header_size)?, u32_at(dib, header_size + 4)?, u32_at(dib, header_size + 8)?));
            if header_size == 40 || repeated() == Some(masks) {
                offset += 12;
            }
        }
        _ => return None,
    }
    offset += colours_used.checked_mul(4)?;

    let (width, rows) = (width as u32, height.unsigned_abs());
    let pixel_bytes = bpp as usize / 8;
    let stride = (width as usize).checked_mul(pixel_bytes)?.div_ceil(4) * 4;
    let pixels = dib.get(offset..offset.checked_add(stride.checked_mul(rows as usize)?)?)?;

    let mut image = RgbaImage::new(width, rows);
    for (stored, row) in pixels.chunks_exact(stride).enumerate() {
        let y = if height < 0 { stored as u32 } else { rows - 1 - stored as u32 };
        for x in 0..width {
            let p = &row[x as usize * pixel_bytes..][..pixel_bytes];
            let alpha = if bpp == 32 { p[3] } else { 255 };
            image.put_pixel(x, y, image::Rgba([p[2], p[1], p[0], alpha]));
        }
    }
    // GDI apps leave the fourth byte at 0 and mean "opaque", not "invisible".
    if bpp == 32 && image.pixels().all(|p| p.0[3] == 0) {
        image.pixels_mut().for_each(|p| p.0[3] = 255);
    }
    Some(image)
}

/// `image` as a packed 32-bit bottom-up DIB, for `CF_DIB`.
pub fn rgba_to_dib(image: &RgbaImage) -> Vec<u8> {
    let (width, height) = image.dimensions();
    let size = width as usize * height as usize * 4;
    let mut out = Vec::with_capacity(40 + size);
    out.extend(40u32.to_le_bytes());
    out.extend((width as i32).to_le_bytes());
    out.extend((height as i32).to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(32u16.to_le_bytes());
    out.extend(BI_RGB.to_le_bytes());
    out.extend((size as u32).to_le_bytes());
    out.extend([0u8; 16]); // resolution and palette counts
    for y in (0..height).rev() {
        for x in 0..width {
            let [r, g, b, a] = image.get_pixel(x, y).0;
            out.extend([b, g, r, a]);
        }
    }
    out
}

pub fn png_to_rgba(png: &[u8]) -> Option<RgbaImage> {
    Some(image::load_from_memory_with_format(png, ImageFormat::Png).ok()?.to_rgba8())
}

pub fn rgba_to_png(image: &RgbaImage) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    // Encoding into memory only fails on an image too large to address.
    let _ = image.write_to(&mut out, ImageFormat::Png);
    out.into_inner()
}

/// FNV-1a over the size and the RGB bytes. Alpha is left out, so a DIB
/// without it and a PNG with it hash alike. A fixed algorithm, not
/// `DefaultHasher`, because the hash is saved and must not change between
/// builds.
pub fn pixel_hash(image: &RgbaImage) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |byte: u8| {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    };
    let (width, height) = image.dimensions();
    width.to_le_bytes().into_iter().chain(height.to_le_bytes()).for_each(&mut feed);
    for p in image.pixels() {
        feed(p.0[0]);
        feed(p.0[1]);
        feed(p.0[2]);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    fn sample() -> RgbaImage {
        RgbaImage::from_fn(3, 2, |x, y| Rgba([x as u8 * 40, y as u8 * 90, 200 - x as u8, 255]))
    }

    /// A DIB by hand: BITMAPINFOHEADER, then rows of BGR(A), each padded to
    /// four bytes. Negative height means top-down.
    fn dib(width: u32, height: i32, bpp: u16, pixels: &[[u8; 4]]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend(40u32.to_le_bytes());
        out.extend((width as i32).to_le_bytes());
        out.extend(height.to_le_bytes());
        out.extend(1u16.to_le_bytes());
        out.extend(bpp.to_le_bytes());
        out.extend([0u8; 24]); // BI_RGB, then sizes and palette counts
        let rows = height.unsigned_abs();
        let stride = (width as usize * bpp as usize / 8).div_ceil(4) * 4;
        for stored in 0..rows {
            let y = if height < 0 { stored } else { rows - 1 - stored };
            let mut row = Vec::new();
            for x in 0..width {
                let [r, g, b, a] = pixels[(y * width + x) as usize];
                row.extend([b, g, r]);
                if bpp == 32 {
                    row.push(a);
                }
            }
            row.resize(stride, 0);
            out.extend(row);
        }
        out
    }

    /// `dib`'s picture behind a BITMAPV5HEADER with BI_BITFIELDS, its masks
    /// in the header; `repeat_masks` adds the copy Windows puts after the
    /// header when it makes CF_DIBV5 from an app's plain bitmap.
    fn v5_dib(pixels: &[[u8; 4]], repeat_masks: bool) -> Vec<u8> {
        let plain = dib(2, 2, 32, pixels);
        let mut out = plain[..40].to_vec();
        out[0..4].copy_from_slice(&124u32.to_le_bytes());
        out[16..20].copy_from_slice(&BI_BITFIELDS.to_le_bytes());
        let masks: Vec<u8> = [0x00FF_0000u32, 0x0000_FF00, 0x0000_00FF].iter().flat_map(|m| m.to_le_bytes()).collect();
        out.extend(&masks);
        out.extend(0xFF00_0000u32.to_le_bytes());
        out.resize(124, 0);
        if repeat_masks {
            out.extend(&masks);
        }
        out.extend(&plain[40..]);
        out
    }

    #[test]
    fn a_v5_dib_with_windows_repeated_masks_reads_unshifted() {
        let pixels = [[1, 2, 3, 255], [4, 5, 6, 255], [7, 8, 9, 255], [10, 11, 12, 255]];
        let expected = dib_to_rgba(&dib(2, 2, 32, &pixels)).unwrap();
        assert_eq!(dib_to_rgba(&v5_dib(&pixels, true)).unwrap(), expected);
        assert_eq!(dib_to_rgba(&v5_dib(&pixels, false)).unwrap(), expected, "the usual V5 still reads");
    }

    #[test]
    fn dib_round_trips_through_rgba() {
        let image = sample();
        assert_eq!(dib_to_rgba(&rgba_to_dib(&image)).unwrap(), image);
    }

    #[test]
    fn bottom_up_and_top_down_dibs_read_the_same() {
        let pixels = [[1, 2, 3, 255], [4, 5, 6, 255], [7, 8, 9, 255], [10, 11, 12, 255]];
        let up = dib_to_rgba(&dib(2, 2, 32, &pixels)).unwrap();
        let down = dib_to_rgba(&dib(2, -2, 32, &pixels)).unwrap();
        assert_eq!(up, down);
        assert_eq!(up.get_pixel(0, 0), &Rgba([1, 2, 3, 255]));
        assert_eq!(up.get_pixel(1, 1), &Rgba([10, 11, 12, 255]));
    }

    #[test]
    fn rows_padded_to_four_bytes_read_correctly() {
        let pixels: Vec<[u8; 4]> = (0..6).map(|i| [i * 10, i * 10 + 1, i * 10 + 2, 255]).collect();
        let image = dib_to_rgba(&dib(3, 2, 24, &pixels)).unwrap();
        assert_eq!(image.get_pixel(2, 0), &Rgba([20, 21, 22, 255]));
        assert_eq!(image.get_pixel(0, 1), &Rgba([30, 31, 32, 255]));
        assert_eq!(image.get_pixel(2, 1), &Rgba([50, 51, 52, 255]));
    }

    #[test]
    fn all_zero_alpha_reads_as_opaque() {
        let pixels = [[9, 8, 7, 0]; 4];
        let image = dib_to_rgba(&dib(2, 2, 32, &pixels)).unwrap();
        assert!(image.pixels().all(|p| p.0 == [9, 8, 7, 255]));
    }

    #[test]
    fn real_alpha_is_kept() {
        let pixels = [[9, 8, 7, 0], [9, 8, 7, 128], [9, 8, 7, 255], [9, 8, 7, 0]];
        let image = dib_to_rgba(&dib(2, -2, 32, &pixels)).unwrap();
        assert_eq!(image.get_pixel(1, 0).0[3], 128);
        assert_eq!(image.get_pixel(0, 0).0[3], 0);
    }

    #[test]
    fn truncated_dib_is_none() {
        let full = dib(4, 4, 32, &[[1, 1, 1, 255]; 16]);
        assert!(dib_to_rgba(&full[..full.len() - 1]).is_none());
        assert!(dib_to_rgba(&full[..20]).is_none());
        assert!(dib_to_rgba(&[]).is_none());
    }

    #[test]
    fn hash_ignores_alpha_but_not_colour() {
        let opaque = sample();
        let mut translucent = sample();
        translucent.pixels_mut().for_each(|p| p.0[3] = 10);
        let mut recoloured = sample();
        recoloured.get_pixel_mut(0, 0).0[0] ^= 1;
        assert_eq!(pixel_hash(&opaque), pixel_hash(&translucent));
        assert_ne!(pixel_hash(&opaque), pixel_hash(&recoloured));
    }

    #[test]
    fn png_round_trip_keeps_pixels() {
        let image = sample();
        assert_eq!(png_to_rgba(&rgba_to_png(&image)).unwrap(), image);
        assert!(png_to_rgba(b"not a png").is_none());
    }
}
