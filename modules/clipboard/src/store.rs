//! Where the history lives between runs: `%LOCALAPPDATA%\\mullion\\clipboard\\`
//! holds `history.toml` (the index, newest first) and each image as
//! `<id>.png` plus a `<id>.thumb.png` for the panel. Every file path is
//! built from a numeric id, never from text read out of the index.

use crate::{Entry, EntryKind};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::PathBuf;

const INDEX: &str = "history.toml";
const THUMB_MAX: u32 = 320;

pub struct Store {
    dir: PathBuf,
}

/// One entry as written to disk. Separate from `Entry` because TOML
/// integers are signed 64-bit, so the pixel hash is kept as hex text.
#[derive(Serialize, Deserialize)]
struct Record {
    id: u64,
    copied_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    image: Option<ImageRecord>,
}

#[derive(Serialize, Deserialize)]
struct ImageRecord {
    hash: String,
    width: u32,
    height: u32,
    png_bytes: u64,
}

#[derive(Serialize, Deserialize, Default)]
struct Index {
    #[serde(default)]
    entries: Vec<Record>,
}

impl Record {
    fn from_entry(entry: &Entry) -> Self {
        let (text, image) = match &entry.kind {
            EntryKind::Text(text) => (Some(text.clone()), None),
            EntryKind::Image { hash, width, height, png_bytes } => (
                None,
                Some(ImageRecord { hash: format!("{hash:016x}"), width: *width, height: *height, png_bytes: *png_bytes }),
            ),
        };
        Self { id: entry.id, copied_at: entry.copied_at, text, image }
    }

    fn into_entry(self) -> Option<Entry> {
        let kind = match (self.text, self.image) {
            (Some(text), None) => EntryKind::Text(text),
            (None, Some(image)) => EntryKind::Image {
                hash: u64::from_str_radix(&image.hash, 16).ok()?,
                width: image.width,
                height: image.height,
                png_bytes: image.png_bytes,
            },
            _ => return None,
        };
        Some(Entry { id: self.id, copied_at: self.copied_at, kind })
    }
}

impl Store {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// `%LOCALAPPDATA%\\mullion\\clipboard`: local, not roaming, since
    /// images are large. Falls back beside the config where it's unset.
    pub fn default_dir() -> PathBuf {
        match std::env::var_os("LOCALAPPDATA") {
            Some(local) => PathBuf::from(local).join("mullion").join("clipboard"),
            None => mullion_module_api::config_dir().join("clipboard"),
        }
    }

    /// The saved history, newest first. Never fails: no index means no
    /// history, a corrupt one is renamed `history.toml.bad`, and image
    /// entries whose PNG is gone are dropped.
    pub fn load(&self) -> Vec<Entry> {
        let path = self.dir.join(INDEX);
        let Ok(text) = std::fs::read_to_string(&path) else {
            return Vec::new();
        };
        let Ok(index) = toml::from_str::<Index>(&text) else {
            let _ = std::fs::rename(&path, self.dir.join("history.toml.bad"));
            return Vec::new();
        };
        index
            .entries
            .into_iter()
            .filter_map(Record::into_entry)
            .filter(|e| !matches!(e.kind, EntryKind::Image { .. }) || self.image_path(e.id).exists())
            .collect()
    }

    /// Writes the index whole, to a temp file renamed into place, so a
    /// crash mid-write leaves the previous index rather than half of one.
    pub fn save(&self, entries: &VecDeque<Entry>) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let index = Index { entries: entries.iter().map(Record::from_entry).collect() };
        let text = toml::to_string(&index).map_err(std::io::Error::other)?;
        let temp = self.dir.join("history.toml.tmp");
        std::fs::write(&temp, text)?;
        std::fs::rename(temp, self.dir.join(INDEX))
    }

    /// Saves `image` as `<id>.png` and its thumbnail; returns the PNG's size.
    pub fn write_image(&self, id: u64, image: &image::RgbaImage) -> std::io::Result<u64> {
        std::fs::create_dir_all(&self.dir)?;
        let path = self.image_path(id);
        image.save(&path).map_err(std::io::Error::other)?;
        thumbnail(image).save(self.thumb_path(id)).map_err(std::io::Error::other)?;
        Ok(std::fs::metadata(path)?.len())
    }

    pub fn image_path(&self, id: u64) -> PathBuf {
        self.dir.join(format!("{id}.png"))
    }

    pub fn thumb_path(&self, id: u64) -> PathBuf {
        self.dir.join(format!("{id}.thumb.png"))
    }

    pub fn delete_images(&self, ids: &[u64]) {
        for &id in ids {
            let _ = std::fs::remove_file(self.image_path(id));
            let _ = std::fs::remove_file(self.thumb_path(id));
        }
    }

    /// Removes every `<digits>.png` and `<digits>.thumb.png` in the store,
    /// and nothing else.
    /// Every image, plus a set-aside corrupt index and a half-written
    /// save: Clear means no copy is left on disk.
    pub fn delete_all_files(&self) {
        for leftover in ["history.toml.bad", "history.toml.tmp"] {
            let _ = std::fs::remove_file(self.dir.join(leftover));
        }
        let Ok(dir) = std::fs::read_dir(&self.dir) else { return };
        for file in dir.flatten() {
            if is_image_file_name(&file.file_name().to_string_lossy()) {
                let _ = std::fs::remove_file(file.path());
            }
        }
    }
}

