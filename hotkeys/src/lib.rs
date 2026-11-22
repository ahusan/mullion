mod types;

#[cfg(windows)]
mod win32;

pub use types::{Binding, Modifiers};

use mullion_module_api::ModuleError;

/// A cheap, cloneable capability to register global hotkeys. Get one via
/// [`HotkeyManager::shared`] from `init()`, call [`register`] for each
/// binding, and keep the returned [`HotkeyHandle`]s alive for as long as the
/// binding should exist - dropping a handle unregisters it. The underlying
/// OS thread is refcounted across every module using it (see the `hotkeys`
/// crate docs): it starts on first use and stops once the last handle, from
/// any module, drops.
#[derive(Clone)]
pub struct HotkeyManager {
    #[cfg(windows)]
    inner: std::sync::Arc<win32::Inner>,
}

pub struct HotkeyHandle {
    #[cfg(windows)]
    id: i32,
    #[cfg(windows)]
    inner: std::sync::Arc<win32::Inner>,
}

impl HotkeyManager {
    #[cfg(windows)]
    pub fn shared() -> Result<Self, ModuleError> {
        Ok(Self {
            inner: win32::shared_inner()?,
        })
    }

    #[cfg(not(windows))]
    pub fn shared() -> Result<Self, ModuleError> {
        Err(ModuleError("hotkeys is Windows-only".to_string()))
    }

    #[cfg(windows)]
    pub fn register(
        &self,
        modifiers: Modifiers,
        vkey: u32,
        callback: impl Fn() + Send + 'static,
    ) -> Result<HotkeyHandle, ModuleError> {
        let id = self.inner.register(modifiers, vkey, Box::new(callback))?;
        Ok(HotkeyHandle {
            id,
            inner: self.inner.clone(),
        })
    }

    #[cfg(not(windows))]
    pub fn register(
        &self,
        _modifiers: Modifiers,
        _vkey: u32,
        _callback: impl Fn() + Send + 'static,
    ) -> Result<HotkeyHandle, ModuleError> {
        Err(ModuleError("hotkeys is Windows-only".to_string()))
    }
}

#[cfg(windows)]
impl Drop for HotkeyHandle {
    fn drop(&mut self) {
        self.inner.unregister(self.id);
    }
}
