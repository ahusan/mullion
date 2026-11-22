pub mod autostart;
pub mod panel_position;
pub mod module_trait;
pub mod registry;
pub mod settings;
pub mod single_instance;
pub mod sparkline;

use module_trait::Module;
use registry::ModuleRegistry;

/// Registers every compiled-in module, in the order they should appear in
/// the UI. This is the one place allowed to depend on every module crate at
/// once, which is also what lets each module keep its own `Settings` type
/// instead of pushing its fields into core's global struct.
pub fn build_registry(settings: &settings::Settings) -> ModuleRegistry {
    let mut registry = ModuleRegistry::new();
    let modules: Vec<Box<dyn Module>> = vec![
        Box::new(clipboard::Clipboard::new(settings.clipboard.clone())),
        Box::new(volume_mixer::VolumeMixer::default()),
        Box::new(sys_monitor::SysMonitor::new(settings.sys_monitor.clone())),
        Box::new(window_snap::WindowSnap::default()),
        Box::new(switcher::Switcher::default()),
        Box::new(capture::Capture::new(settings.capture.clone())),
        Box::new(wsl_monitor::WslMonitor::new(settings.wsl_monitor.clone())),
        Box::new(display_control::DisplayControl::default()),
    ];
    for module in modules {
        registry.register(module);
    }
    registry
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_registry_registers_every_toggle_name() {
        // Pins the registry and the toggle list against drift: a module in
        // one but not the other is either unreachable from Settings or
        // never constructed at all.
        let settings = settings::Settings::default();
        let registry = build_registry(&settings);
        let registered: Vec<&str> = registry.names().collect();

        for name in settings::ModuleToggles::NAMES {
            assert!(
                registered.contains(name),
                "{name} has a toggle but is not registered"
            );
        }
        assert_eq!(registered.len(), settings::ModuleToggles::NAMES.len());
    }
}
