//! Thumbnails of the Screenshots folder's files, and each file's pixel
//! hash, kept on disk so every file is decoded once ever. The hash is what
//! ties a file to a clipboard entry of the same picture.

// Called from the Windows-only parts of lib.rs, as paths.rs is.
#![cfg_attr(not(windows), allow(dead_code))]

use crate::folder::Shot;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// 16 hex digits naming a file's thumbnail: FNV-1a over its path, size
/// and modified second, so an edited or replaced file gets a new one.
pub fn cache_key(shot: &Shot) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let modified = shot.modified.duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
    let path = shot.path.to_string_lossy();
    for byte in path.bytes().chain(shot.size.to_le_bytes()).chain(modified.to_le_bytes()) {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// `<dir>/index.txt`: one `<key> <hash>` line per thumbnailed file, the
/// hash in 16 hex digits; the thumbnails sit beside it as `<key>.png`.
pub struct ThumbIndex {
    dir: PathBuf,
    hashes: HashMap<String, u64>,
}

impl ThumbIndex {
    /// The saved index; empty if there's none or it can't be read.
    pub fn load(dir: PathBuf) -> Self {
        let text = std::fs::read_to_string(dir.join("index.txt")).unwrap_or_default();
        let hashes = text
            .lines()
            .filter_map(|line| {
                let (key, hash) = line.split_once(' ')?;
                Some((key.to_string(), u64::from_str_radix(hash, 16).ok()?))
            })
            .collect();
        Self { dir, hashes }
    }

    pub fn hash(&self, key: &str) -> Option<u64> {
        self.hashes.get(key).copied()
    }

    pub fn insert(&mut self, key: String, hash: u64) {
        self.hashes.insert(key, hash);
    }

    /// Drops every entry not in `keep`, and its thumbnail file. Returns
    /// whether any went.
    pub fn retain(&mut self, keep: &HashSet<String>) -> bool {
        let before = self.hashes.len();
        let dir = &self.dir;
        self.hashes.retain(|key, _| {
            let kept = keep.contains(key);
            if !kept {
                let _ = std::fs::remove_file(dir.join(format!("{key}.png")));
            }
            kept
        });
        self.hashes.len() != before
    }

    /// Writes the index to a temporary file, then renames it into place.
    pub fn save(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let mut text = String::new();
        for (key, hash) in &self.hashes {
            text.push_str(&format!("{key} {hash:016x}\n"));
        }
        let tmp = self.dir.join("index.txt.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(tmp, self.dir.join("index.txt"))
    }

    pub fn thumb_path(&self, key: &str) -> PathBuf {
        self.dir.join(format!("{key}.png"))
    }
}

/// Decodes the file at `path`: its thumbnail (fits 320 px) and the pixel
/// hash of the whole picture, as the clipboard computes it.
pub fn make_thumb(path: &Path) -> Result<(image::RgbaImage, u64), String> {
    let image = image::open(path).map_err(|e| format!("{}: {e}", path.display()))?.to_rgba8();
    Ok((clipboard::store::thumbnail(&image), clipboard::image_codec::pixel_hash(&image)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mullion-thumbs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn index_round_trips_and_prunes() {
        let dir = temp_dir("roundtrip");
        let mut ix = ThumbIndex::load(dir.clone());
        ix.insert("aa".into(), 1);
        ix.insert("bb".into(), 0xdead_beef);
        ix.save().unwrap();
        let mut back = ThumbIndex::load(dir.clone());
        assert_eq!((back.hash("aa"), back.hash("bb")), (Some(1), Some(0xdead_beef)));
        back.retain(&HashSet::from(["bb".to_string()]));
        assert_eq!(back.hash("aa"), None);
        assert_eq!(back.thumb_path("bb"), dir.join("bb.png"));
    }

    #[test]
    fn a_corrupt_index_loads_empty() {
        let dir = temp_dir("corrupt");
        std::fs::write(dir.join("index.txt"), "garbage\nzz nothex\n").unwrap();
        assert_eq!(ThumbIndex::load(dir).hash("zz"), None);
    }

    #[test]
    fn key_changes_when_the_file_does() {
        let a = Shot { path: "C:/s/a.png".into(), modified: UNIX_EPOCH + Duration::from_secs(5), size: 10 };
        assert_ne!(cache_key(&a), cache_key(&Shot { size: 11, ..a.clone() }));
        assert_ne!(cache_key(&a), cache_key(&Shot { modified: UNIX_EPOCH + Duration::from_secs(6), ..a.clone() }));
        assert_eq!(cache_key(&a), cache_key(&a.clone()));
        assert_eq!(cache_key(&a).len(), 16);
    }

    #[test]
    fn thumb_hash_matches_the_clipboards() {
        let dir = temp_dir("make");
        let original = image::RgbaImage::from_fn(400, 200, |x, y| image::Rgba([x as u8, y as u8, 7, 255]));
        let path = dir.join("shot.png");
        original.save(&path).unwrap();
        let (thumb, hash) = make_thumb(&path).unwrap();
        assert_eq!(hash, clipboard::image_codec::pixel_hash(&original));
        assert!(thumb.width() <= 320 && thumb.height() <= 320);
        assert!(make_thumb(&dir.join("missing.png")).is_err());
    }
}
