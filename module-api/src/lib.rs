mod paths;
mod sync;
pub mod diagnostics;

pub use paths::config_dir;
pub use sync::lock_or_recover;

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

    /// Lets `core` (the one place allowed to depend on every module crate)
    /// downcast a `Box<dyn Module>` back to its concrete type to read
    /// module-specific data for its UI panel, without `module-api` itself
    /// having to know every module's data shape. Always `{ self }`.
    fn as_any(&self) -> &dyn std::any::Any;
}
