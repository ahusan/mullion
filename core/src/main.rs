#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

slint::include_modules!();

mod tray_menu {
    include!("../../ui/src/tray_menu.rs");
}

use slint::Model;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};
use mullion_core::registry::ModuleRegistry;
use mullion_core::settings::{self, Settings};
use mullion_core::keep_awake::KeepAwake;
use mullion_core::sparkline;

/// The dashboard's persistent row models, kept across refreshes so each
/// tile updates in place rather than rebuilding every row's widgets twice a
/// second - see `sync_rows` for why that matters under a slider drag.
#[derive(Default, Clone)]
struct DashboardModels {
    displays: Rc<slint::VecModel<DisplayRow>>,
    volume_sessions: Rc<slint::VecModel<VolumeSessionRow>>,
    hidden_sessions: Rc<slint::VecModel<VolumeSessionRow>>,
    clips: Rc<slint::VecModel<ClipRow>>,
    /// What `clips` was last built from: history generation, search query,
    /// and when (so the "2m ago" labels move on).
    clips_built: Rc<RefCell<Option<(u64, String, Instant)>>>,
    /// The Screenshots folder's newest files, two to a row.
    shots: Rc<slint::VecModel<ShotPair>>,
    /// What `shots` was last built from: gallery generation, tile limit,
    /// and when (so the ages move on).
    shots_built: Rc<Cell<Option<(u64, i32, Instant)>>>,
    /// When the gallery was last asked to re-read the folder; cleared as
    /// the panel opens so it reads it at once.
    shots_asked: Rc<Cell<Option<Instant>>>,
    /// Decoded screenshot thumbnails by thumbnail path.
    shot_thumbs: Rc<RefCell<std::collections::HashMap<std::path::PathBuf, slint::Image>>>,
    /// Decoded thumbnails by entry id: Slint's own cache holds ~20, so
    /// without this every rebuild re-reads up to 200 PNGs.
    thumbs: Rc<RefCell<std::collections::HashMap<u64, slint::Image>>>,
    tabs: Rc<slint::VecModel<TabItem>>,
}

/// The panel's tabs in display order: (index in main_window.slint's
/// `effective-tab`, module, icon, label). A tab shows while its module runs.
/// (tab id, modules that show it, icon, label). WSL has no tab of its
/// own: its distros sit at the foot of System.
const PANEL_TABS: &[(i32, &[&str], &str, &str)] = &[
    (0, &["sys_monitor", "wsl_monitor"], "chart", "System"),
    (1, &["volume_mixer"], "vol", "Volume"),
    (2, &["clipboard"], "clip", "Clipboard"),
    (3, &["capture"], "cam", "Screenshots"),
    (5, &["display_control"], "sun", "Display"),
];

/// Modules with a dashboard tile. window_snap and switcher are hotkey-only -
/// they have nothing to show and are configured from Settings alone.
const DASHBOARD_MODULES: &[&str] = &[
    "sys_monitor",
    "volume_mixer",
    "clipboard",
    "wsl_monitor",
    "capture",
    "display_control",
];

/// Rebindable actions, in the order they appear in Settings, paired with
/// the label shown next to each chord.
const HOTKEY_DESCRIPTIONS: &[(&str, &str)] = &[
    ("window_snap.left", "Snap window left"),
    ("window_snap.right", "Snap window right"),
    ("window_snap.up", "Snap window to top"),
    ("window_snap.down", "Snap window to bottom"),
    ("capture.screen", "Capture the screen"),
    ("switcher.next", "Switch to previous window"),
    ("clipboard.quick_paste", "Quick paste from clipboard history"),
];

/// Stats the user can opt into showing in the tray icon's hover tooltip -
/// all sourced from sys_monitor, in Settings' checkbox display order.
const TRAY_READOUTS: &[(&str, &str)] = &[
    ("cpu", "CPU usage"),
    ("ram", "RAM usage"),
    ("gpu", "GPU usage + temperature"),
    ("net", "Network speed"),
    ("disk", "Disk usage"),
];

