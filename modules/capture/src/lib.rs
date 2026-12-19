mod settings;
pub use settings::Settings;
mod paths;
mod folder;
pub use folder::Shot;
mod thumbs;
mod gallery;
pub use gallery::ShotView;
use gallery::Gallery;

#[cfg(windows)]
mod win32;

use mullion_hotkeys::Binding;
use mullion_module_api::{Module, ModuleError};
use std::path::{Path, PathBuf};
#[cfg(windows)]
use mullion_hotkeys::HotkeyManager;

pub struct Capture {
    #[cfg_attr(not(windows), allow(dead_code))]
    settings: Settings,
    #[cfg_attr(not(windows), allow(dead_code))]
    binding: Binding,
    gallery: Option<Gallery>,
    #[cfg(windows)]
    handle: Option<win32::CaptureHandle>,
    #[cfg(not(windows))]
    running: bool,
}

/// Where captures went before they joined the Screenshots folder.
#[cfg(windows)]
fn legacy_output_dir() -> PathBuf {
    std::env::var("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("Pictures")
        .join("Mullion Captures")
}

/// The Screenshots folder, or the old captures folder if Windows has none.
#[cfg(windows)]
fn default_output_dir() -> PathBuf {
    win32::screenshots_dir().unwrap_or_else(legacy_output_dir)
}

/// `%LOCALAPPDATA%\\mullion\\screenshot-thumbs`, beside the clipboard's store.
#[cfg(windows)]
fn thumbs_dir() -> PathBuf {
    clipboard::store::Store::default_dir().with_file_name("screenshot-thumbs")
}

#[cfg(windows)]
fn recycle(path: &Path) -> bool {
    win32::recycle(path)
}

#[cfg(not(windows))]
fn recycle(_path: &Path) -> bool {
    false
}

impl Capture {
    pub fn new(settings: Settings, binding: Binding) -> Self {
        Self {
            settings,
            binding,
            gallery: None,
            #[cfg(windows)]
            handle: None,
            #[cfg(not(windows))]
            running: false,
        }
    }

    /// The capture panel's "Capture now" button.
    #[cfg(windows)]
    pub fn capture_now(&self) {
        if let Some(handle) = &self.handle {
            handle.trigger();
        }
    }

    #[cfg(not(windows))]
    pub fn capture_now(&self) {}

    /// Path of the most recent capture, for the panel to show/link to.
    #[cfg(windows)]
    pub fn last_path(&self) -> Option<PathBuf> {
        self.handle
            .as_ref()
            .and_then(win32::CaptureHandle::last_path)
    }

    #[cfg(not(windows))]
    pub fn last_path(&self) -> Option<PathBuf> {
        None
    }

    /// Asks for a fresh listing with the newest `limit` thumbnailed. Never
    /// blocks; `shots` shows the result once it's ready.
    pub fn refresh_shots(&self, limit: usize) {
        if let Some(gallery) = &self.gallery {
            gallery.refresh(limit);
        }
    }

    /// (generation, number of files, the newest tiles), as of the last
    /// refresh. The generation changes whenever the tiles do.
    pub fn shots(&self) -> (u64, usize, Vec<ShotView>) {
        self.gallery.as_ref().map(Gallery::snapshot).unwrap_or_default()
    }

    /// The Screenshots folder, for "Open folder".
    #[cfg(windows)]
    pub fn folder(&self) -> Option<PathBuf> {
        Some(default_output_dir())
    }

    #[cfg(not(windows))]
    pub fn folder(&self) -> Option<PathBuf> {
        None
    }

    /// Puts the picture at `path` on the clipboard, decoding it on a
    /// thread. A file that's gone or unreadable is logged and skipped.
    #[cfg(windows)]
    pub fn copy_shot(&self, path: PathBuf) {
        std::thread::spawn(move || {
            let result = image::open(&path)
                .map_err(|e| e.to_string())
                .and_then(|image| clipboard::set_image(&image.to_rgba8()).map_err(|e| e.0));
            if let Err(e) = result {
                mullion_module_api::diagnostics::log(&format!("capture: copy {}: {e}", path.display()));
            }
        });
    }

    #[cfg(not(windows))]
    pub fn copy_shot(&self, _path: PathBuf) {}

    /// Sends the file at `path` to the Recycle Bin and returns its pixel
    /// hash, so the caller can remove the same picture elsewhere. `None` if
    /// the file is gone, couldn't be recycled, or can't be decoded.
    pub fn recycle_shot(&self, path: &Path) -> Option<u64> {
        let meta = std::fs::metadata(path).ok()?;
        let shot = Shot { path: path.to_path_buf(), modified: meta.modified().ok()?, size: meta.len() };
        let hash = self
            .gallery
            .as_ref()
            .and_then(|gallery| gallery.indexed_hash(&shot))
            .or_else(|| thumbs::make_thumb(path).ok().map(|(_, hash)| hash));
        if !recycle(path) {
            mullion_module_api::diagnostics::log(&format!("capture: couldn't recycle {}", path.display()));
            return None;
        }
        if let Some(gallery) = &self.gallery {
            gallery.forget(path);
        }
        hash
    }

    /// Sends every screenshot showing the picture with pixel hash `hash`
    /// to the Recycle Bin, on a thread. `copied_at` (Unix seconds) bounds
    /// which files not yet thumbnailed are decoded to compare.
    pub fn recycle_matching(&self, hash: u64, copied_at: u64) {
        if let Some(gallery) = &self.gallery {
            gallery.recycle_matching(hash, copied_at, recycle);
        }
    }
}

impl Module for Capture {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn name(&self) -> &'static str {
        "capture"
    }

    #[cfg(windows)]
    fn init(&mut self) -> Result<(), ModuleError> {
        if self.handle.is_some() {
            return Ok(());
        }
        let manager = HotkeyManager::shared()?;
        let folder = default_output_dir();
        let output_dir = match self.settings.output_dir.clone() {
            Some(dir) => dir,
            None => {
                folder::apply_merge(&legacy_output_dir(), &folder);
                folder.clone()
            }
        };
        let mut dirs = vec![folder];
        if !dirs.contains(&output_dir) {
            dirs.push(output_dir.clone());
        }
        self.handle = Some(win32::spawn(&manager, output_dir, self.binding)?);
        self.gallery = Some(Gallery::spawn(dirs, thumbs_dir()));
        Ok(())
    }

    #[cfg(not(windows))]
    fn init(&mut self) -> Result<(), ModuleError> {
        self.running = true;
        Ok(())
    }

    #[cfg(windows)]
    fn shutdown(&mut self) {
        self.handle = None;
        self.gallery = None;
    }

    #[cfg(not(windows))]
    fn shutdown(&mut self) {
        self.running = false;
    }

    #[cfg(windows)]
    fn is_running(&self) -> bool {
        self.handle.is_some()
    }

    #[cfg(not(windows))]
    fn is_running(&self) -> bool {
        self.running
    }
}

