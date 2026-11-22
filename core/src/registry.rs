use crate::module_trait::{Module, ModuleError};
use crate::settings::ModuleToggles;

/// Holds every compiled-in module and its runtime state. Stores modules in
/// registration order (not a HashMap) so the UI's module list has a stable order.
#[derive(Default)]
pub struct ModuleRegistry {
    modules: Vec<Box<dyn Module>>,
}

impl ModuleRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, module: Box<dyn Module>) {
        self.modules.push(module);
    }

    /// Calls `init()` on every module enabled in `toggles`, leaving the rest untouched.
    pub fn init_enabled(&mut self, toggles: &ModuleToggles) {
        for module in &mut self.modules {
            if toggles.get(module.name()) {
                if let Err(e) = module.init() {
                    // To the log, not just stderr: this is exactly the
                    // failure a user reports as "I turned it on and
                    // nothing happened", and in a release build stderr
                    // goes nowhere.
                    mullion_module_api::diagnostics::log(&format!(
                        "failed to start module '{}': {e}",
                        module.name()
                    ));
                }
            }
        }
    }

    /// Shuts down every currently-running module. Called on app exit.
    pub fn shutdown_all(&mut self) {
        for module in &mut self.modules {
            if module.is_running() {
                module.shutdown();
            }
        }
    }

    /// Starts or stops a single module by name, matching the toggle switch in the UI.
    pub fn set_enabled(&mut self, name: &str, enabled: bool) -> Result<(), ModuleError> {
        let module = self
            .modules
            .iter_mut()
            .find(|m| m.name() == name)
            .ok_or_else(|| ModuleError(format!("unknown module: {name}")))?;

        match (enabled, module.is_running()) {
            (true, false) => module.init(),
            (false, true) => {
                module.shutdown();
                Ok(())
            }
            _ => Ok(()),
        }
    }

    pub fn is_running(&self, name: &str) -> bool {
        self.modules
            .iter()
            .find(|m| m.name() == name)
            .map(|m| m.is_running())
            .unwrap_or(false)
    }

    /// Downcasts the named module back to its concrete type, for reading
    /// module-specific data a panel UI needs (e.g. clipboard history,
    /// active audio sessions) that the generic `Module` trait doesn't - and
    /// can't, without every module crate's data shape leaking into
    /// module-api. `None` if the module isn't registered under that name or
    /// isn't actually a `T`.
    pub fn get_as<T: 'static>(&self, name: &str) -> Option<&T> {
        self.modules
            .iter()
            .find(|m| m.name() == name)?
            .as_any()
            .downcast_ref::<T>()
    }

    pub fn names(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.modules.iter().map(|m| m.name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeModule {
        name: &'static str,
        running: bool,
        fail_init: bool,
    }

    impl Module for FakeModule {
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }

        fn name(&self) -> &'static str {
            self.name
        }

        fn init(&mut self) -> Result<(), ModuleError> {
            if self.fail_init {
                return Err(ModuleError("boom".into()));
            }
            self.running = true;
            Ok(())
        }

        fn shutdown(&mut self) {
            self.running = false;
        }

        fn is_running(&self) -> bool {
            self.running
        }
    }

    #[test]
    fn init_enabled_only_starts_toggled_on_modules() {
        let mut registry = ModuleRegistry::new();
        registry.register(Box::new(FakeModule {
            name: "clipboard",
            running: false,
            fail_init: false,
        }));
        registry.register(Box::new(FakeModule {
            name: "wsl_monitor",
            running: false,
            fail_init: false,
        }));

        let mut toggles = ModuleToggles::default();
        toggles.set("wsl_monitor", false);
        registry.init_enabled(&toggles);

        assert!(registry.is_running("clipboard"));
        assert!(!registry.is_running("wsl_monitor"));
    }

    #[test]
    fn set_enabled_toggles_lifecycle() {
        let mut registry = ModuleRegistry::new();
        registry.register(Box::new(FakeModule {
            name: "clipboard",
            running: false,
            fail_init: false,
        }));

        registry.set_enabled("clipboard", true).unwrap();
        assert!(registry.is_running("clipboard"));

        registry.set_enabled("clipboard", false).unwrap();
        assert!(!registry.is_running("clipboard"));
    }

    #[test]
    fn set_enabled_unknown_module_errors() {
        let mut registry = ModuleRegistry::new();
        assert!(registry.set_enabled("nope", true).is_err());
    }

    #[test]
    fn get_as_downcasts_to_the_concrete_type() {
        let mut registry = ModuleRegistry::new();
        registry.register(Box::new(FakeModule {
            name: "clipboard",
            running: false,
            fail_init: false,
        }));

        let module = registry.get_as::<FakeModule>("clipboard");
        assert!(module.is_some());
        assert_eq!(module.unwrap().name, "clipboard");
    }

    #[test]
    fn get_as_is_none_for_unknown_module_or_wrong_type() {
        let mut registry = ModuleRegistry::new();
        registry.register(Box::new(FakeModule {
            name: "clipboard",
            running: false,
            fail_init: false,
        }));

        assert!(registry.get_as::<FakeModule>("nope").is_none());

        struct OtherModule;
        assert!(registry.get_as::<OtherModule>("clipboard").is_none());
    }
}
