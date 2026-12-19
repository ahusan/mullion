//! The Screenshots tab's model: a background thread that lists the
//! folders, makes the thumbnails the tab asks for, and records each file's
//! pixel hash, so the UI thread never decodes an image.

// Started from the Windows-only parts of lib.rs, as paths.rs is.
#![cfg_attr(not(windows), allow(dead_code))]

use crate::folder::{list_shots, within_window, Shot};
use crate::thumbs::{cache_key, make_thumb, ThumbIndex};
use mullion_module_api::{diagnostics, lock_or_recover};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::time::SystemTime;

/// One tile: the file, when it was saved, and its thumbnail once made.
#[derive(Debug, Clone, PartialEq)]
pub struct ShotView {
    pub path: PathBuf,
    pub modified: SystemTime,
    pub thumb: Option<PathBuf>,
}

/// The worker's output: bumped `generation` whenever the tiles change.
#[derive(Default)]
struct Published {
    generation: u64,
    total: usize,
    views: Vec<ShotView>,
}

/// Owns the worker thread. Dropping it ends the thread after its current
/// refresh; nothing waits for that.
pub struct Gallery {
    dirs: Vec<PathBuf>,
    requests: mpsc::Sender<usize>,
    published: Arc<Mutex<Published>>,
    index: Arc<Mutex<ThumbIndex>>,
}

impl Gallery {
    /// Starts the worker over `dirs`, keeping thumbnails in `thumbs_dir`.
    /// It does nothing until the first `refresh`.
    pub fn spawn(dirs: Vec<PathBuf>, thumbs_dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&thumbs_dir);
        let (requests, inbox) = mpsc::channel::<usize>();
        let published = Arc::new(Mutex::new(Published::default()));
        let index = Arc::new(Mutex::new(ThumbIndex::load(thumbs_dir)));
        let (worker_dirs, worker_published, worker_index) = (dirs.clone(), published.clone(), index.clone());
        std::thread::spawn(move || {
            while let Ok(mut limit) = inbox.recv() {
                // Requests that piled up meanwhile become one, the largest.
                while let Ok(more) = inbox.try_recv() {
                    limit = limit.max(more);
                }
                let publish = |total: usize, views: &[ShotView]| {
                    let mut out = lock_or_recover(&worker_published);
                    if out.total != total || out.views != views {
                        out.generation += 1;
                        out.total = total;
                        out.views = views.to_vec();
                    }
                };
                // The listing shows at once; thumbnails follow when made.
                let (total, views, _) = refresh_once(&worker_dirs, &worker_index, limit, &mut |t, v| publish(t, v));
                publish(total, &views);
            }
        });
        Self { dirs, requests, published, index }
    }

    /// Asks for a fresh listing with the newest `limit` thumbnailed.
    pub fn refresh(&self, limit: usize) {
        let _ = self.requests.send(limit);
    }

    /// (generation, number of files, the tiles of the last refresh).
    pub fn snapshot(&self) -> (u64, usize, Vec<ShotView>) {
        let out = lock_or_recover(&self.published);
        (out.generation, out.total, out.views.clone())
    }

    /// The file's pixel hash, if it has been thumbnailed as it is now.
    pub fn indexed_hash(&self, shot: &Shot) -> Option<u64> {
        lock_or_recover(&self.index).hash(&cache_key(shot))
    }

    /// Drops a file that just went to the Recycle Bin from the tiles at
    /// once, rather than at the next refresh.
    pub fn forget(&self, path: &Path) {
        let mut out = lock_or_recover(&self.published);
        let before = out.views.len();
        out.views.retain(|v| v.path != path);
        if out.views.len() != before {
            out.total = out.total.saturating_sub(1);
            out.generation += 1;
        }
    }

    /// On a thread: sends every file showing the picture with pixel hash
    /// `hash` to `recycle`, judged by `files_matching`.
    pub fn recycle_matching(&self, hash: u64, copied_at: u64, recycle: fn(&Path) -> bool) {
        let (dirs, index, published) = (self.dirs.clone(), self.index.clone(), self.published.clone());
        std::thread::spawn(move || {
            for path in files_matching(&dirs, &index, hash, copied_at) {
                if recycle(&path) {
                    let mut out = lock_or_recover(&published);
                    out.views.retain(|v| v.path != path);
                    out.generation += 1;
                } else {
                    diagnostics::log(&format!("capture: couldn't recycle {}", path.display()));
                }
            }
        });
    }
}

/// One refresh: lists `dirs`, hands the file count and the newest `limit`
/// as tiles (with the thumbnails already made) to `on_listed`, thumbnails
/// any of them that lack one, and drops index entries for files that are
/// gone. Returns the file count, the tiles, and the whole listing. The
/// index is locked only around each lookup, never while decoding.
pub(crate) fn refresh_once(
    dirs: &[PathBuf],
    index: &Mutex<ThumbIndex>,
    limit: usize,
    on_listed: &mut dyn FnMut(usize, &[ShotView]),
) -> (usize, Vec<ShotView>, Vec<Shot>) {
    let listed = list_shots(dirs);
    let early: Vec<ShotView> = {
        let index = lock_or_recover(index);
        listed
            .iter()
            .take(limit)
            .map(|shot| {
                let key = cache_key(shot);
                let thumb = index.hash(&key).map(|_| index.thumb_path(&key)).filter(|t| t.exists());
                ShotView { path: shot.path.clone(), modified: shot.modified, thumb }
            })
            .collect()
    };
    on_listed(listed.len(), &early);
    let mut changed = false;
    let mut views = Vec::with_capacity(early.len());
    for shot in listed.iter().take(limit) {
        let key = cache_key(shot);
        let (known, thumb) = {
            let index = lock_or_recover(index);
            (index.hash(&key).is_some(), index.thumb_path(&key))
        };
        if !known || !thumb.exists() {
            match make_thumb(&shot.path) {
                Ok((image, hash)) => match image.save(&thumb) {
                    Ok(()) => {
                        lock_or_recover(index).insert(key, hash);
                        changed = true;
                    }
                    Err(e) => diagnostics::log(&format!("capture: thumbnail {}: {e}", thumb.display())),
                },
                // A file still being written fails here and is retried on
                // the next refresh.
                Err(e) => diagnostics::log(&format!("capture: {e}")),
            }
        }
        let thumb = thumb.exists().then_some(thumb);
        views.push(ShotView { path: shot.path.clone(), modified: shot.modified, thumb });
    }
    let keep: HashSet<String> = listed.iter().map(cache_key).collect();
    let mut index = lock_or_recover(index);
    if index.retain(&keep) || changed {
        if let Err(e) = index.save() {
            diagnostics::log(&format!("capture: thumbnail index: {e}"));
        }
    }
    (listed.len(), views, listed)
}

