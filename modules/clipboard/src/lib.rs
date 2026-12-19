mod settings;
pub use settings::Settings;
mod history;
pub mod image_codec;
pub mod store;

#[cfg(windows)]
mod win32;

pub use history::{is_private, is_spreadsheet_copy, preview, relative_time, ClipboardHistory, Entry, EntryKind};

use mullion_hotkeys::{Binding, HotkeyHandle};
use mullion_module_api::lock_or_recover;
use mullion_module_api::{Module, ModuleError};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

/// What the quick-paste hotkey calls, on the hotkey thread.
type QuickPasteHandler = Box<dyn Fn() + Send + Sync>;
use store::Store;

#[cfg(windows)]
pub use win32::set_image;

/// What the listener and the copy-back share: the history, and the
/// clipboard sequence number our last copy-back produced with its entry
/// id, so the listener promotes that entry instead of recording it again.
pub(crate) struct Shared {
    pub(crate) history: ClipboardHistory,
    pub(crate) pending: Option<(u32, u64)>,
}

/// One history entry as the panel shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct EntryView {
    pub id: u64,
    pub copied_at: u64,
    /// The text, for a text entry; `None` for an image.
    pub text: Option<String>,
    pub width: u32,
    pub height: u32,
    pub thumb: Option<PathBuf>,
}

pub struct Clipboard {
    shared: Arc<Mutex<Shared>>,
    store: Arc<Store>,
    capacity: usize,
    quick_paste: Binding,
    /// Set once by the UI; read when the hotkey fires, so it can be set
    /// before or after `init`.
    on_quick_paste: Arc<OnceLock<QuickPasteHandler>>,
    /// Held while running; dropping it unregisters the chord.
    #[allow(dead_code)]
    hotkey: Option<HotkeyHandle>,
    #[cfg(windows)]
    listener: Option<win32::ListenerHandle>,
    #[cfg(not(windows))]
    running: bool,
}

impl Clipboard {
    pub fn new(settings: Settings, quick_paste: Binding) -> Self {
        let capacity = settings.effective_capacity();
        Self {
            shared: Arc::new(Mutex::new(Shared { history: ClipboardHistory::new(capacity), pending: None })),
            store: Arc::new(Store::new(Store::default_dir())),
            capacity,
            quick_paste,
            on_quick_paste: Arc::new(OnceLock::new()),
            hotkey: None,
            #[cfg(windows)]
            listener: None,
            #[cfg(not(windows))]
            running: false,
        }
    }
}

impl Clipboard {
    /// What the quick-paste hotkey does. It fires on the hotkey thread, so
    /// the UI hands it something that hops to its own thread.
    pub fn on_quick_paste(&self, handler: impl Fn() + Send + Sync + 'static) {
        let _ = self.on_quick_paste.set(Box::new(handler));
    }

    /// Moves on every change to the history; cheap, so the panel can poll
    /// it and rebuild only when it moved.
    pub fn generation(&self) -> u64 {
        lock_or_recover(&self.shared).history.generation()
    }

    /// Entries matching `query` (text only, ignoring case), newest first.
    /// An empty query returns everything, images included.
    pub fn search(&self, query: &str) -> Vec<EntryView> {
        let shared = lock_or_recover(&self.shared);
        shared
            .history
            .search(query)
            .into_iter()
            .map(|e| match &e.kind {
                EntryKind::Text(text) => EntryView {
                    id: e.id,
                    copied_at: e.copied_at,
                    text: Some(text.clone()),
                    width: 0,
                    height: 0,
                    thumb: None,
                },
                EntryKind::Image { width, height, .. } => EntryView {
                    id: e.id,
                    copied_at: e.copied_at,
                    text: None,
                    width: *width,
                    height: *height,
                    thumb: Some(self.store.thumb_path(e.id)),
                },
            })
            .collect()
    }

    /// Puts entry `id` back on the clipboard. Text goes on at once; an
    /// image is read and decoded on a thread of its own.
    #[cfg(windows)]
    pub fn copy_entry(&self, id: u64) -> Result<(), ModuleError> {
        let text = match lock_or_recover(&self.shared).history.get(id).map(|e| &e.kind) {
            Some(EntryKind::Text(text)) => Some(text.clone()),
            Some(EntryKind::Image { .. }) => None,
            None => return Err(ModuleError("that copy is no longer in the history".into())),
        };
        match text {
            Some(text) => win32::copy_text_back(&self.shared, id, &text),
            None => {
                win32::copy_image_back(self.shared.clone(), id, self.store.image_path(id));
                Ok(())
            }
        }
    }

