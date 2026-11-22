pub mod autostart;
pub mod diagnostics;
pub mod panel_position;
pub mod module_trait;
pub mod registry;
pub mod settings;
pub mod single_instance;
pub mod sparkline;

use module_trait::Module;
use registry::ModuleRegistry;

/// Registers every compiled-in module, in the order they should appear in the UI
/// (which also happens to be build-order-step order: clipboard shipped first, etc).
/// This is the one place allowed to depend on every module crate at once.
pub fn build_registry() -> ModuleRegistry {
    let mut registry = ModuleRegistry::new();
    let modules: Vec<Box<dyn Module>> = vec![
        Box::new(clipboard::Clipboard::default()),
        Box::new(volume_mixer::VolumeMixer::default()),
        Box::new(sys_monitor::SysMonitor::default()),
        Box::new(window_snap::WindowSnap::default()),
        Box::new(switcher::Switcher::default()),
        Box::new(capture::Capture::default()),
        Box::new(wsl_monitor::WslMonitor::default()),
        Box::new(display_control::DisplayControl::default()),
    ];
    for module in modules {
        registry.register(module);
    }
    registry
}