fn main() {
    // Before anything that could fail: with no console in a release build,
    // an uncaught panic - on the UI thread or in any module's worker -
    // otherwise leaves nothing behind to diagnose it with.
    mullion_module_api::diagnostics::install_panic_hook();

    // Before the tray icon or any module hooks: a second copy must not
    // register a competing hotkey or a duplicate tray icon. The running
    // instance surfaces its panel instead (see `single_instance`).
    let instance = match mullion_core::single_instance::claim() {
        mullion_core::single_instance::Claim::Acquired(guard) => guard,
        mullion_core::single_instance::Claim::AlreadyRunning => return,
    };

    let settings = Rc::new(RefCell::new(settings::load()));
    {
        let configured = &settings.borrow().appearance.accent;
        let parsed = mullion_core::accent::Accent::parse(configured);
        if !parsed.id().eq_ignore_ascii_case(configured.trim()) {
            mullion_module_api::diagnostics::log(&format!(
                "settings: unknown [appearance] accent {configured:?}, using the Windows accent"
            ));
        }
    }
    let registry = Rc::new(RefCell::new(mullion_core::build_registry(
        &settings.borrow(),
    )));
    registry
        .borrow_mut()
        .init_enabled(&settings.borrow().modules);

    let tray = Rc::new(tray_menu::build());

    // tray-icon's menu_on_left_click defaults to true, so left-click
    // already opens the Show/Settings/Quit context menu today. Turn that
    // off so left-click is free for the panel toggle below; right-click
    // keeps showing the menu (menu_on_right_click is untouched).
    tray.tray_icon.set_show_menu_on_left_click(false);
    // After the main icon, so the readouts sit beside it. Left-clicking one
    // opens the panel like the main icon: the click handler below doesn't
    // check which icon sent it.
    let taskbar_icons = mullion_core::taskbar_readout::Icons::new();

    select_backend();
    let window = MainWindow::new().expect("failed to create main window");
    let keep_awake = Rc::new(RefCell::new(KeepAwake::default()));
    let hover = Rc::new(RefCell::new(Hover::new(keep_awake.clone())));
    let taskbar_icons = Rc::new(RefCell::new(taskbar_icons));
    let models = DashboardModels::default();
    let quick_paste = Rc::new(QuickPasteState {
        popup: create_as(PopupKind::Popup, QuickPaste::new).expect("failed to create quick paste popup"),
        target: Cell::new(None),
        opened_at: Cell::new(Instant::now()),
        models: models.clone(),
        registry: registry.clone(),
        settings: settings.clone(),
    });
    {
        let weak = Rc::downgrade(&quick_paste);
        quick_paste.popup.on_pick(move |id| {
            if let Some(qp) = weak.upgrade() {
                qp.pick(&id);
            }
        });
        let weak = Rc::downgrade(&quick_paste);
        quick_paste.popup.on_cancel(move || {
            if let Some(qp) = weak.upgrade() {
                qp.cancel();
            }
        });
        let weak = Rc::downgrade(&quick_paste);
        quick_paste.popup.on_remove(move |id| {
            if let Some(qp) = weak.upgrade() {
                if let Ok(id) = id.parse::<u64>() {
                    remove_clip(&qp.registry.borrow(), id);
                }
                qp.refresh();
            }
        });
        let weak = Rc::downgrade(&quick_paste);
        quick_paste.popup.on_query_edited(move || {
            if let Some(qp) = weak.upgrade() {
                qp.refresh();
            }
        });
        let weak = Rc::downgrade(&quick_paste);
        TOGGLE_QUICK_PASTE.with(|toggle| {
            *toggle.borrow_mut() = Some(Box::new(move || {
                if let Some(qp) = weak.upgrade() {
                    qp.toggle();
                }
            }));
        });
        if let Some(clipboard) = registry.borrow().get_as::<clipboard::Clipboard>("clipboard") {
            clipboard.on_quick_paste(|| {
                let _ = slint::invoke_from_event_loop(|| {
                    TOGGLE_QUICK_PASTE.with(|toggle| {
                        if let Some(toggle) = toggle.borrow().as_ref() {
                            toggle();
                        }
                    });
                });
            });
        }
    }
    window.set_displays(models.displays.clone().into());
    window.set_tabs(models.tabs.clone().into());
    window.set_volume_sessions(models.volume_sessions.clone().into());
    window.set_hidden_sessions(models.hidden_sessions.clone().into());
    window.set_clips(models.clips.clone().into());
    window.set_shots(models.shots.clone().into());
    refresh_dashboard(&window, &models, &registry.borrow(), &settings.borrow());

    let last_tray_rect: Rc<Cell<Option<mullion_core::panel_position::ScreenRect>>> =
        Rc::new(Cell::new(None));
    // When the dismiss timer last hid the panel on its own. Set only by
    // that timer - a user-driven hide isn't an auto-dismiss - and read by
    // `toggle_panel` to tell "the user clicked to close" apart from "the
    // user wants it open again". See `should_reopen_after_dismiss`.
    let last_auto_dismiss: Rc<Cell<Option<Instant>>> = Rc::new(Cell::new(None));
    let settings_window = Rc::new(RefCell::new(None::<SettingsWindow>));

    {
        let registry = registry.clone();
        let settings = settings.clone();
        let window_weak = window.as_weak();
        let models = models.clone();
        let settings_window = settings_window.clone();
        window.on_open_settings(move || {
            open_settings_window(
                &registry,
                &settings,
                &window_weak,
                &models,
                &settings_window,
            );
        });
    }

    {
        let keep_awake = keep_awake.clone();
        let tray = tray.clone();
        let window_weak = window.as_weak();
        let labels: Vec<slint::SharedString> =
            mullion_core::keep_awake::CHOICES.iter().map(|(label, _)| (*label).into()).collect();
        window.set_awake_choices(Rc::new(slint::VecModel::from(labels)).into());
        window.on_set_awake(move |choice| {
            let mut awake = keep_awake.borrow_mut();
            set_awake(&mut awake, &tray, choice as usize);
            if let Some(window) = window_weak.upgrade() {
                window.set_awake_status(awake.status(Instant::now()).unwrap_or_default().into());
            }
        });
    }

    {
        let registry = registry.clone();
        window.on_set_volume(move |pid, level| {
            if let Some(mixer) = registry
                .borrow()
                .get_as::<volume_mixer::VolumeMixer>("volume_mixer")
            {
                mixer.set_volume(pid as u32, level);
            }
        });
    }

    {
        let registry = registry.clone();
        window.on_toggle_mute(move |pid, muted| {
            if let Some(mixer) = registry
                .borrow()
                .get_as::<volume_mixer::VolumeMixer>("volume_mixer")
            {
                mixer.set_muted(pid as u32, muted);
            }
        });
    }

    {
        let registry = registry.clone();
        let settings = settings.clone();
        let models = models.clone();
        let window_weak = window.as_weak();
        window.on_set_hidden(move |process_name, hidden| {
            settings
                .borrow_mut()
                .volume_mixer
                .set_hidden(process_name.as_str(), hidden);
            if let Err(e) = settings::save(&settings.borrow()) {
                mullion_module_api::diagnostics::log(&format!("failed to save settings: {e}"));
            }
            if let Some(window) = window_weak.upgrade() {
                refresh_dashboard(&window, &models, &registry.borrow(), &settings.borrow());
            }
        });
    }

    {
        let registry = registry.clone();
        let window_weak = window.as_weak();
        window.on_copy_clip(move |id| {
            let Ok(entry) = id.parse::<u64>() else { return };
            if let Some(clipboard) = registry
                .borrow()
                .get_as::<clipboard::Clipboard>("clipboard")
            {
                if let Err(e) = clipboard.copy_entry(entry) {
                    mullion_module_api::diagnostics::log(&format!("clipboard: {e}"));
                    return;
                }
            }
            if let Some(window) = window_weak.upgrade() {
                flash_copied(&window, id);
            }
        });
    }

    {
        let registry = registry.clone();
        let window_weak = window.as_weak();
        window.on_copy_shot(move |path| {
            if let Some(capture) = registry.borrow().get_as::<capture::Capture>("capture") {
                capture.copy_shot(std::path::PathBuf::from(path.as_str()));
            }
            if let Some(window) = window_weak.upgrade() {
                flash_copied(&window, path);
            }
        });
    }

    {
        let registry = registry.clone();
        let window_weak = window.as_weak();
        let models = models.clone();
        window.on_remove_clip(move |id| {
            let Ok(id) = id.parse::<u64>() else { return };
            remove_clip(&registry.borrow(), id);
            if let Some(window) = window_weak.upgrade() {
                rebuild_lists(&window, &models, &registry.borrow());
            }
        });
    }

    {
        let registry = registry.clone();
        let window_weak = window.as_weak();
        let models = models.clone();
        window.on_remove_shot(move |path| {
            remove_shot(&registry.borrow(), std::path::Path::new(path.as_str()));
            if let Some(window) = window_weak.upgrade() {
                rebuild_lists(&window, &models, &registry.borrow());
            }
        });
    }

    {
        let registry = registry.clone();
        let window_weak = window.as_weak();
        let models = models.clone();
        window.on_show_more_shots(move || {
            if let Some(window) = window_weak.upgrade() {
                models.shots_asked.set(None);
                refresh_shots_tab(&window, &models, &registry.borrow());
            }
        });
    }

    {
        let registry = registry.clone();
        let models = models.clone();
        let window_weak = window.as_weak();
        window.on_clip_query_edited(move || {
            if let Some(window) = window_weak.upgrade() {
                refresh_clips(&window, &models, &registry.borrow());
            }
        });
    }

    {
        let registry = registry.clone();
        window.on_free_wsl_cache(move || {
            if let Some(monitor) = registry.borrow().get_as::<wsl_monitor::WslMonitor>("wsl_monitor") {
                monitor.free_cache();
            }
        });
    }

    {
        let registry = registry.clone();
        window.on_open_wslconfig(move || {
            if let Some(monitor) = registry.borrow().get_as::<wsl_monitor::WslMonitor>("wsl_monitor") {
                monitor.open_wslconfig();
            }
        });
    }

    {
        let registry = registry.clone();
        let models = models.clone();
        let window_weak = window.as_weak();
        window.on_clear_clips(move || {
            if let Some(clipboard) = registry
                .borrow()
                .get_as::<clipboard::Clipboard>("clipboard")
            {
                clipboard.clear_history();
            }
            // The listener clears on its own thread; empty the rows now so
            // the click lands at once.
            models.clips.set_vec(Vec::new());
            if let Some(window) = window_weak.upgrade() {
                window.set_clipboard_count(0);
            }
        });
    }

    {
        let registry = registry.clone();
        window.on_set_master_volume(move |level| {
            if let Some(mixer) = registry
                .borrow()
                .get_as::<volume_mixer::VolumeMixer>("volume_mixer")
            {
                mixer.set_master_volume(level);
            }
        });
    }

    {
        let registry = registry.clone();
        window.on_toggle_master_mute(move |muted| {
            if let Some(mixer) = registry
                .borrow()
                .get_as::<volume_mixer::VolumeMixer>("volume_mixer")
            {
                mixer.set_master_muted(muted);
            }
        });
    }

    {
        let registry = registry.clone();
        window.on_capture_now(move || {
            if let Some(capture) = registry.borrow().get_as::<capture::Capture>("capture") {
                capture.capture_now();
            }
        });
    }

    // The Windows snipping overlay; its snip lands in the history like
    // any other copy.
    window.on_snip_area(|| {
        if let Err(e) = std::process::Command::new("explorer.exe").arg("ms-screenclip:").spawn() {
            mullion_module_api::diagnostics::log(&format!("snip: {e}"));
        }
    });

    window.on_open_captures_folder({
        let registry = registry.clone();
        move || {
            let folder = registry.borrow().get_as::<capture::Capture>("capture").and_then(capture::Capture::folder);
            if let Some(folder) = folder {
                let _ = std::process::Command::new("explorer.exe").arg(folder).spawn();
            }
        }
    });

    {
        let registry = registry.clone();
        window.on_set_display_brightness(move |id, fraction| {
            apply_display_value(&registry, id as usize, fraction, true);
        });
    }

    {
        let registry = registry.clone();
        window.on_set_display_contrast(move |id, fraction| {
            apply_display_value(&registry, id as usize, fraction, false);
        });
    }

    let tray_timer = slint::Timer::default();
    {
        let window_weak = window.as_weak();
        let show_id = tray.show_id.clone();
        let settings_id = tray.settings_id.clone();
        let quit_id = tray.quit_id.clone();
        let registry = registry.clone();
        let settings = settings.clone();
        let settings_window = settings_window.clone();
        let models = models.clone();
        let last_tray_rect = last_tray_rect.clone();
        let last_auto_dismiss = last_auto_dismiss.clone();
        let hover = hover.clone();
        let tray = tray.clone();
        let taskbar_icons = taskbar_icons.clone();
        let keep_awake = keep_awake.clone();
        let mut tips_hidden = false;
        tray_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(200),
            move || {
                while let Ok(event) = tray_menu::menu_event_receiver().try_recv() {
                    if let Some(choice) = tray.awake_choice(&event.id.0) {
                        set_awake(&mut keep_awake.borrow_mut(), &tray, choice);
                    } else if event.id.0 == quit_id {
                        slint::quit_event_loop().ok();
                    } else if event.id.0 == show_id {
                        if let Some(window) = window_weak.upgrade() {
                            show_panel_near_tray(
                                &window,
                                last_tray_rect.get(),
                                &registry,
                                &models,
                                &settings.borrow(),
                            );
                        }
                    } else if event.id.0 == settings_id {
                        open_settings_window(
                            &registry,
                            &settings,
                            &window_weak,
                            &models,
                            &settings_window,
                        );
                    }
                }

                while let Ok(event) = tray_icon::TrayIconEvent::receiver().try_recv() {
                    match &event {
                        tray_icon::TrayIconEvent::Enter { id, rect, .. } => {
                            hover.borrow_mut().enter(id.clone(), to_screen_rect(*rect));
                        }
                        tray_icon::TrayIconEvent::Leave { id, .. } => hover.borrow_mut().leave(id),
                        tray_icon::TrayIconEvent::Click { .. } => hover.borrow_mut().dismiss(),
                        _ => {}
                    }
                    if let tray_icon::TrayIconEvent::Click {
                        rect,
                        button: tray_icon::MouseButton::Left,
                        button_state: tray_icon::MouseButtonState::Up,
                        ..
                    } = event
                    {
                        // Windows sends a separate Click event for
                        // button-down and button-up; acting on Up only
                        // (not both) avoids toggling the panel open then
                        // immediately shut on the same physical click.
                        let screen_rect = to_screen_rect(rect);
                        last_tray_rect.set(Some(screen_rect));
                        if let Some(window) = window_weak.upgrade() {
                            toggle_panel(
                                &window,
                                screen_rect,
                                &last_auto_dismiss,
                                &registry,
                                &models,
                                &settings.borrow(),
                            );
                        }
                    }
                }

                // The card replaces the plain tooltip, so blank the tooltips
                // while the mouse is over an icon or Windows draws both. They
                // keep their text otherwise: it's what screen readers announce.
                let hovering = hover.borrow().hovering();
                if hovering != tips_hidden {
                    tips_hidden = hovering;
                    taskbar_icons.borrow_mut().set_tips(!hovering);
                    if hovering {
                        let _ = tray.tray_icon.set_tooltip(None::<&str>);
                    }
                }
                let panel_open = window_weak.upgrade().is_some_and(|w| w.window().is_visible());
                hover.borrow_mut().tick(panel_open, &registry.borrow(), &settings.borrow());
            },
        );
    }

    // Dashboard tiles show live data at all times (unlike the earlier
    // click-to-expand design) - this refreshes every enabled/running
    // panel-having module's tile on each tick, not just one. The mixer
    // panel, if open, gets the same treatment.
    let panel_timer = slint::Timer::default();
    {
        let window_weak = window.as_weak();
        let registry = registry.clone();
        let settings = settings.clone();
        let tray = tray.clone();
        let models = models.clone();
        let hover = hover.clone();
        let taskbar_icons = taskbar_icons.clone();
        let keep_awake = keep_awake.clone();
        panel_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(500),
            move || {
                // Only while the panel is actually on screen - it spends
                // most of the app's life hidden, and a refresh means COM
                // audio-session enumeration, clipboard rows and
                // fresh models nobody can see. `position_and_show` does one
                // refresh as the panel opens, so it never shows stale data.
                if let Some(window) = window_weak.upgrade() {
                    if window.window().is_visible() {
                        refresh_dashboard(&window, &models, &registry.borrow(), &settings.borrow());
                    }
                }
                if keep_awake.borrow_mut().expire(Instant::now()) {
                    tray.check_awake(0);
                }
                if let Some(window) = window_weak.upgrade() {
                    let status = keep_awake.borrow().status(Instant::now()).unwrap_or_default();
                    window.set_awake_status(status.into());
                }
                let monitor_on = registry.borrow().is_running("sys_monitor");
                let stats = current_stats(&registry.borrow());
                if !hover.borrow().hovering() {
                    let awake = keep_awake.borrow().status(Instant::now());
                    let tooltip = build_tray_tooltip(stats.as_ref(), &settings.borrow().tray_readouts, awake);
                    let _ = tray.tray_icon.set_tooltip(Some(tooltip));
                }
                taskbar_icons.borrow_mut().update(&settings.borrow().taskbar_readouts, monitor_on, stats.as_ref());
                hover.borrow().update(&registry.borrow(), &settings.borrow());
            },
        );
    }

    // Polls rather than subclassing the window procedure - simpler, and
    // consistent with this file's existing Timer-based patterns
    // (tray_timer, panel_timer). 150ms is imperceptible as a dismiss
    // delay but cheap to poll.
    let dismiss_timer = slint::Timer::default();
    {
        let window_weak = window.as_weak();
        let last_auto_dismiss = last_auto_dismiss.clone();
        let registry = registry.clone();
        let models = models.clone();
        let last_tray_rect = last_tray_rect.clone();
        let quick_paste = quick_paste.clone();
        dismiss_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(150),
            move || {
                // A click anywhere else closes the popup, like a menu.
                quick_paste.dismiss_if_unfocused();
                let Some(window) = window_weak.upgrade() else {
                    return;
                };
                // Someone launched the app again while it was already
                // running; treat it as "show me the panel".
                if instance.take_show_request() {
                    show_panel_near_tray(
                        &window,
                        last_tray_rect.get(),
                        &registry,
                        &models,
                        &settings.borrow(),
                    );
                    return;
                }
                if !window.window().is_visible() {
                    return;
                }
                if foreground_is_own_process() {
                    return;
                }
                let _ = window.window().hide();
                last_auto_dismiss.set(Some(Instant::now()));
            },
        );
    }

    slint::run_event_loop_until_quit().expect("event loop failed");

    registry.borrow_mut().shutdown_all();
    drop(tray);
}