#[cfg(all(test, windows))]
mod hotkey_tests {
    use super::*;
    use mullion_hotkeys::{HotkeyManager, Modifiers};

    /// A chord another action (or app) already holds must cost only the
    /// hotkey: the module still starts, so "Capture now" keeps working.
    #[test]
    fn starts_even_when_its_chord_is_taken() {
        let chord = Binding::new(Modifiers { ctrl: true, alt: true, shift: true, win: true }, 0x7B);
        let manager = HotkeyManager::shared().unwrap();
        let _held = manager.register(chord.modifiers, chord.vkey, || {}).unwrap();

        // An output folder of its own: with none, `init` would merge the
        // owner's real old captures folder into their Screenshots folder.
        let output_dir = std::env::temp_dir().join(format!("mullion-capture-test-{}", std::process::id()));
        let mut capture = Capture::new(Settings { output_dir: Some(output_dir) }, chord);
        assert!(capture.init().is_ok());
        assert!(capture.is_running());
        capture.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recycling_a_missing_file_reports_nothing() {
        let capture = Capture::new(Settings::default(), "Ctrl+Alt+P".parse().unwrap());
        let missing = std::env::temp_dir().join(format!("mullion-missing-{}.png", std::process::id()));
        assert_eq!(capture.recycle_shot(&missing), None);
    }
}
