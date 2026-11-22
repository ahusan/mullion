mod settings;
pub use settings::Settings;
mod history;
pub mod image_codec;
pub mod store;

#[cfg(windows)]
mod win32;

pub use history::{display_text, preview, ClipboardHistory, Entry, EntryKind};

use mullion_module_api::lock_or_recover;
use std::sync::{Arc, Mutex};
use mullion_module_api::{Module, ModuleError};

pub struct Clipboard {
    history: Arc<Mutex<ClipboardHistory>>,
    #[cfg(windows)]
    listener: Option<win32::ListenerHandle>,
    #[cfg(not(windows))]
    running: bool,
}

impl Clipboard {
    pub fn new(settings: Settings) -> Self {
        Self {
            history: Arc::new(Mutex::new(ClipboardHistory::new(settings.effective_capacity()))),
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
    /// Most-recent-first snapshot of captured clipboard text, for the
    /// history panel UI.
    pub fn history_snapshot(&self) -> Vec<String> {
        lock_or_recover(&self.history)
            .entries()
            .iter()
            .filter_map(|e| match &e.kind {
                EntryKind::Text(text) => Some(text.clone()),
                EntryKind::Image { .. } => None,
            })
            .collect()
    }

    /// Copies `text` back to the system clipboard - the history panel's
    /// "click an entry to copy it" action.
    #[cfg(windows)]
    pub fn copy_to_clipboard(&self, text: &str) -> Result<(), ModuleError> {
        win32::set_clipboard_text(text)
    }

    #[cfg(not(windows))]
    pub fn copy_to_clipboard(&self, _text: &str) -> Result<(), ModuleError> {
        Err(ModuleError("clipboard is Windows-only".to_string()))
    }

    pub fn clear_history(&self) {
        lock_or_recover(&self.history).clear();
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
        self.listener = Some(win32::spawn(self.history.clone())?);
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