fn to_screen_rect(rect: tray_icon::Rect) -> mullion_core::panel_position::ScreenRect {
    mullion_core::panel_position::ScreenRect {
        x: rect.position.x,
        y: rect.position.y,
        width: rect.size.width as f64,
        height: rect.size.height as f64,
    }
}

fn primary_screen_size() -> mullion_core::panel_position::ScreenSize {
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
    let (width, height) =
        unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    mullion_core::panel_position::ScreenSize {
        width: width as f64,
        height: height as f64,
    }
}

/// The panel's logical size as declared by `MainWindow`'s
/// `preferred-width`/`preferred-height` in `ui/src/main_window.slint`.
/// Slint exposes no way to read those back at runtime, so this mirrors
/// them by hand and has to be updated alongside the .slint file; it is
/// only ever a fallback (see `resolve_panel_size`), so drifting by a few
/// pixels costs a slightly-off first open, not a broken panel.
const PANEL_PREFERRED_LOGICAL_SIZE: mullion_core::panel_position::ScreenSize =
    mullion_core::panel_position::ScreenSize { width: 460.0, height: 620.0 };

/// Positions the panel using `tray_rect` (the tray icon's on-screen
/// bounds), refreshes its contents, and shows it.
fn position_and_show(
    window: &MainWindow,
    tray_rect: mullion_core::panel_position::ScreenRect,
    registry: &Rc<RefCell<ModuleRegistry>>,
    models: &DashboardModels,
    settings: &Settings,
) {
    // Re-read every open, so a Windows accent change shows without a restart.
    push_accent(window.global::<Theme>(), settings);
    let handle = window.window();
    // Windows can restore this window's size from its own window-placement
    // memory (keyed by exe path/window identity) on a fresh launch,
    // silently overriding whatever `preferred-width`/`preferred-height`
    // the .slint file declares - observed directly: bumping those values
    // and relaunching had no visible effect once the window had been
    // created once before on this machine. Forcing the size explicitly on
    // every show, rather than trusting `handle.size()` or the OS's initial
    // window-creation size, makes the panel's size solely this app's
    // decision.
    let scale_factor = handle.scale_factor() as f64;
    let panel_size = mullion_core::panel_position::resolve_panel_size(
        PANEL_PREFERRED_LOGICAL_SIZE,
        scale_factor,
    );
    handle.set_size(slint::PhysicalSize::new(
        panel_size.width as u32,
        panel_size.height as u32,
    ));
    let position = mullion_core::panel_position::compute_panel_position(
        tray_rect,
        panel_size,
        primary_screen_size(),
    );
    handle.set_position(slint::PhysicalPosition::new(position.x as i32, position.y as i32));

    // The 500ms panel timer only refreshes while the panel is visible, so
    // fill the tiles in before the first frame rather than opening on data
    // frozen at whatever it was when the panel was last closed.
    models.shots_asked.set(None);
    refresh_dashboard(window, models, &registry.borrow(), settings);

    let _ = handle.show();

    // Don't leave activation entirely to winit's defaults: if the panel
    // came up without the foreground, the dismiss timer would hide it
    // again within a tick and the panel would just blink. This is the same
    // thing tray-icon does before showing its own menu.
    if let Some(hwnd) = window_hwnd(window.window()) {
        // The HWND only exists once the window has been shown, so the
        // backdrop goes on here, once. Transparency is re-read every open
        // so flipping it in Windows takes effect without a restart.
        thread_local!(static GLASS_APPLIED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) });
        let applied = GLASS_APPLIED.with(|cell| {
            let ok = cell.get().unwrap_or_else(|| mullion_core::glass::apply(hwnd));
            cell.set(Some(ok));
            ok
        });
        mullion_core::glass::strip_caption_buttons(hwnd);
        window.set_glass(applied && mullion_core::glass::transparency_enabled());
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(hwnd);
        }
    }
}

/// Paints `theme` (one window's `Theme` global) in the configured accent.
fn push_accent(theme: Theme<'_>, settings: &Settings) {
    use mullion_core::accent::{self, Accent};
    let rgb = accent::resolve(Accent::parse(&settings.appearance.accent), accent::windows_accent);
    theme.set_accent(rgb_color(rgb));
}

fn rgb_color(rgb: u32) -> slint::Color {
    slint::Color::from_rgb_u8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

/// Puts the glass backdrop on a framed window (Settings) after it is shown; returns whether its Slint background should
/// be the translucent tint.
fn frost(window: &slint::Window) -> bool {
    window_hwnd(window).is_some_and(mullion_core::glass::apply)
        && mullion_core::glass::transparency_enabled()
}

/// Frosts a Settings or Clipboard window just after `show()`. On a first
/// show the native window doesn't exist until the event loop gets to it, so
/// frosting straight away found no HWND and left the window opaque and
/// square. A frameless window also loses the caption buttons winit puts
/// back on every show.
fn frost_when_shown<C: slint::ComponentHandle + 'static>(
    component: &C,
    frameless: bool,
    set_glass: fn(&C, bool),
) {
    let weak = component.as_weak();
    slint::Timer::single_shot(std::time::Duration::ZERO, move || {
        let Some(component) = weak.upgrade() else { return };
        if frameless {
            if let Some(hwnd) = window_hwnd(component.window()) {
                mullion_core::glass::strip_caption_buttons(hwnd);
            }
        }
        set_glass(&component, frost(component.window()));
    });
}

/// Starts a native window move, as if the press landed on a title bar.
fn drag_by_caption(hwnd: windows::Win32::Foundation::HWND) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, HTCAPTION, WM_NCLBUTTONDOWN};
    unsafe {
        let _ = ReleaseCapture();
        SendMessageW(hwnd, WM_NCLBUTTONDOWN, Some(WPARAM(HTCAPTION as usize)), Some(LPARAM(0)));
    }
}

/// Settings' accent swatches: (id, label, rgb, selected), Windows first.
/// `windows_rgb` is the live Windows accent, so that swatch shows it.
fn accent_rows(selected: &str, windows_rgb: u32) -> Vec<(&'static str, &'static str, u32, bool)> {
    use mullion_core::accent::Accent;
    let selected = Accent::parse(selected);
    Accent::ALL
        .into_iter()
        .map(|accent| {
            let label = match accent {
                Accent::Windows => "Windows accent",
                Accent::Copper => "Copper",
                Accent::Blue => "Blue",
                Accent::Mint => "Mint",
                Accent::Violet => "Violet",
            };
            let rgb = accent.builtin_rgb().unwrap_or(windows_rgb);
            (accent.id(), label, rgb, accent == selected)
        })
        .collect()
}

/// Used by the tray menu's "Show Mullion" item, which has no click
/// position of its own - falls back to the primary screen's bottom-right
/// corner if the tray icon's rect hasn't been observed yet (e.g. before
/// the very first hover or click).
fn show_panel_near_tray(
    window: &MainWindow,
    tray_rect: Option<mullion_core::panel_position::ScreenRect>,
    registry: &Rc<RefCell<ModuleRegistry>>,
    models: &DashboardModels,
    settings: &Settings,
) {
    let screen_size = primary_screen_size();
    let tray_rect = tray_rect.unwrap_or(mullion_core::panel_position::ScreenRect {
        x: screen_size.width - 8.0,
        y: screen_size.height - 8.0,
        width: 0.0,
        height: 0.0,
    });
    position_and_show(window, tray_rect, registry, models, settings);
}

/// Left-click handler: hides the panel if it's already open, otherwise
/// positions and shows it - unless the dismiss timer beat the click to it,
/// in which case the click has already had its effect and is absorbed.
fn toggle_panel(
    window: &MainWindow,
    tray_rect: mullion_core::panel_position::ScreenRect,
    last_auto_dismiss: &Cell<Option<Instant>>,
    registry: &Rc<RefCell<ModuleRegistry>>,
    models: &DashboardModels,
    settings: &Settings,
) {
    if window.window().is_visible() {
        let _ = window.window().hide();
        last_auto_dismiss.set(None);
        return;
    }

    let since_dismiss = last_auto_dismiss.get().map(|at| at.elapsed());
    if !mullion_core::panel_position::should_reopen_after_dismiss(
        since_dismiss,
        mullion_core::panel_position::DISMISS_DEBOUNCE,
    ) {
        // Cleared so a *second*, deliberate click within the same window
        // still opens the panel instead of being absorbed as well.
        last_auto_dismiss.set(None);
        return;
    }

    position_and_show(window, tray_rect, registry, models, settings);
}

/// Whether the window the user is currently working in belongs to this
/// process. Settings and the volume mixer are separate
/// windows of this same app that the panel itself opens, so comparing
/// against the panel's exact HWND would dismiss the panel the moment one
/// of them takes focus.
///
/// A null foreground window - which Windows reports while activation is
/// being handed over - counts as ours: nothing has actually taken focus
/// away yet, and dismissing on that transient state would close the panel
/// out from under its own activation.
fn foreground_is_own_process() -> bool {
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

    let foreground = unsafe { GetForegroundWindow() };
    if foreground.is_invalid() {
        return true;
    }
    let mut process_id = 0u32;
    unsafe { GetWindowThreadProcessId(foreground, Some(&mut process_id)) };
    // A zero process id means the call failed; treat an unidentifiable
    // foreground window as somebody else's.
    process_id != 0 && process_id == unsafe { GetCurrentProcessId() }
}

/// The panel's own HWND, via Slint's raw-window-handle integration.
/// Returns `None` before the window has ever been shown (no platform
/// window exists yet) or on any non-Win32 backend.
fn window_hwnd(window: &slint::Window) -> Option<windows::Win32::Foundation::HWND> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle: slint::WindowHandle = window.window_handle();
    let raw = handle.window_handle().ok()?;
    match raw.as_raw() {
        RawWindowHandle::Win32(win32) => {
            Some(windows::Win32::Foundation::HWND(win32.hwnd.get() as *mut core::ffi::c_void))
        }
        _ => None,
    }
}