    #[cfg(not(windows))]
    pub fn copy_entry(&self, _id: u64) -> Result<(), ModuleError> {
        Err(ModuleError("clipboard is Windows-only".to_string()))
    }

    /// Removes entry `id`, and its files if it's an image. Returns the
    /// image's pixel hash, so the caller can find the same picture
    /// elsewhere; `None` for text or an id that's gone.
    ///
    /// The entry leaves the history at once, so the rows rebuilt next don't
    /// show it; the listener then saves the index and deletes the files on
    /// its own thread, after any write of them still queued there.
    pub fn remove(&self, id: u64) -> Option<u64> {
        let removed = lock_or_recover(&self.shared).history.remove(id)?;
        #[cfg(windows)]
        if let Some(listener) = &self.listener {
            listener.remove(id);
        }
        match removed.kind {
            EntryKind::Image { hash, .. } => Some(hash),
            EntryKind::Text(_) => None,
        }
    }

    /// Removes every image entry showing the picture with pixel hash `hash`.
    pub fn remove_matching(&self, hash: u64) {
        let ids = lock_or_recover(&self.shared).history.ids_with_hash(hash);
        for id in ids {
            self.remove(id);
        }
    }

    /// Empties the history, its index and every image file. The listener
    /// does the disk work; without one, there's only memory to clear.
    pub fn clear_history(&self) {
        #[cfg(windows)]
        if let Some(listener) = &self.listener {
            listener.clear();
            return;
        }
        let mut shared = lock_or_recover(&self.shared);
        shared.history.clear();
        shared.pending = None;
    }
}

impl Module for Clipboard {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn name(&self) -> &'static str {
        "clipboard"
    }

    #[cfg(windows)]
    fn init(&mut self) -> Result<(), ModuleError> {
        if self.listener.is_some() {
            return Ok(());
        }
        self.listener = Some(win32::spawn(self.shared.clone(), self.store.clone(), self.capacity)?);
        // A chord another app already holds costs quick paste, not the
        // history: log it and carry on.
        let handler = self.on_quick_paste.clone();
        let registered = mullion_hotkeys::HotkeyManager::shared().and_then(|manager| {
            manager.register(self.quick_paste.modifiers, self.quick_paste.vkey, move || {
                if let Some(handler) = handler.get() {
                    handler();
                }
            })
        });
        match registered {
            Ok(handle) => self.hotkey = Some(handle),
            Err(e) => mullion_module_api::diagnostics::log(&format!(
                "clipboard: quick paste {} unavailable: {}",
                self.quick_paste, e.0
            )),
        }
        Ok(())
    }

    #[cfg(not(windows))]
    fn init(&mut self) -> Result<(), ModuleError> {
        self.running = true;
        Ok(())
    }

    #[cfg(windows)]
    fn shutdown(&mut self) {
        self.hotkey = None;
        if let Some(listener) = self.listener.take() {
            listener.stop();
        }
    }

    #[cfg(not(windows))]
    fn shutdown(&mut self) {
        self.running = false;
    }

    #[cfg(windows)]
    fn is_running(&self) -> bool {
        self.listener.is_some()
    }

    #[cfg(not(windows))]
    fn is_running(&self) -> bool {
        self.running
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clipboard_with(entries: Vec<Entry>) -> Clipboard {
        let clipboard = Clipboard::new(Settings::default(), "Ctrl+Alt+Win+V".parse().unwrap());
        lock_or_recover(&clipboard.shared).history = ClipboardHistory::from_entries(10, entries);
        clipboard
    }

    #[test]
    fn remove_reports_an_images_hash_only() {
        let image = |id, hash| Entry { id, copied_at: id, kind: EntryKind::Image { hash, width: 1, height: 1, png_bytes: 1 } };
        let text = Entry { id: 2, copied_at: 2, kind: EntryKind::Text("t".into()) };
        let clipboard = clipboard_with(vec![image(1, 0xa1), text, image(3, 0xa1), image(4, 0xb2)]);
        assert_eq!(clipboard.remove(1), Some(0xa1));
        assert_eq!(clipboard.remove(2), None, "text has no hash");
        assert_eq!(clipboard.remove(99), None, "unknown id");
        clipboard.remove_matching(0xb2);
        let left: Vec<u64> = clipboard.search("").iter().map(|e| e.id).collect();
        assert_eq!(left, [3]);
    }
}