fn is_image_file_name(name: &str) -> bool {
    let stem = name.strip_suffix(".png").map(|s| s.strip_suffix(".thumb").unwrap_or(s));
    stem.is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
}

/// Fits a 320 px box, aspect kept; smaller images are left as they are.
pub fn thumbnail(image: &image::RgbaImage) -> image::RgbaImage {
    let (width, height) = image.dimensions();
    if width <= THUMB_MAX && height <= THUMB_MAX {
        return image.clone();
    }
    let long = width.max(height) as u64;
    let fit = |side: u32| ((side as u64 * THUMB_MAX as u64) / long).max(1) as u32;
    image::imageops::resize(image, fit(width), fit(height), image::imageops::FilterType::Triangle)
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Entry, EntryKind};
    use std::collections::VecDeque;

    fn temp_store(name: &str) -> (Store, PathBuf) {
        let dir = std::env::temp_dir().join(format!("mullion-store-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        (Store::new(dir.clone()), dir)
    }

    fn picture(w: u32, h: u32) -> image::RgbaImage {
        image::RgbaImage::from_fn(w, h, |x, y| image::Rgba([x as u8, y as u8, 7, 255]))
    }

    #[test]
    fn thumbnails_fit_a_320_box() {
        let tall = thumbnail(&picture(300, 2000));
        assert!(tall.width() <= 320 && tall.height() <= 320, "{:?}", tall.dimensions());
        assert_eq!(thumbnail(&picture(640, 400)).dimensions(), (320, 200));
        assert_eq!(thumbnail(&picture(100, 50)).dimensions(), (100, 50));
    }

    #[test]
    fn clearing_files_removes_index_leftovers() {
        let (store, dir) = temp_store("leftovers");
        std::fs::write(dir.join("history.toml.bad"), "old copies").unwrap();
        std::fs::write(dir.join("history.toml.tmp"), "half a save").unwrap();
        store.delete_all_files();
        assert!(!dir.join("history.toml.bad").exists());
        assert!(!dir.join("history.toml.tmp").exists());
    }

    #[test]
    fn save_then_load_round_trips_text_and_images() {
        let (store, dir) = temp_store("roundtrip");
        let png_bytes = store.write_image(2, &picture(8, 4)).unwrap();
        let entries: VecDeque<Entry> = vec![
            Entry { id: 3, copied_at: 30, kind: EntryKind::Text("line\n\"quoted\" \u{0} end".into()) },
            Entry { id: 2, copied_at: 20, kind: EntryKind::Image { hash: u64::MAX, width: 8, height: 4, png_bytes } },
        ]
        .into();
        store.save(&entries).unwrap();
        assert_eq!(store.load(), Vec::from(entries));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn corrupt_index_is_set_aside_and_history_starts_empty() {
        let (store, dir) = temp_store("corrupt");
        std::fs::write(dir.join("history.toml"), "not toml [").unwrap();
        assert!(store.load().is_empty());
        assert!(dir.join("history.toml.bad").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn entries_missing_their_png_are_dropped_on_load() {
        let (store, dir) = temp_store("missing");
        let entries: VecDeque<Entry> = vec![
            Entry { id: 2, copied_at: 20, kind: EntryKind::Image { hash: 1, width: 1, height: 1, png_bytes: 1 } },
            Entry { id: 1, copied_at: 10, kind: EntryKind::Text("kept".into()) },
        ]
        .into();
        store.save(&entries).unwrap();
        let ids: Vec<u64> = store.load().iter().map(|e| e.id).collect();
        assert_eq!(ids, vec![1]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn thumbnail_keeps_aspect_and_never_upscales() {
        assert_eq!(thumbnail(&picture(1280, 720)).dimensions(), (320, 180));
        assert_eq!(thumbnail(&picture(100, 50)).dimensions(), (100, 50));
    }

    #[test]
    fn file_deletion_stays_inside_the_store() {
        let (store, dir) = temp_store("delete");
        store.write_image(5, &picture(2, 2)).unwrap();
        std::fs::write(dir.join("keep.png"), b"x").unwrap();
        std::fs::write(dir.join("notes.txt"), b"x").unwrap();
        let outside = dir.parent().unwrap().join(format!("mullion-outside-{}.png", std::process::id()));
        std::fs::write(&outside, b"x").unwrap();

        store.delete_all_files();

        assert!(!store.image_path(5).exists());
        assert!(!store.thumb_path(5).exists());
        assert!(dir.join("keep.png").exists());
        assert!(dir.join("notes.txt").exists());
        assert!(outside.exists());
        let _ = std::fs::remove_file(outside);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn delete_images_removes_only_the_named_ids() {
        let (store, dir) = temp_store("delete-ids");
        store.write_image(1, &picture(2, 2)).unwrap();
        store.write_image(2, &picture(2, 2)).unwrap();
        store.delete_images(&[1]);
        assert!(!store.image_path(1).exists() && !store.thumb_path(1).exists());
        assert!(store.image_path(2).exists() && store.thumb_path(2).exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn write_image_returns_the_png_size() {
        let (store, dir) = temp_store("size");
        let bytes = store.write_image(9, &picture(16, 16)).unwrap();
        assert_eq!(bytes, std::fs::metadata(store.image_path(9)).unwrap().len());
        let _ = std::fs::remove_dir_all(dir);
    }
}