/// The files in `dirs` showing the picture with pixel hash `hash`: those
/// whose indexed hash is equal, and those not yet indexed that were saved
/// within the match window of `copied_at` and decode to it. Nothing
/// outside the window is decoded.
pub(crate) fn files_matching(dirs: &[PathBuf], index: &Mutex<ThumbIndex>, hash: u64, copied_at: u64) -> Vec<PathBuf> {
    list_shots(dirs)
        .into_iter()
        .filter(|shot| match lock_or_recover(index).hash(&cache_key(shot)) {
            Some(indexed) => indexed == hash,
            None => within_window(shot.modified, copied_at) && make_thumb(&shot.path).is_ok_and(|(_, h)| h == hash),
        })
        .map(|shot| shot.path)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant, UNIX_EPOCH};

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mullion-gallery-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn png(dir: &Path, name: &str, shade: u8, secs: u64) -> image::RgbaImage {
        let image = image::RgbaImage::from_pixel(8, 6, image::Rgba([shade, 1, 2, 255]));
        let path = dir.join(name);
        image.save(&path).unwrap();
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(UNIX_EPOCH + Duration::from_secs(secs)).unwrap();
        image
    }

    #[test]
    fn refresh_thumbnails_only_the_newest_limit() {
        let shots = temp_dir("refresh-shots");
        let thumbs = temp_dir("refresh-thumbs");
        png(&shots, "a.png", 10, 1_000);
        let newest = png(&shots, "c.png", 30, 3_000);
        png(&shots, "b.png", 20, 2_000);
        let index = Mutex::new(ThumbIndex::load(thumbs.clone()));
        let mut early = None;
        let (total, views, listed) =
            refresh_once(std::slice::from_ref(&shots), &index, 2, &mut |total, views| early = Some((total, views.to_vec())));
        // The listing goes out before any decoding, thumbnails still to come.
        let (early_total, early_views) = early.expect("published before thumbnailing");
        assert_eq!(early_total, 3);
        assert_eq!(early_views.len(), 2);
        assert!(early_views.iter().all(|v| v.thumb.is_none()));
        assert_eq!(total, 3);
        assert_eq!(listed.len(), 3);
        let names: Vec<_> = views.iter().map(|v| v.path.file_name().unwrap().to_owned()).collect();
        assert_eq!(names, ["c.png", "b.png"]);
        assert!(views.iter().all(|v| v.thumb.as_ref().is_some_and(|t| t.exists())));
        let index = index.lock().unwrap();
        assert_eq!(index.hash(&cache_key(&listed[0])), Some(clipboard::image_codec::pixel_hash(&newest)));
        assert_eq!(index.hash(&cache_key(&listed[2])), None, "past the limit: not decoded");
    }

    #[test]
    fn a_removed_entry_matches_indexed_files_and_recent_unindexed_ones() {
        let shots = temp_dir("match-shots");
        let picture = png(&shots, "indexed.png", 50, 1_000);
        png(&shots, "fresh.png", 50, 5_000);
        png(&shots, "old-same.png", 50, 9_000);
        png(&shots, "other.png", 60, 5_010);
        let index = Mutex::new(ThumbIndex::load(temp_dir("match-thumbs")));
        refresh_once(std::slice::from_ref(&shots), &index, 0, &mut |_, _| {});
        let indexed = list_shots(std::slice::from_ref(&shots)).into_iter().find(|s| s.path.ends_with("indexed.png")).unwrap();
        let hash = clipboard::image_codec::pixel_hash(&picture);
        index.lock().unwrap().insert(cache_key(&indexed), hash);

        // Copied at 5 030 s: fresh.png (5 000) is in the window and decoded;
        // old-same.png (9 000) shows the same picture but is never decoded.
        let mut found = files_matching(std::slice::from_ref(&shots), &index, hash, 5_030);
        found.sort();
        assert_eq!(found, [shots.join("fresh.png"), shots.join("indexed.png")]);
    }

    #[test]
    fn the_worker_publishes_a_refresh() {
        let shots = temp_dir("worker-shots");
        png(&shots, "a.png", 10, 1_000);
        let gallery = Gallery::spawn(vec![shots], temp_dir("worker-thumbs"));
        gallery.refresh(60);
        let deadline = Instant::now() + Duration::from_secs(5);
        while gallery.snapshot().0 == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        let (generation, total, views) = gallery.snapshot();
        assert!(generation > 0);
        assert_eq!((total, views.len()), (1, 1));
        let shot = Shot { path: views[0].path.clone(), modified: views[0].modified, size: std::fs::metadata(&views[0].path).unwrap().len() };
        assert!(gallery.indexed_hash(&shot).is_some());
    }
}