/// Shows the settings window, creating it on first use. Held in `slot` so
/// repeated opens (tray menu or the dashboard's Settings button) reuse the
/// same window instead of leaking a new one every click.
fn open_settings_window(
    registry: &Rc<RefCell<ModuleRegistry>>,
    settings: &Rc<RefCell<Settings>>,
    main_window_weak: &slint::Weak<MainWindow>,
    models: &DashboardModels,
    slot: &Rc<RefCell<Option<SettingsWindow>>>,
) {
    let mut slot_ref = slot.borrow_mut();
    if let Some(existing) = slot_ref.as_ref() {
        refresh_settings_rows(existing, &registry.borrow(), &settings.borrow());
        push_accent(existing.global::<Theme>(), &settings.borrow());
        let _ = existing.show();
        frost_when_shown(existing, true, SettingsWindow::set_glass);
        return;
    }

    let settings_window = SettingsWindow::new().expect("failed to create settings window");
    push_accent(settings_window.global::<Theme>(), &settings.borrow());
    refresh_settings_rows(&settings_window, &registry.borrow(), &settings.borrow());

    {
        let slot = slot.clone();
        settings_window.on_toggle_autostart(move |enabled| {
            // The Run key is the single source of truth, shared with the
            // installer's "start at login" option - so this reads back
            // what actually landed rather than trusting the click.
            let error = match mullion_core::autostart::set_enabled(enabled) {
                Ok(()) => String::new(),
                Err(e) => e,
            };
            if let Some(settings_window) = slot.borrow().as_ref() {
                settings_window.set_autostart_enabled(mullion_core::autostart::is_enabled());
                settings_window.set_autostart_error(error.into());
            }
        });
    }

    {
        let registry = registry.clone();
        let settings = settings.clone();
        let main_window_weak = main_window_weak.clone();
        let models = models.clone();
        let slot = slot.clone();
        settings_window.on_toggle_module(move |id, enabled| {
            let mut registry = registry.borrow_mut();
            // The switch always reflects the user's intent, even if the
            // module itself failed to actually start - the "Failed to
            // start" hint shows the real state, so a failure here doesn't
            // masquerade as "your click did nothing".
            if let Err(e) = registry.set_enabled(id.as_str(), enabled) {
                mullion_module_api::diagnostics::log(&format!("module toggle: {e}"));
            }
            settings.borrow_mut().modules.set(id.as_str(), enabled);
            if let Err(e) = settings::save(&settings.borrow()) {
                mullion_module_api::diagnostics::log(&format!("failed to save settings: {e}"));
            }
            if let Some(settings_window) = slot.borrow().as_ref() {
                refresh_settings_rows(settings_window, &registry, &settings.borrow());
            }
            if let Some(main_window) = main_window_weak.upgrade() {
                refresh_dashboard(&main_window, &models, &registry, &settings.borrow());
            }
        });
    }

    {
        let settings = settings.clone();
        let registry = registry.clone();
        let slot = slot.clone();
        settings_window.on_toggle_tray_readout(move |key, enabled| {
            settings
                .borrow_mut()
                .set_tray_readout_enabled(key.as_str(), enabled);
            if let Err(e) = settings::save(&settings.borrow()) {
                mullion_module_api::diagnostics::log(&format!("failed to save settings: {e}"));
            }
            if let Some(settings_window) = slot.borrow().as_ref() {
                refresh_settings_rows(settings_window, &registry.borrow(), &settings.borrow());
            }
        });
    }

    {
        let settings = settings.clone();
        let registry = registry.clone();
        let slot = slot.clone();
        settings_window.on_toggle_taskbar_readout(move |key, enabled| {
            settings
                .borrow_mut()
                .set_taskbar_readout_enabled(key.as_str(), enabled);
            if let Err(e) = settings::save(&settings.borrow()) {
                mullion_module_api::diagnostics::log(&format!("failed to save settings: {e}"));
            }
            if let Some(settings_window) = slot.borrow().as_ref() {
                refresh_settings_rows(settings_window, &registry.borrow(), &settings.borrow());
            }
        });
    }

    {
        let settings = settings.clone();
        let registry = registry.clone();
        let main_window_weak = main_window_weak.clone();
        let slot = slot.clone();
        settings_window.on_pick_accent(move |id| {
            settings.borrow_mut().appearance.accent = id.to_string();
            let settings = settings.borrow();
            if let Err(e) = settings::save(&settings) {
                mullion_module_api::diagnostics::log(&format!("failed to save settings: {e}"));
            }
            if let Some(main_window) = main_window_weak.upgrade() {
                push_accent(main_window.global::<Theme>(), &settings);
            }
            if let Some(settings_window) = slot.borrow().as_ref() {
                push_accent(settings_window.global::<Theme>(), &settings);
                refresh_settings_rows(settings_window, &registry.borrow(), &settings);
            }
        });
    }

    settings_window.on_quit(|| {
        slint::quit_event_loop().ok();
    });

    {
        let weak = settings_window.as_weak();
        settings_window.on_drag_window(move || {
            if let Some(hwnd) = weak.upgrade().and_then(|w| window_hwnd(w.window())) {
                drag_by_caption(hwnd);
            }
        });
    }
    {
        let weak = settings_window.as_weak();
        settings_window.on_close_window(move || {
            if let Some(w) = weak.upgrade() {
                let _ = w.hide();
            }
        });
    }

    let _ = settings_window.show();
    frost_when_shown(&settings_window, true, SettingsWindow::set_glass);
    *slot_ref = Some(settings_window);
}

/// Rebuilds the Clipboard tab's rows when the history changed, the search
/// changed, or 30 s passed (so "2m ago" moves on); otherwise does nothing,
/// which keeps a twice-a-second refresh cheap.
fn refresh_clips(window: &MainWindow, models: &DashboardModels, registry: &ModuleRegistry) {
    if !registry.is_running("clipboard") {
        return;
    }
    let Some(clipboard) = registry.get_as::<clipboard::Clipboard>("clipboard") else {
        return;
    };
    let generation = clipboard.generation();
    let query = window.get_clip_query().to_string();
    let fresh = models.clips_built.borrow().as_ref().is_some_and(|(g, q, at)| {
        *g == generation && *q == query && at.elapsed() < Duration::from_secs(30)
    });
    if fresh {
        return;
    }
    *models.clips_built.borrow_mut() = Some((generation, query.clone(), Instant::now()));

    let now = unix_now();
    let all = clipboard.search("");
    let mut thumbs = models.thumbs.borrow_mut();
    thumbs.retain(|id, _| all.iter().any(|e| e.id == *id));
    let mut row = |e: &clipboard::EntryView| clip_row(e, now, &mut thumbs);
    window.set_clipboard_count(all.len() as i32);
    let rows: Vec<ClipRow> = if query.is_empty() {
        all.iter().map(&mut row).collect()
    } else {
        clipboard.search(&query).iter().map(&mut row).collect()
    };
    sync_ordered_rows(&models.clips, rows, |r| r.id.clone());
}

/// Removes clipboard entry `id`; if it was a picture, its saved copies in
/// the Screenshots folder go to the Recycle Bin too.
fn remove_clip(registry: &ModuleRegistry, id: u64) {
    let Some(clipboard) = registry.get_as::<clipboard::Clipboard>("clipboard") else { return };
    // Read before removing: the entry is gone after.
    let copied_at = clipboard.search("").iter().find(|e| e.id == id).map(|e| e.copied_at);
    let Some(hash) = clipboard.remove(id) else { return };
    if let (Some(copied_at), Some(capture)) = (copied_at, registry.get_as::<capture::Capture>("capture")) {
        if registry.is_running("capture") {
            capture.recycle_matching(hash, copied_at);
        }
    }
}

/// Sends the screenshot at `path` to the Recycle Bin, and drops the
/// clipboard entries showing the same picture.
fn remove_shot(registry: &ModuleRegistry, path: &std::path::Path) {
    let Some(capture) = registry.get_as::<capture::Capture>("capture") else { return };
    let Some(hash) = capture.recycle_shot(path) else { return };
    if registry.is_running("clipboard") {
        if let Some(clipboard) = registry.get_as::<clipboard::Clipboard>("clipboard") {
            clipboard.remove_matching(hash);
        }
    }
}

/// Rebuilds the Clipboard and Screenshots lists now, after a removal,
/// rather than at the next tick.
fn rebuild_lists(window: &MainWindow, models: &DashboardModels, registry: &ModuleRegistry) {
    *models.clips_built.borrow_mut() = None;
    models.shots_built.set(None);
    refresh_clips(window, models, registry);
    refresh_shots_tab(window, models, registry);
}

/// Shows "Copied" on the row or tile `id` for a moment.
fn flash_copied(window: &MainWindow, id: slint::SharedString) {
    window.set_copied_id(id.clone());
    let window_weak = window.as_weak();
    slint::Timer::single_shot(Duration::from_millis(1200), move || {
        if let Some(window) = window_weak.upgrade() {
            if window.get_copied_id() == id {
                window.set_copied_id("".into());
            }
        }
    });
}

/// Whether to have the gallery re-read the Screenshots folder: as the
/// panel opens (`last` is cleared then), and every 2 s while the
/// Screenshots tab (3) is the one showing.
fn should_ask_for_shots(last: Option<Instant>, tab: i32, now: Instant) -> bool {
    match last {
        None => true,
        Some(at) => tab == 3 && now.duration_since(at) >= Duration::from_secs(2),
    }
}

/// Keeps the Screenshots tab in step with the gallery: asks it to re-read
/// the folder when `should_ask_for_shots` says, and rebuilds the tiles when
/// its output or the tile limit changed, or every 30 s for the ages.
fn refresh_shots_tab(window: &MainWindow, models: &DashboardModels, registry: &ModuleRegistry) {
    if !registry.is_running("capture") {
        return;
    }
    let Some(capture) = registry.get_as::<capture::Capture>("capture") else {
        return;
    };
    let limit = window.get_shots_limit();
    let now = Instant::now();
    if should_ask_for_shots(models.shots_asked.get(), window.get_effective_tab(), now) {
        models.shots_asked.set(Some(now));
        capture.refresh_shots(limit.max(0) as usize);
    }
    let (generation, total, views) = capture.shots();
    let fresh = models.shots_built.get().is_some_and(|(g, l, at)| {
        g == generation && l == limit && now.duration_since(at) < Duration::from_secs(30)
    });
    if fresh {
        return;
    }
    models.shots_built.set(Some((generation, limit, now)));
    window.set_shots_total(total as i32);
    let mut thumbs = models.shot_thumbs.borrow_mut();
    thumbs.retain(|path, _| views.iter().any(|v| v.thumb.as_ref() == Some(path)));
    let pairs = shot_pairs(&views, unix_now(), &mut thumbs);
    sync_ordered_rows(&models.shots, pairs, |p| (p.left.id.clone(), p.right.id.clone()));
}

/// The tiles, two to a row, in the gallery's order (newest first).
fn shot_pairs(
    views: &[capture::ShotView],
    now: u64,
    thumbs: &mut std::collections::HashMap<std::path::PathBuf, slint::Image>,
) -> Vec<ShotPair> {
    let rows: Vec<ShotRow> = views
        .iter()
        .map(|v| {
            let saved = v.modified.duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
            ShotRow {
                id: v.path.to_string_lossy().as_ref().into(),
                thumb: v.thumb.as_ref().map(|t| cached_thumb(thumbs, t.clone(), t)).unwrap_or_default(),
                age: clipboard::relative_time(now, saved).into(),
            }
        })
        .collect();
    rows.chunks(2)
        .map(|pair| ShotPair {
            left: pair[0].clone(),
            right: pair.get(1).cloned().unwrap_or_default(),
            has_right: pair.len() == 2,
        })
        .collect()
}

