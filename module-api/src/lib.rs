use std::fmt;

#[derive(Debug)]
pub struct ModuleError(pub String);

impl fmt::Display for ModuleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ModuleError {}

impl From<String> for ModuleError {
    fn from(msg: String) -> Self {
        ModuleError(msg)
    }
}

impl From<&str> for ModuleError {
    fn from(msg: &str) -> Self {
        ModuleError(msg.to_string())
    }
}

/// Contract every module in `modules/` implements. The core registry only calls
/// `init()` on modules enabled in `config.toml`, and calls `shutdown()` the moment
/// a module is disabled at runtime — no hooks/threads should outlive that call.
pub trait Module: Send {
    fn name(&self) -> &'static str;
    fn init(&mut self) -> Result<(), ModuleError>;
    fn shutdown(&mut self);
    fn is_running(&self) -> bool;

    /// Per-module settings UI, wired up once the settings-panel UI layer lands.
    /// Placeholder return type until then; modules can leave this unimplemented.
    fn settings_panel(&self) -> Option<()> {
        None
    }
}
