mod settings;
pub use settings::Settings;
mod history;
pub mod image_codec;
pub mod store;

#[cfg(windows)]
mod win32;

pub use history::{display_text, is_private, preview, ClipboardHistory, Entry, EntryKind};

use mullion_module_api::lock_or_recover;
use mullion_module_api::{Module, ModuleError};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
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
    #[cfg(windows)]
    listener: Option<win32::ListenerHandle>,
    #[cfg(not(windows))]
    running: bool,
}

impl Clipboard {
    pub fn new(settings: Settings) -> Self {
        let capacity = settings.effective_capacity();
        Self {
            shared: Arc::new(Mutex::new(Shared { history: ClipboardHistory::new(capacity), pending: None })),
            store: Arc::new(Store::new(Store::default_dir())),
            capacity,
            #[cfg(windows)]
            listener: None,
            #[cfg(not(windows))]
            running: false,
        }
    }
}

impl Default for Clipboard {
    fn default() -> Self {
        Self::new(Settings::default())
    }
}

impl Clipboard {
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

    /// Most-recent-first text entries. Text-only adapter for the panel until
    /// it moves to `search`.
    pub fn history_snapshot(&self) -> Vec<String> {
        self.search("").into_iter().filter_map(|e| e.text).collect()
    }

    #[cfg(windows)]
    pub fn copy_to_clipboard(&self, text: &str) -> Result<(), ModuleError> {
        win32::set_clipboard_text(text)
    }

    #[cfg(not(windows))]
    pub fn copy_to_clipboard(&self, _text: &str) -> Result<(), ModuleError> {
        Err(ModuleError("clipboard is Windows-only".to_string()))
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
        Ok(())
    }

    #[cfg(not(windows))]
    fn init(&mut self) -> Result<(), ModuleError> {
        self.running = true;
        Ok(())
    }

    #[cfg(windows)]
    fn shutdown(&mut self) {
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