thread_local! {
    /// Opens or closes the quick-paste popup; set once in `main`. The hotkey
    /// fires on another thread, which can only post a plain closure back to
    /// this one, so the popup's state is reached through here.
    static TOGGLE_QUICK_PASTE: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
}

/// How many matches the popup lists. Past this, typing is quicker than
/// scrolling.
const QUICK_PASTE_ROWS: usize = 50;

/// The quick-paste popup and the window it pastes into.
struct QuickPasteState {
    popup: QuickPaste,
    /// The window that had focus when the hotkey was pressed.
    target: Cell<Option<windows::Win32::Foundation::HWND>>,
    /// Focus takes a moment to arrive, so the focus-loss check waits.
    opened_at: Cell<Instant>,
    models: DashboardModels,
    registry: Rc<RefCell<ModuleRegistry>>,
    settings: Rc<RefCell<Settings>>,
}

impl QuickPasteState {
    fn is_open(&self) -> bool {
        self.popup.window().is_visible()
    }

    fn toggle(&self) {
        if self.is_open() {
            self.cancel();
        } else {
            self.open();
        }
    }

    fn open(&self) {
        use windows::Win32::Foundation::POINT;
        use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetForegroundWindow};

        let foreground = unsafe { GetForegroundWindow() };
        // Opened over Mullion's own panel there's nowhere to paste: it only copies.
        self.target.set((!foreground.is_invalid() && !foreground_is_own_process()).then_some(foreground));

        push_accent(self.popup.global::<Theme>(), &self.settings.borrow());
        self.popup.invoke_reset();
        self.refresh();

        let handle = self.popup.window();
        const LOGICAL: (f32, f32) = (380.0, 420.0); // quick_paste.slint's preferred size
        handle.set_size(slint::LogicalSize::new(LOGICAL.0, LOGICAL.1));
        let mut cursor = POINT::default();
        let _ = unsafe { GetCursorPos(&mut cursor) };
        let scale = mullion_core::panel_position::resolve_panel_size(
            mullion_core::panel_position::ScreenSize { width: LOGICAL.0 as f64, height: LOGICAL.1 as f64 },
            handle.scale_factor() as f64,
        );
        let at = mullion_core::panel_position::place_at_point(
            mullion_core::panel_position::ScreenPoint { x: cursor.x as f64, y: cursor.y as f64 },
            scale,
            work_area_at(cursor),
        );
        handle.set_position(slint::PhysicalPosition::new(at.x as i32, at.y as i32));
        let _ = handle.show();
        self.opened_at.set(Instant::now());
        frost_when_shown(&self.popup, true, QuickPaste::set_glass);
        // On the first open the native window only exists once the event
        // loop has had a turn, so focus is taken then.
        let popup = self.popup.as_weak();
        slint::Timer::single_shot(Duration::ZERO, move || {
            if let Some(hwnd) = popup.upgrade().and_then(|p| window_hwnd(p.window())) {
                take_foreground(hwnd);
            }
        });
    }

    /// The history's newest matches for the search box.
    fn refresh(&self) {
        let registry = self.registry.borrow();
        let Some(clipboard) = registry.get_as::<clipboard::Clipboard>("clipboard") else { return };
        let now = unix_now();
        let mut thumbs = self.models.thumbs.borrow_mut();
        let rows: Vec<ClipRow> = clipboard
            .search(&self.popup.get_query())
            .iter()
            .take(QUICK_PASTE_ROWS)
            .map(|e| clip_row(e, now, &mut thumbs))
            .collect();
        self.popup.set_rows(Rc::new(slint::VecModel::from(rows)).into());
    }

    /// Esc, or the hotkey again: close and hand focus back.
    fn cancel(&self) {
        let _ = self.popup.window().hide();
        if let Some(target) = self.target.take() {
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(target);
            }
        }
    }

    /// Focus went elsewhere: close without stealing it back.
    fn dismiss_if_unfocused(&self) {
        use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
        let settled = self.opened_at.get().elapsed() > Duration::from_millis(400);
        if settled && self.is_open() && window_hwnd(self.popup.window()) != Some(unsafe { GetForegroundWindow() }) {
            self.target.set(None);
            let _ = self.popup.window().hide();
        }
    }

    /// Puts entry `id` on the clipboard, gives focus back to the target
    /// window, and pastes there once the copy has landed.
    fn pick(&self, id: &str) {
        use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;
        let Ok(id) = id.parse::<u64>() else { return };
        let before = unsafe { GetClipboardSequenceNumber() };
        let copied = self
            .registry
            .borrow()
            .get_as::<clipboard::Clipboard>("clipboard")
            .map(|c| c.copy_entry(id));
        let _ = self.popup.window().hide();
        if let Some(Err(e)) = copied {
            mullion_module_api::diagnostics::log(&format!("quick paste: {e}"));
            self.target.set(None);
            return;
        }
        let Some(target) = self.target.take() else { return };
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(target);
        }
        paste_when_ready(before, Instant::now());
    }
}

/// Sends Ctrl+V once the clipboard has changed since `before` (an image is
/// decoded on a thread, so it lands a moment later) and the hotkey's Alt and
/// Win keys are up - pressed with them, Ctrl+V would be a different chord.
/// Gives up after a second and a half.
fn paste_when_ready(before: u32, started: Instant) {
    use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LWIN, VK_MENU, VK_RWIN};
    let held = |key: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY| unsafe {
        GetAsyncKeyState(key.0 as i32) < 0
    };
    let landed = unsafe { GetClipboardSequenceNumber() } != before;
    let released = !held(VK_MENU) && !held(VK_LWIN) && !held(VK_RWIN);
    // A short floor too, so the target has its focus back before the keys arrive.
    if landed && released && started.elapsed() >= Duration::from_millis(60) {
        send_ctrl_v();
    } else if started.elapsed() < Duration::from_millis(1500) {
        slint::Timer::single_shot(Duration::from_millis(20), move || paste_when_ready(before, started));
    } else {
        mullion_module_api::diagnostics::log("quick paste: copied, but gave up waiting to paste");
    }
}

fn send_ctrl_v() {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
        VIRTUAL_KEY, VK_CONTROL,
    };
    let key = |vk: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, dwFlags: flags, ..Default::default() } },
    };
    let v = VIRTUAL_KEY(u16::from(b'V'));
    let inputs = [
        key(VK_CONTROL, KEYBD_EVENT_FLAGS(0)),
        key(v, KEYBD_EVENT_FLAGS(0)),
        key(v, KEYEVENTF_KEYUP),
        key(VK_CONTROL, KEYEVENTF_KEYUP),
    ];
    // An elevated target (an admin terminal, say) refuses input from a
    // normal process; the entry is still on the clipboard for Ctrl+V.
    unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
}

/// Brings `hwnd` to the front with the keyboard. Windows only lets the
/// foreground app hand focus over, so this borrows the current foreground
/// thread's input state for the call.
fn take_foreground(hwnd: windows::Win32::Foundation::HWND) {
    use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, SetForegroundWindow,
    };
    unsafe {
        let foreground_thread = GetWindowThreadProcessId(GetForegroundWindow(), None);
        let this_thread = GetCurrentThreadId();
        let attach = foreground_thread != 0 && foreground_thread != this_thread;
        if attach {
            let _ = AttachThreadInput(this_thread, foreground_thread, true);
        }
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        if attach {
            let _ = AttachThreadInput(this_thread, foreground_thread, false);
        }
    }
}

/// The usable area (minus the taskbar) of the monitor under `point`.
fn work_area_at(point: windows::Win32::Foundation::POINT) -> mullion_core::panel_position::ScreenRect {
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = unsafe { GetMonitorInfoW(MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST), &mut info) };
    let r = info.rcWork;
    mullion_core::panel_position::ScreenRect {
        x: r.left as f64,
        y: r.top as f64,
        width: (r.right - r.left) as f64,
        height: (r.bottom - r.top) as f64,
    }
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// One history entry as the panel and the quick-paste popup show it.
fn clip_row(
    e: &clipboard::EntryView,
    now: u64,
    thumbs: &mut std::collections::HashMap<u64, slint::Image>,
) -> ClipRow {
    ClipRow {
        id: e.id.to_string().into(),
        is_image: e.text.is_none(),
        text: e.text.as_deref().map(|t| clipboard::preview(t, 160)).unwrap_or_default().into(),
        thumb: e.thumb.as_deref().map(|p| cached_thumb(thumbs, e.id, p)).unwrap_or_default(),
        size: if e.text.is_none() { format!("{}\u{d7}{}", e.width, e.height) } else { String::new() }.into(),
        age: clipboard::relative_time(now, e.copied_at).into(),
    }
}

/// The decoded thumbnail for `id`, read from `path` only the first
/// time. A failed read isn't cached, so a thumb still being written shows
/// on the next rebuild.
fn cached_thumb<K: std::hash::Hash + Eq>(
    cache: &mut std::collections::HashMap<K, slint::Image>,
    id: K,
    path: &std::path::Path,
) -> slint::Image {
    if let Some(image) = cache.get(&id) {
        return image.clone();
    }
    let Ok(image) = slint::Image::load_from_path(path) else {
        return slint::Image::default();
    };
    cache.insert(id, image.clone());
    image
}

/// Like `sync_rows`, but the model ends in `new_rows`' order: in place
/// while the keys line up (so the cards under the pointer stay put), a
/// full replace when a row moved or arrived.
fn sync_ordered_rows<T, K>(model: &slint::VecModel<T>, new_rows: Vec<T>, key: impl Fn(&T) -> K)
where
    T: Clone + PartialEq + 'static,
    K: PartialEq,
{
    if model.iter().map(|r| key(&r)).eq(new_rows.iter().map(&key)) {
        sync_rows(model, new_rows, key);
    } else {
        model.set_vec(new_rows);
    }
}

/// Reconciles `model` to `new_rows` using row-level updates
/// (`set_row_data`/`push`/`remove`) instead of a full replace, matching rows
/// by whatever `key` returns.
///
/// A full replace (`VecModel::set_vec` or swapping in a new model) fires a
/// model "reset", which tears down and recreates every row's widgets -
/// including a per-app volume box the user might be mid-typing into, or a
/// slider they are mid-drag on. Row order isn't preserved on reshuffle (new
/// rows are appended), which is an acceptable tradeoff for keeping existing
/// rows' widgets alive.
fn sync_rows<T, K>(model: &slint::VecModel<T>, new_rows: Vec<T>, key: impl Fn(&T) -> K)
where
    T: Clone + PartialEq + 'static,
    K: PartialEq,
{
    let mut i = 0;
    while i < model.row_count() {
        let still_present = model
            .row_data(i)
            .map(|row| new_rows.iter().any(|r| key(r) == key(&row)))
            .unwrap_or(false);
        if still_present {
            i += 1;
        } else {
            model.remove(i);
        }
    }

    for new_row in new_rows {
        let existing_index = (0..model.row_count())
            .find(|&i| model.row_data(i).is_some_and(|row| key(&row) == key(&new_row)));
        match existing_index {
            Some(index) => {
                // Only write when something actually changed: `set_row_data`
                // notifies the view unconditionally.
                if model.row_data(index).as_ref() != Some(&new_row) {
                    model.set_row_data(index, new_row);
                }
            }
            None => model.push(new_row),
        }
    }
}

