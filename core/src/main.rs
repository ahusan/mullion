#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

slint::include_modules!();

mod tray_menu {
    include!("../../ui/src/tray_menu.rs");
}

use std::cell::RefCell;
use std::rc::Rc;
use vorssaint_core::registry::ModuleRegistry;
use vorssaint_core::settings::{self, Settings};

fn main() {
    let settings = Rc::new(RefCell::new(settings::load()));
    let registry = Rc::new(RefCell::new(vorssaint_core::build_registry()));
    registry
        .borrow_mut()
        .init_enabled(&settings.borrow().modules);

    let tray = tray_menu::build();

    let window = MainWindow::new().expect("failed to create main window");
    refresh_rows(&window, &registry.borrow(), &settings.borrow());

    {
        let registry = registry.clone();
        let settings = settings.clone();
        let window_weak = window.as_weak();
        window.on_toggle_module(move |id, enabled| {
            let mut registry = registry.borrow_mut();
            // The switch always reflects the user's intent, even if the module
            // itself failed to actually start - the "running"/"stopped" label
            // in refresh_rows shows the real state, so a failure here doesn't
            // masquerade as "your click did nothing".
            if let Err(e) = registry.set_enabled(id.as_str(), enabled) {
                eprintln!("vorssaint-win: {e}");
            }
            settings.borrow_mut().modules.set(id.as_str(), enabled);
            if let Err(e) = settings::save(&settings.borrow()) {
                eprintln!("vorssaint-win: failed to save settings: {e}");
            }
            if let Some(window) = window_weak.upgrade() {
                refresh_rows(&window, &registry, &settings.borrow());
            }
        });
    }

    let timer = slint::Timer::default();
    {
        let window_weak = window.as_weak();
        let show_id = tray.show_id.clone();
        let quit_id = tray.quit_id.clone();
        timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(200),
            move || {
                while let Ok(event) = tray_menu::menu_event_receiver().try_recv() {
                    if event.id.0 == quit_id {
                        slint::quit_event_loop().ok();
                    } else if event.id.0 == show_id {
                        if let Some(window) = window_weak.upgrade() {
                            let _ = window.show();
                        }
                    }
                }
            },
        );
    }

    window.show().expect("failed to show main window");
    slint::run_event_loop().expect("event loop failed");

    registry.borrow_mut().shutdown_all();
    drop(tray);
}

fn refresh_rows(window: &MainWindow, registry: &ModuleRegistry, settings: &Settings) {
    let rows: Vec<ModuleRow> = registry
        .names()
        .map(|name| ModuleRow {
            id: name.into(),
            display_name: display_name(name).into(),
            enabled: settings.modules.get(name),
            running: registry.is_running(name),
        })
        .collect();
    window.set_modules(Rc::new(slint::VecModel::from(rows)).into());
}

fn display_name(id: &str) -> &'static str {
    match id {
        "clipboard" => "Clipboard History",
        "volume_mixer" => "Per-App Volume Mixer",
        "sys_monitor" => "System Monitor",
        "window_snap" => "Window Snapping",
        "switcher" => "App Switcher",
        "capture" => "Screen Capture",
        "wsl_monitor" => "WSL Monitor",
        _ => "Unknown Module",
    }
}
