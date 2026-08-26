mod history;

#[cfg(windows)]
mod win32;

pub use history::ClipboardHistory;

use std::sync::{Arc, Mutex};
use vorssaint_module_api::{Module, ModuleError};

const HISTORY_CAPACITY: usize = 50;

pub struct Clipboard {
    history: Arc<Mutex<ClipboardHistory>>,
    #[cfg(windows)]
    listener: Option<win32::ListenerHandle>,
    #[cfg(not(windows))]
    running: bool,
}

impl Default for Clipboard {
    fn default() -> Self {
        Self {
            history: Arc::new(Mutex::new(ClipboardHistory::new(HISTORY_CAPACITY))),
            #[cfg(windows)]
            listener: None,
            #[cfg(not(windows))]
            running: false,
        }
    }
}

impl Clipboard {
    /// Most-recent-first snapshot of captured clipboard text, for a future
    /// history panel UI.
    pub fn history_snapshot(&self) -> Vec<String> {
        self.history
            .lock()
            .unwrap()
            .entries()
            .map(str::to_owned)
            .collect()
    }
}

impl Module for Clipboard {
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