fn refresh_settings_rows(window: &SettingsWindow, registry: &ModuleRegistry, settings: &Settings) {
    let hotkey_rows: Vec<HotkeyRow> = HOTKEY_DESCRIPTIONS
        .iter()
        .filter_map(|(action, description)| {
            let binding = settings.hotkeys.get(action)?;
            Some(HotkeyRow {
                description: (*description).into(),
                binding: binding.to_string().into(),
            })
        })
        .collect();
    window.set_hotkeys(Rc::new(slint::VecModel::from(hotkey_rows)).into());

    window.set_autostart_enabled(mullion_core::autostart::is_enabled());
    let windows_rgb = mullion_core::accent::resolve(
        mullion_core::accent::Accent::Windows,
        mullion_core::accent::windows_accent,
    );
    let accents: Vec<AccentRow> = accent_rows(&settings.appearance.accent, windows_rgb)
        .into_iter()
        .map(|(id, label, rgb, selected)| AccentRow {
            id: id.into(),
            label: label.into(),
            colour: rgb_color(rgb),
            selected,
        })
        .collect();
    window.set_accents(Rc::new(slint::VecModel::from(accents)).into());
    let rows: Vec<ModuleRow> = registry
        .names()
        .map(|name| ModuleRow {
            id: name.into(),
            display_name: display_name(name).into(),
            description: description(name).into(),
            enabled: settings.modules.get(name),
            running: registry.is_running(name),
        })
        .collect();
    window.set_modules(Rc::new(slint::VecModel::from(rows)).into());

    let readouts: Vec<TrayReadoutRow> = TRAY_READOUTS
        .iter()
        .map(|(key, label)| TrayReadoutRow {
            key: (*key).into(),
            label: (*label).into(),
            enabled: settings.is_tray_readout_enabled(key),
            dot: slint::Color::default(),
        })
        .collect();
    window.set_tray_readouts(Rc::new(slint::VecModel::from(readouts)).into());

    let taskbar: Vec<TrayReadoutRow> = mullion_core::taskbar_readout::READOUTS
        .iter()
        .map(|(key, label)| TrayReadoutRow {
            key: (*key).into(),
            label: (*label).into(),
            enabled: settings.is_taskbar_readout_enabled(key),
            dot: readout_color(key),
        })
        .collect();
    window.set_taskbar_readouts(Rc::new(slint::VecModel::from(taskbar)).into());
}

thread_local! {
    /// How the window being constructed right now should be made; the
    /// backend hook below reads it, so it changes that window and no other.
    static CREATING: Cell<PopupKind> = const { Cell::new(PopupKind::Normal) };
}

#[derive(Clone, Copy)]
enum PopupKind {
    Normal,
    /// No taskbar button: a transient popup.
    Popup,
    /// No taskbar button and never activated: the hover card.
    Inactive,
}

/// Builds a component with `CREATING` set to `kind` for its window.
fn create_as<T>(kind: PopupKind, create: impl FnOnce() -> T) -> T {
    CREATING.set(kind);
    let created = create();
    CREATING.set(PopupKind::Normal);
    created
}

/// Selects Slint's winit backend explicitly, for its window-attributes
/// hook: popups get no taskbar button, and the hover card is created
/// inactive, so even its first show leaves the user's app focused.
fn select_backend() {
    use slint::winit_030::winit::platform::windows::WindowAttributesExtWindows;
    let selected = slint::BackendSelector::new()
        .with_winit_window_attributes_hook(|attributes| match CREATING.get() {
            PopupKind::Normal => attributes,
            PopupKind::Popup => attributes.with_skip_taskbar(true),
            PopupKind::Inactive => attributes.with_active(false).with_skip_taskbar(true),
        })
        .select();
    if let Err(e) = selected {
        mullion_module_api::diagnostics::log(&format!("backend: {e}"));
    }
}

/// How long the mouse rests on a tray icon before the card appears - about
/// Windows' own tooltip delay, so sweeping across the tray doesn't flash it.
const HOVER_DELAY: Duration = Duration::from_millis(350);

/// The hover card that replaces the tray icons' plain tooltip, and where the
/// mouse is. Slint shows the card once, to create its window; after that
/// it is shown and hidden with Win32 calls, because Slint's own `show()`
/// activates the window and would pull focus from the app being used.
struct Hover {
    card: HoverCard,
    /// The hovered icon, its bounds, and when the mouse got there.
    over: Option<(tray_icon::TrayIconId, mullion_core::panel_position::ScreenRect, Instant)>,
    shown: bool,
    created: bool,
    keep_awake: Rc<RefCell<KeepAwake>>,
}

impl Hover {
    fn new(keep_awake: Rc<RefCell<KeepAwake>>) -> Self {
        let card = create_as(PopupKind::Inactive, HoverCard::new).expect("failed to create hover card");
        Self { card, over: None, shown: false, created: false, keep_awake }
    }

    fn enter(&mut self, id: tray_icon::TrayIconId, rect: mullion_core::panel_position::ScreenRect) {
        // Moving straight onto the next icon: start over there.
        self.hide();
        self.over = Some((id, rect, Instant::now()));
    }

    /// Windows can report entering the next icon before leaving this one,
    /// so a leave only counts for the icon the card belongs to.
    fn leave(&mut self, id: &tray_icon::TrayIconId) {
        if self.over.as_ref().is_some_and(|(over, ..)| over == id) {
            self.over = None;
            self.hide();
        }
    }

    /// A click opens the panel or the menu: no card until the next hover.
    fn dismiss(&mut self) {
        self.over = None;
        self.hide();
    }

    fn hovering(&self) -> bool {
        self.over.is_some()
    }

    fn hide(&mut self) {
        if self.shown {
            if let Some(hwnd) = window_hwnd(self.card.window()) {
                use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE};
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            self.shown = false;
        }
    }

    /// Shows the card once the mouse has rested for `HOVER_DELAY`, unless
    /// the panel is open - it already shows all of this and more.
    fn tick(&mut self, panel_open: bool, registry: &ModuleRegistry, settings: &Settings) {
        let Some((_, rect, since)) = self.over.clone() else { return };
        if self.shown || panel_open || since.elapsed() < HOVER_DELAY {
            return;
        }
        push_accent(self.card.global::<Theme>(), settings);
        self.refresh(registry, settings);
        self.place(rect);

        let handle = self.card.window();
        if !self.created {
            let _ = handle.show(); // inactive: see `select_backend`
            frost_when_shown(&self.card, true, HoverCard::set_glass);
            self.created = true;
        } else if let Some(hwnd) = window_hwnd(handle) {
            use windows::Win32::UI::WindowsAndMessaging::{
                SetWindowPos, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW,
            };
            // Topmost again on every show, or the taskbar - topmost too -
            // can end up over it.
            let _ = unsafe {
                SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                )
            };
        }
        self.shown = true;
    }

    /// Sizes the card to its rows and sits it above the icon at `rect`.
    fn place(&self, rect: mullion_core::panel_position::ScreenRect) {
        let handle = self.card.window();
        let width = self.card.get_card_width();
        let height = self.card.get_content_height();
        handle.set_size(slint::LogicalSize::new(width, height));
        let scale = handle.scale_factor() as f64;
        let size = mullion_core::panel_position::ScreenSize {
            width: width as f64 * scale,
            height: height as f64 * scale,
        };
        let position = mullion_core::panel_position::compute_panel_position(rect, size, primary_screen_size());
        handle.set_position(slint::PhysicalPosition::new(position.x as i32, position.y as i32));
    }

    /// Live numbers while the card is up; the panel timer calls this. Re-
    /// placed too, since rows can arrive (the first sample) or change.
    fn update(&self, registry: &ModuleRegistry, settings: &Settings) {
        if let (true, Some((_, rect, _))) = (self.shown, &self.over) {
            self.refresh(registry, settings);
            self.place(*rect);
        }
    }

    fn refresh(&self, registry: &ModuleRegistry, settings: &Settings) {
        let monitor_on = registry.is_running("sys_monitor");
        let stats = current_stats(registry);
        let mut rows = hover_rows(stats.as_ref(), &settings.tray_readouts);
        if let Some(status) = self.keep_awake.borrow().status(Instant::now()) {
            rows.insert(
                0,
                HoverRow {
                    label: "Keeping awake".into(),
                    value: status.into(),
                    detail: "".into(),
                    fraction: -1.0,
                    color: slint::Color::default(),
                },
            );
        }
        let note = if !monitor_on {
            "Turn on System Monitor in Settings to see live stats here."
        } else if stats.is_none() {
            "Measuring\u{2026}"
        } else if rows.is_empty() {
            "Choose what shows here under Settings \u{2192} Hover card."
        } else {
            ""
        };
        self.card.set_note(note.into());
        self.card.set_rows(Rc::new(slint::VecModel::from(rows)).into());
    }
}

/// The latest System Monitor sample, or `None` while it's off or hasn't
/// sampled yet.
fn current_stats(registry: &ModuleRegistry) -> Option<sys_monitor::SystemStats> {
    registry
        .get_as::<sys_monitor::SysMonitor>("sys_monitor")
        .filter(|_| registry.is_running("sys_monitor"))
        .and_then(|m| m.current())
}

/// The hover card's rows, for whichever stats Settings enables, in the
/// order they were enabled. A GPU with no load reading has no row.
fn hover_rows(stats: Option<&sys_monitor::SystemStats>, enabled: &[String]) -> Vec<HoverRow> {
    use mullion_core::format::{format_ghz, format_rate};
    let Some(stats) = stats else { return Vec::new() };
    let row = |label: &str, value: String, detail: String, fraction: f32| HoverRow {
        label: label.into(),
        value: value.into(),
        detail: detail.into(),
        fraction,
        color: slint::Color::default(),
    };
    let rate = |bytes: f64| {
        let (value, unit) = format_rate(bytes);
        format!("{value} {unit}")
    };
    enabled
        .iter()
        .filter_map(|key| {
            let row = match key.as_str() {
                "cpu" => Some(row(
                    "CPU",
                    format!("{:.0}%", stats.cpu_percent),
                    format_ghz(stats.cpu_mhz),
                    stats.cpu_percent / 100.0,
                )),
                "ram" => Some(row(
                    "Memory",
                    format!("{:.0}%", stats.ram_percent),
                    format!(
                        "{:.1} / {:.1} GB",
                        stats.ram_used_bytes as f64 / GIB,
                        stats.ram_total_bytes as f64 / GIB
                    ),
                    stats.ram_percent / 100.0,
                )),
                "gpu" if stats.gpu.available => Some(row(
                    "GPU",
                    format!("{:.0}%", stats.gpu.percent),
                    stats.gpu.detail(),
                    stats.gpu.percent / 100.0,
                )),
                "net" => Some(row(
                    "Network",
                    format!("\u{2193} {}", rate(stats.network.down_bytes_per_sec)),
                    format!("\u{2191} {}", rate(stats.network.up_bytes_per_sec)),
                    -1.0,
                )),
                "disk" if stats.disk.total_bytes > 0 => Some(row(
                    "Disk",
                    format!(
                        "{:.0}%",
                        stats.disk.used_bytes as f64 / stats.disk.total_bytes as f64 * 100.0
                    ),
                    format!(
                        "{:.0} / {:.0} GB",
                        stats.disk.used_bytes as f64 / GIB,
                        stats.disk.total_bytes as f64 / GIB
                    ),
                    (stats.disk.used_bytes as f64 / stats.disk.total_bytes as f64) as f32,
                )),
                _ => None,
            };
            row.map(|row| HoverRow { color: readout_color(key), ..row })
        })
        .collect()
}

/// Builds the tray icon's hover tooltip from whichever stats the user
/// enabled in Settings. `None` stats (sys_monitor disabled or hasn't
/// sampled yet) just gets the app name. Windows' own tray tooltip buffer
/// caps around 128 UTF-16 characters (see `tray-icon`'s Windows backend),
/// so this stays well under that rather than relying on silent truncation.
fn build_tray_tooltip(
    stats: Option<&sys_monitor::SystemStats>,
    enabled: &[String],
    awake: Option<String>,
) -> String {
    let mut lines = vec!["Mullion".to_string()];
    if let Some(awake) = awake {
        lines.push(format!("Keeping awake: {awake}"));
    }

    if let Some(stats) = stats {
        for key in enabled {
            match key.as_str() {
                "cpu" => lines.push(format!("CPU  {:.0}%", stats.cpu_percent)),
                "ram" => lines.push(format!(
                    "RAM  {:.1} / {:.1} GB",
                    stats.ram_used_bytes as f64 / GIB,
                    stats.ram_total_bytes as f64 / GIB
                )),
                // temp_c is 0 where the driver reports no sensor.
                "gpu" if stats.gpu.available && stats.gpu.temp_c > 0.0 => lines.push(format!(
                    "GPU  {:.0}%  {:.0}\u{b0}C",
                    stats.gpu.percent, stats.gpu.temp_c
                )),
                "gpu" if stats.gpu.available => {
                    lines.push(format!("GPU  {:.0}%", stats.gpu.percent))
                }
                "net" => lines.push(format!(
                    "Net  \u{2193}{:.0} KB/s  \u{2191}{:.0} KB/s",
                    stats.network.down_bytes_per_sec / KIB,
                    stats.network.up_bytes_per_sec / KIB
                )),
                "disk" => lines.push(format!(
                    "Disk  {:.1} / {:.1} GB",
                    stats.disk.used_bytes as f64 / GIB,
                    stats.disk.total_bytes as f64 / GIB
                )),
                _ => {}
            }
        }
    }

    let joined = lines.join("\n");
    if joined.chars().count() > 120 {
        joined.chars().take(117).collect::<String>() + "..."
    } else {
        joined
    }
}

/// GiB (2^30), matching how RAM/disk capacity and Windows itself report
/// sizes - dividing by 1e9 makes real capacities read as inflated (see
/// sys_monitor's history: a 32 GB kit read as ~34 GB before this was fixed
/// there).
const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
const KIB: f64 = 1024.0;

/// The exe's icon as a Slint image, extracted once per path for the life of
/// the process (a miss is cached too, so a protected exe isn't retried
/// twice a second).
fn app_icon(exe_path: &str) -> Option<slint::Image> {
    thread_local! {
        static ICONS: RefCell<std::collections::HashMap<String, Option<slint::Image>>> =
            RefCell::default();
    }
    ICONS.with_borrow_mut(|icons| {
        icons
            .entry(exe_path.to_string())
            .or_insert_with(|| {
                let (w, h, rgba) = mullion_core::app_icons::icon_rgba(exe_path, 32)?;
                let buffer =
                    slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&rgba, w, h);
                Some(slint::Image::from_rgba8(buffer))
            })
            .clone()
    })
}

/// Refreshes every dashboard tile that's currently running, and the
/// per-module `show_*` flags that control whether its tile is visible at
/// all. Modules without a dashboard tile (window_snap, switcher) never
/// appear here - they're Settings-only.
/// A taskbar number's colour, for the matching dot in Settings and the hover
/// card; transparent for stats that have no number. Both are always dark,
/// so the dark-taskbar shade.
fn readout_color(key: &str) -> slint::Color {
    if !mullion_core::taskbar_readout::READOUTS.iter().any(|(k, _)| *k == key) {
        return slint::Color::default();
    }
    let [r, g, b] = mullion_core::taskbar_readout::ink(key, false);
    slint::Color::from_rgb_u8(r, g, b)
}

/// Keep awake choice `choice`, numbered as the tray menu is: 0 for Off,
/// then 1 + the index into `keep_awake::CHOICES`. Ticks it in the tray
/// menu too, whichever of the menu and the panel picked it.
fn set_awake(awake: &mut KeepAwake, tray: &tray_menu::TrayMenu, choice: usize) {
    match choice.checked_sub(1).and_then(|i| mullion_core::keep_awake::CHOICES.get(i)) {
        Some(&(_, length)) => awake.start(length, Instant::now()),
        None => awake.stop(),
    }
    tray.check_awake(choice);
}

/// The VM's memory from the first running distro: they share one kernel,
/// so every distro reports the same figures.
fn wsl_memory_row(monitor: &wsl_monitor::WslMonitor) -> WslMemoryRow {
    const KIB_PER_GIB: f32 = 1024.0 * 1024.0;
    let vm = monitor.vm();
    let mut row = WslMemoryRow {
        windows_gb: vm.windows_bytes.map_or(-1.0, |b| (b as f64 / GIB) as f32),
        freeing: monitor.freeing(),
        drops_cache_on_idle: vm.drops_cache_on_idle,
        ..Default::default()
    };
    if let Some(d) = monitor.current().into_iter().next() {
        let free_kb = d.ram_total_kb.saturating_sub(d.ram_used_kb + d.ram_cache_kb);
        row.total_gb = d.ram_total_kb as f32 / KIB_PER_GIB;
        row.used_gb = d.ram_used_kb as f32 / KIB_PER_GIB;
        row.cache_gb = d.ram_cache_kb as f32 / KIB_PER_GIB;
        row.free_gb = free_kb as f32 / KIB_PER_GIB;
    }
    row
}

fn refresh_dashboard(
    window: &MainWindow,
    models: &DashboardModels,
    registry: &ModuleRegistry,
    settings: &Settings,
) {
    window.set_show_sys_monitor(registry.is_running("sys_monitor"));
    window.set_show_volume_mixer(registry.is_running("volume_mixer"));
    window.set_show_clipboard(registry.is_running("clipboard"));
    window.set_show_wsl_monitor(registry.is_running("wsl_monitor"));
    window.set_show_capture(registry.is_running("capture"));
    window.set_show_display_control(registry.is_running("display_control"));
    let tabs: Vec<TabItem> = PANEL_TABS
        .iter()
        .filter(|(_, modules, _, _)| modules.iter().any(|m| registry.is_running(m)))
        .map(|&(id, _, icon, label)| TabItem { id, icon: icon.into(), label: label.into() })
        .collect();
    // Replaced whole, and only when the set changes: appending in place
    // would put a newly enabled module's tab out of order.
    if models.tabs.iter().ne(tabs.iter().cloned()) {
        models.tabs.set_vec(tabs);
    }
    window.set_nothing_enabled(
        !DASHBOARD_MODULES
            .iter()
            .any(|name| registry.is_running(name)),
    );

    if let Some(monitor) = registry.get_as::<sys_monitor::SysMonitor>("sys_monitor") {
        if registry.is_running("sys_monitor") {
            // One lock acquisition, so the readouts, sparklines, and session
            // totals below all come from the same poller tick.
            let (current, history, totals) = monitor.snapshot();
            if let Some(stats) = current {
                use mullion_core::format::{format_ghz, format_rate, format_uptime, group_thousands};
                // Sparklines live in a 100x30 viewbox (widgets.slint).
                let line = |values: &[f32], max: f32| sparkline::sparkline_path(values, 0.0, max, 100.0, 30.0);
                let series = |pick: fn(&sys_monitor::SystemStats) -> f32| -> Vec<f32> {
                    history.iter().map(pick).collect()
                };
                let cpu_line = line(&series(|s| s.cpu_percent), 100.0);
                let gpu_line = line(&series(|s| s.gpu.percent), 100.0);
                let net_down_values = series(|s| s.network.down_bytes_per_sec as f32);
                let net_up_values = series(|s| s.network.up_bytes_per_sec as f32);
                let net_max = sparkline::shared_max(&net_down_values, &net_up_values);
                let net_down_line = line(&net_down_values, net_max);
                let (net_down_value, net_down_unit) = format_rate(stats.network.down_bytes_per_sec);
                let (net_up_value, net_up_unit) = format_rate(stats.network.up_bytes_per_sec);
                let rate = |bytes: f64| {
                    let (value, unit) = format_rate(bytes);
                    format!("{value} {unit}")
                };
                let pressure = sys_monitor::memory_pressure(stats.ram_percent);
                let disk_used_gb = (stats.disk.used_bytes as f64 / GIB) as f32;
                let disk_total_gb = stats.disk.total_bytes as f64 / GIB;
                let uptime_secs = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } / 1000;

                window.set_system_stats(SystemStatsRow {
                    cpu_percent: stats.cpu_percent,
                    cpu_clock: format_ghz(stats.cpu_mhz).into(),
                    cpu_fill: sparkline::area_path(&cpu_line, 100.0, 30.0).into(),
                    cpu_line: cpu_line.into(),
                    gpu_available: stats.gpu.available,
                    gpu_percent: stats.gpu.percent,
                    gpu_detail: stats.gpu.detail().into(),
                    cpu_threads: Rc::new(slint::VecModel::from(monitor.cpu_threads())).into(),
                    gpu_fill: sparkline::area_path(&gpu_line, 100.0, 30.0).into(),
                    gpu_line: gpu_line.into(),
                    ram_used_gb: (stats.ram_used_bytes as f64 / GIB) as f32,
                    ram_total_gb: (stats.ram_total_bytes as f64 / GIB) as f32,
                    ram_percent: stats.ram_percent,
                    ram_pressure: pressure.as_str().into(),
                    ram_pressure_tone: match pressure {
                        sys_monitor::MemoryPressure::Normal => "ok",
                        sys_monitor::MemoryPressure::Caution => "warn",
                        sys_monitor::MemoryPressure::Critical => "bad",
                    }
                    .into(),
                    net_adapter: monitor.adapter_kind().unwrap_or("").into(),
                    net_down_value: net_down_value.into(),
                    net_down_unit: net_down_unit.into(),
                    net_up_value: net_up_value.into(),
                    net_up_unit: net_up_unit.into(),
                    net_down_fill: sparkline::area_path(&net_down_line, 100.0, 30.0).into(),
                    net_down_line: net_down_line.into(),
                    net_up_line: line(&net_up_values, net_max).into(),
                    disk_used_gb,
                    disk_total: group_thousands(disk_total_gb.round() as u64).into(),
                    disk_percent: if disk_total_gb > 0.0 { (disk_used_gb as f64 / disk_total_gb) as f32 } else { 0.0 },
                    disk_rates: format!(
                        "R {} \u{b7} W {}",
                        rate(stats.disk.read_bytes_per_sec),
                        rate(stats.disk.write_bytes_per_sec)
                    )
                    .into(),
                    uptime: format_uptime(uptime_secs).into(),
                    session_down_gb: (totals.net_down_bytes as f64 / GIB) as f32,
                    session_up_gb: (totals.net_up_bytes as f64 / GIB) as f32,
                });
            }
        }
    }

    if registry.is_running("volume_mixer") {
        if let Some(mixer) = registry.get_as::<volume_mixer::VolumeMixer>("volume_mixer") {
            let snapshot = mixer.snapshot();
            window.set_master_volume(snapshot.master_volume);
            window.set_master_muted(snapshot.master_muted);
            window.set_output_device(snapshot.device_name.into());
            let mut visible = Vec::new();
            let mut hidden = Vec::new();
            for s in snapshot.sessions {
                let (tile, initial) = mullion_core::app_icons::fallback_tile(&s.display_name);
                let icon = s.image_path.as_deref().and_then(app_icon);
                let row = VolumeSessionRow {
                    pid: s.pid as i32,
                    has_icon: icon.is_some(),
                    icon: icon.unwrap_or_default(),
                    tile_color: slint::Color::from_argb_encoded(0xff00_0000 | tile),
                    initial: initial.into(),
                    process_name: s.process_name.clone().into(),
                    display_name: s.display_name.into(),
                    volume: s.volume,
                    muted: s.muted,
                };
                if settings.volume_mixer.is_hidden(&s.process_name) {
                    hidden.push(row);
                } else {
                    visible.push(row);
                }
            }
            // In place, not a full replace - this tile refreshes twice a
            // second, and a replace would tear down and rebuild every row's
            // widgets underneath a slider the user is dragging.
            sync_rows(&models.volume_sessions, visible, |r| r.pid);
            sync_rows(&models.hidden_sessions, hidden, |r| r.process_name.clone());
        }
    }

    refresh_clips(window, models, registry);
    refresh_shots_tab(window, models, registry);

    if registry.is_running("wsl_monitor") {
        if let Some(monitor) = registry.get_as::<wsl_monitor::WslMonitor>("wsl_monitor") {
            let rows: Vec<WslDistroRow> = monitor
                .current()
                .into_iter()
                .map(|d| {
                    let cpu_line = sparkline::sparkline_path(&d.cpu_history, 0.0, 100.0, 100.0, 30.0);
                    WslDistroRow {
                    cpu_fill: sparkline::area_path(&cpu_line, 100.0, 30.0).into(),
                    cpu_line: cpu_line.into(),
                    name: d.name.into(),
                    cpu_percent: d.cpu_percent,
                    ram_used_mb: d.ram_used_kb as f32 / 1024.0,
                    ram_total_mb: d.ram_total_kb as f32 / 1024.0,
                    disk_used_gb: (d.disk_used_bytes as f64 / GIB) as f32,
                    disk_total_gb: (d.disk_total_bytes as f64 / GIB) as f32,
                    }
                })
                .collect();
            window.set_wsl_distros(Rc::new(slint::VecModel::from(rows)).into());
            window.set_wsl_memory(wsl_memory_row(monitor));
        }
    }

    if registry.is_running("capture") {
        let chord = settings
            .hotkeys
            .get("capture.screen")
            .map(|binding| binding.to_string())
            .unwrap_or_default();
        window.set_capture_hotkey(chord.into());
    }

    if registry.is_running("display_control") {
        if let Some(display) = registry.get_as::<display_control::DisplayControl>("display_control") {
            // Cheap - just a mutex read against the poller thread's cache,
            // not a live DDC/CI call. See display_control's poller.
            let rows: Vec<DisplayRow> = display
                .list_monitors()
                .into_iter()
                .map(|m| DisplayRow {
                    id: m.id as i32,
                    name: m.name.into(),
                    brightness_available: m.brightness.is_some(),
                    brightness_fraction: m.brightness.map(|r| r.fraction()).unwrap_or(0.0),
                    contrast_available: m.contrast.is_some(),
                    contrast_fraction: m.contrast.map(|r| r.fraction()).unwrap_or(0.0),
                    connection: m
                        .connection
                        .map_or_else(|| "DDC/CI".to_string(), |c| format!("{c} \u{b7} DDC/CI"))
                        .into(),
                })
                .collect();
            // Updates existing rows in place rather than replacing the
            // whole model - see `sync_rows`, so a slider drag doesn't get
            // interrupted by the next poll tick.
            sync_rows(&models.displays, rows, |r| r.id);
        }
    }
}

/// Converts a slider's 0.0-1.0 fraction to the monitor's own raw VCP range
/// (from the last poll) and fires the change off - `set_brightness`/
/// `set_contrast` are fire-and-forget by design, see display_control's
/// poller for why.
fn apply_display_value(registry: &Rc<RefCell<ModuleRegistry>>, id: usize, fraction: f32, brightness: bool) {
    let registry = registry.borrow();
    let Some(display) = registry.get_as::<display_control::DisplayControl>("display_control") else {
        return;
    };
    let Some(monitor) = display.list_monitors().into_iter().find(|m| m.id == id) else {
        return;
    };
    let Some(range) = (if brightness { monitor.brightness } else { monitor.contrast }) else {
        return;
    };
    let raw = range.from_fraction(fraction);
    if brightness {
        display.set_brightness(id, raw);
    } else {
        display.set_contrast(id, raw);
    }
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
        "display_control" => "Display Brightness/Contrast",
        _ => "Unknown Module",
    }
}

fn description(id: &str) -> &'static str {
    match id {
        "clipboard" => "Keeps a history of copied text you can click to paste again.",
        "volume_mixer" => "Master volume and every app's own volume and mute, right in the panel.",
        "sys_monitor" => "Live CPU, RAM, GPU, network, and disk usage, on any GPU.",
        "window_snap" => "Snap the focused window to a screen half with a hotkey.",
        "switcher" => "Cycle recently used windows with a hotkey.",
        "capture" => "Capture the primary monitor to a PNG, and onto the clipboard.",
        "wsl_monitor" => "CPU, RAM, and disk usage for your running WSL distros.",
        "display_control" => "Per-monitor brightness and contrast over DDC/CI. Reliability varies by monitor - off by default.",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hover_rows_follow_settings_and_skip_what_has_no_reading() {
        let mut stats = sys_monitor::SystemStats { cpu_percent: 42.0, ..Default::default() };
        stats.disk.used_bytes = 1;
        stats.disk.total_bytes = 4;
        let enabled: Vec<String> = ["net", "gpu", "cpu", "disk"].map(String::from).to_vec();
        let rows = hover_rows(Some(&stats), &enabled);
        let labels: Vec<_> = rows.iter().map(|r| r.label.to_string()).collect();
        assert_eq!(labels, ["Network", "CPU", "Disk"], "settings order; no GPU load, no GPU row");
        assert!(rows[0].fraction < 0.0, "network has no bar");
        assert_eq!(rows[1].value, "42%");
        assert_eq!(rows[2].fraction, 0.25);
        assert_eq!(rows[1].color, readout_color("cpu"), "CPU keys its taskbar number's colour");
        assert_eq!(rows[0].color.alpha(), 0, "network has no number, so no colour");
        assert!(hover_rows(None, &enabled).is_empty());
    }

    #[test]
    fn a_cached_thumbnail_is_not_read_again() {
        let image = slint::Image::from_rgba8(slint::SharedPixelBuffer::new(4, 3));
        let mut cache = std::collections::HashMap::from([(1, image)]);
        let thumb = cached_thumb(&mut cache, 1, std::path::Path::new("missing.thumb.png"));
        assert_eq!((thumb.size().width, thumb.size().height), (4, 3));
    }

    #[test]
    fn screenshots_pair_up_newest_first_with_ages() {
        let view = |name: &str, secs: u64| capture::ShotView {
            path: std::path::PathBuf::from(format!("C:/s/{name}")),
            modified: std::time::UNIX_EPOCH + Duration::from_secs(secs),
            thumb: None,
        };
        let mut cache = std::collections::HashMap::new();
        let pairs = shot_pairs(&[view("c.png", 1_000), view("b.png", 900), view("a.png", 0)], 1_030, &mut cache);
        assert_eq!(pairs.len(), 2);
        assert_eq!((pairs[0].left.id.as_str(), pairs[0].right.id.as_str()), ("C:/s/c.png", "C:/s/b.png"));
        assert!(pairs[0].has_right && !pairs[1].has_right);
        assert_eq!(pairs[0].left.age, "just now");
        assert_eq!(pairs[0].right.age, "2m ago");
    }

    #[test]
    fn the_screenshots_tab_needs_only_capture() {
        let (_, modules, _, _) = PANEL_TABS.iter().find(|(id, ..)| *id == 3).unwrap();
        assert_eq!(*modules, ["capture"]);
    }

    #[test]
    fn the_folder_is_read_on_open_then_every_two_seconds_on_its_tab() {
        let now = Instant::now();
        assert!(should_ask_for_shots(None, 0, now), "first refresh after opening, any tab");
        let just = Some(now - Duration::from_millis(500));
        let while_ago = Some(now - Duration::from_secs(2));
        assert!(!should_ask_for_shots(just, 3, now));
        assert!(should_ask_for_shots(while_ago, 3, now));
        assert!(!should_ask_for_shots(while_ago, 2, now), "other tabs don't poll");
    }

    #[test]
    fn ordered_sync_puts_a_new_row_first() {
        let model = slint::VecModel::from(vec![2, 1]);
        sync_ordered_rows(&model, vec![3, 2, 1], |r| *r);
        assert_eq!(model.iter().collect::<Vec<_>>(), [3, 2, 1]);
    }

    #[test]
    fn ordered_sync_moves_a_promoted_row_to_the_top() {
        let model = slint::VecModel::from(vec![3, 2, 1]);
        sync_ordered_rows(&model, vec![1, 3, 2], |r| *r);
        assert_eq!(model.iter().collect::<Vec<_>>(), [1, 3, 2]);
    }

    #[test]
    fn accent_rows_list_windows_first_and_mark_the_choice() {
        let rows = accent_rows("mint", 0x0078d4);
        assert_eq!(
            rows.iter().map(|r| r.0).collect::<Vec<_>>(),
            ["windows", "copper", "blue", "mint", "violet"]
        );
        assert_eq!(rows[0].2, 0x0078d4, "the Windows swatch shows the live accent");
        assert!(rows[3].3 && rows.iter().filter(|r| r.3).count() == 1);
    }

    #[test]
    fn every_action_has_a_settings_description() {
        for (action, _) in mullion_core::hotkey_bindings::HotkeyBindings::ACTIONS {
            assert!(
                HOTKEY_DESCRIPTIONS.iter().any(|(id, _)| id == action),
                "{action} is rebindable but invisible in Settings"
            );
        }
        assert_eq!(
            HOTKEY_DESCRIPTIONS.len(),
            mullion_core::hotkey_bindings::HotkeyBindings::ACTIONS.len()
        );
    }
}
