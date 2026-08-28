# Panel Shell Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace `MainWindow`'s tile-grid dashboard with a borderless,
always-on-top panel that toggles open near the tray icon on left-click,
switches between module sections via an in-place tab bar, and auto-dismisses
when the user clicks elsewhere.

**Architecture:** One Slint window (`MainWindow`, kept under its existing
name to avoid unrelated churn) grows a header/tab-bar/footer shell around
the exact same per-module content it renders today, driven by one new local
`current-tab` property with a self-healing `effective-tab` fallback. A pure
Rust module (`panel_position`) does the tray-icon-relative placement math,
unit-tested in isolation. Rust-side, `tray-icon`'s click events (not its
menu events) drive show/hide/position, and a lightweight polling timer
(matching this codebase's existing `Timer`-based patterns) drives dismiss-
on-outside-click by comparing the foreground window's HWND to the panel's
own.

**Tech Stack:** Rust, Slint 1.17.1 (declarative UI), `tray-icon` 0.24.2,
`windows` 0.62.2 (Win32 interop), `raw-window-handle` 0.6.

**Spec:** `docs/superpowers/specs/2026-08-28-panel-shell-design.md`

## Global Constraints

- Target platform for every build/test command in this plan:
  `x86_64-pc-windows-gnu` (this repo cross-compiles from WSL2/Linux — see
  `PROJECT_PLAN.md`'s "Dev environment note").
- No changes to any crate under `modules/` — this work is scoped to
  `core/` and `ui/`.
- Dependency versions: `windows = "0.62.2"` (matches `hotkeys/Cargo.toml`'s
  existing pin), `raw-window-handle = "0.6"` (matches the version Slint
  1.17.1 itself uses internally via its `raw-window-handle-06` feature —
  see spec's "New dependency footprint").
- Panel size: `preferred-width: 360px`, `preferred-height: 480px` (the
  height acts as a cap; taller tab content scrolls inside it via the
  existing `ScrollView`).
- Screen-edge clamp margin: `8.0` px, used identically in the positioning
  math and its tests.
- Dismiss-poll interval: 150ms.
- Tab labels (placeholder text, per spec's "Visual fidelity notes"): `SYS`,
  `VOL`, `CLIP`, `WSL`, `CAP`, `DISP`, in that fixed order.
- Dark palette already used throughout `ui/src/*.slint` — reuse exactly:
  window/background `#161616`, card background `#202020`, primary text
  `#e0e0e0`, secondary text `#888888`/`#b0b0b0`, border `#333333`.

---

## Task 1: Panel positioning math

**Files:**
- Create: `core/src/panel_position.rs`
- Modify: `core/src/lib.rs` (add `pub mod panel_position;`)

**Interfaces:**
- Consumes: nothing (pure, no dependency on any other task).
- Produces: `pub struct ScreenRect { x: f64, y: f64, width: f64, height:
  f64 }`, `pub struct ScreenSize { width: f64, height: f64 }`, `pub struct
  ScreenPoint { x: f64, y: f64 }` (all `#[derive(Debug, Clone, Copy,
  PartialEq)]`), and `pub fn compute_panel_position(tray_rect: ScreenRect,
  panel_size: ScreenSize, screen_size: ScreenSize) -> ScreenPoint`. Task 3
  calls this directly as `vorssaint_core::panel_position::compute_panel_position(...)`.

This mirrors the existing pure-logic-plus-unit-tests pattern already used
in this codebase for `modules/window_snap/src/zones.rs` (geometry math,
tested with `cargo test` on the host target, no Windows dependency).

- [ ] **Step 1: Write the failing tests**

Create `core/src/panel_position.rs` with just the types and test module
(no implementation yet):

```rust
const SCREEN_MARGIN: f64 = 8.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenSize {
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenPoint {
    pub x: f64,
    pub y: f64,
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: ScreenSize = ScreenSize { width: 1920.0, height: 1080.0 };
    const PANEL: ScreenSize = ScreenSize { width: 360.0, height: 480.0 };

    #[test]
    fn centers_horizontally_on_the_tray_icon() {
        let tray_rect = ScreenRect { x: 900.0, y: 1052.0, width: 16.0, height: 16.0 };
        let position = compute_panel_position(tray_rect, PANEL, SCREEN);
        assert_eq!(position.x, 900.0 + 8.0 - 360.0 / 2.0);
    }

    #[test]
    fn sits_above_a_tray_icon_near_the_bottom_taskbar() {
        let tray_rect = ScreenRect { x: 900.0, y: 1052.0, width: 16.0, height: 16.0 };
        let position = compute_panel_position(tray_rect, PANEL, SCREEN);
        assert_eq!(position.y, 1052.0 - 480.0 - 8.0);
    }

    #[test]
    fn clamps_the_left_edge_when_the_tray_icon_is_near_the_screen_left_edge() {
        let tray_rect = ScreenRect { x: 2.0, y: 1052.0, width: 16.0, height: 16.0 };
        let position = compute_panel_position(tray_rect, PANEL, SCREEN);
        assert_eq!(position.x, 8.0);
    }

    #[test]
    fn clamps_the_right_edge_when_the_tray_icon_is_near_the_screen_right_edge() {
        // Real Windows tray icons sit here - a couple pixels from the
        // screen's right edge.
        let tray_rect = ScreenRect { x: 1900.0, y: 1052.0, width: 16.0, height: 16.0 };
        let position = compute_panel_position(tray_rect, PANEL, SCREEN);
        assert_eq!(position.x, SCREEN.width - PANEL.width - 8.0);
    }

    #[test]
    fn clamps_the_top_edge_when_there_is_no_room_above_the_tray_icon() {
        let tray_rect = ScreenRect { x: 900.0, y: 20.0, width: 16.0, height: 16.0 };
        let position = compute_panel_position(tray_rect, PANEL, SCREEN);
        assert_eq!(position.y, 8.0);
    }
}
```

Add `pub mod panel_position;` as the first line of `core/src/lib.rs`.

- [ ] **Step 2: Run the tests and confirm they fail to compile**

Run: `cargo test -p vorssaint-core panel_position`
Expected: FAIL — `error[E0425]: cannot find function 'compute_panel_position' in this scope` (it doesn't exist yet). This runs on the host target (no `--target` flag) since this module has no Windows dependency, matching how `zones.rs`'s pure tests run.

- [ ] **Step 3: Implement `compute_panel_position`**

Add to `core/src/panel_position.rs`, above the `#[cfg(test)]` module:

```rust
/// Computes where to place the panel's top-left corner so it sits just
/// above `tray_rect` (the tray icon's on-screen bounds), centered on the
/// icon horizontally, without running off any edge of `screen_size`.
pub fn compute_panel_position(
    tray_rect: ScreenRect,
    panel_size: ScreenSize,
    screen_size: ScreenSize,
) -> ScreenPoint {
    let center_x = tray_rect.x + tray_rect.width / 2.0;
    let left = center_x - panel_size.width / 2.0;
    let min_left = SCREEN_MARGIN;
    let max_left = screen_size.width - panel_size.width - SCREEN_MARGIN;
    let x = clamp(left, min_left, max_left);

    let top = tray_rect.y - panel_size.height - SCREEN_MARGIN;
    let y = if top < SCREEN_MARGIN { SCREEN_MARGIN } else { top };

    ScreenPoint { x, y }
}

/// Like `f64::clamp`, but returns `max` instead of panicking when `min >
/// max` (happens when the panel is wider than the screen minus margins) -
/// pinning to the smaller of the two bounds is the least-bad fallback.
fn clamp(value: f64, min: f64, max: f64) -> f64 {
    value.max(min).min(max)
}
```

- [ ] **Step 4: Run the tests and confirm they pass**

Run: `cargo test -p vorssaint-core panel_position`
Expected: `test result: ok. 5 passed; 0 failed`

- [ ] **Step 5: Commit**

```bash
git add core/src/panel_position.rs core/src/lib.rs
git commit -m "Add pure positioning math for the tray-anchored panel"
```

---

## Task 2: Panel chrome — header, tab bar, footer, borderless

**Files:**
- Modify: `ui/src/main_window.slint` (full rewrite of the `MainWindow`
  component body; struct exports at the top of the file are unchanged)
- Modify: `core/src/main.rs` (wire the new `quit` callback)

**Interfaces:**
- Consumes: nothing from Task 1.
- Produces: `MainWindow` gains `callback quit();` and a new local (non-
  in/out) `property <int> current-tab` — Task 3 doesn't touch this
  property directly, it only relies on `window.window()` (the standard
  Slint API already used elsewhere in `main.rs`, e.g. `existing.show()`
  calls) still working the same way. No other task reads `current-tab` or
  `effective-tab`.

This is a manual-verification task, consistent with how this codebase
already validates window-chrome/UI work (`SettingsWindow`,
`VolumeMixerWindow`, and `ClipboardHistoryWindow` have no automated tests
either — see `PROJECT_PLAN.md`'s "Dev environment note"). There is no pure
logic here to unit test.

- [ ] **Step 1: Replace `ui/src/main_window.slint`**

Keep the file's existing imports/exports and the four `export struct`
blocks (`VolumeSessionRow`, `SystemStatsRow`, `WslDistroRow`,
`DisplayRow`) exactly as they are today — only what comes after them
changes. Delete the `DashboardTile` component (it becomes unused once
every tab body is un-nested from it) and keep `EmptyHint`. Replace
everything from `component EmptyHint` to the end of the file with:

```slint
component EmptyHint inherits Text {
    font-size: 11px;
    color: #888888;
}

component SectionTitle inherits Text {
    font-size: 11px;
    font-weight: 700;
    color: #999999;
    letter-spacing: 1px;
}

component TabButton inherits Rectangle {
    in property <string> label;
    in property <bool> active;
    callback clicked <=> touch.clicked;

    height: 26px;
    border-radius: 6px;
    background: active ? #3a5f8a : transparent;

    Text {
        text: root.label;
        font-size: 10px;
        font-weight: 700;
        letter-spacing: 1px;
        color: active ? #ffffff : #999999;
        horizontal-alignment: center;
        vertical-alignment: center;
    }

    touch := TouchArea {}
}

export component MainWindow inherits Window {
    title: "Vorssaint";
    no-frame: true;
    always-on-top: true;
    preferred-width: 360px;
    preferred-height: 480px;
    background: #161616;

    in property <bool> show_sys_monitor;
    in property <bool> show_volume_mixer;
    in property <bool> show_clipboard;
    in property <bool> show_wsl_monitor;
    in property <bool> show_capture;
    in property <bool> show_display_control;
    in property <bool> nothing_enabled;

    in property <int> clipboard_count;
    in property <string> clipboard_latest_preview;
    in property <[VolumeSessionRow]> volume_sessions;
    in property <float> master_volume;
    in property <bool> master_muted;
    in property <SystemStatsRow> system_stats;
    in property <[WslDistroRow]> wsl_distros;
    in property <string> last_capture_path;
    in property <[DisplayRow]> displays;

    // Which tab the user last clicked. `effective-tab` below falls back to
    // the first enabled tab whenever `current-tab` points at a tab that
    // isn't enabled (either the default 0 before anything is known to be
    // enabled, or a tab the user was on that got disabled from Settings
    // while the panel was open).
    property <int> current-tab: 0;
    property <int> effective-tab:
        (current-tab == 0 && show-sys-monitor) ? 0 :
        (current-tab == 1 && show-volume-mixer) ? 1 :
        (current-tab == 2 && show-clipboard) ? 2 :
        (current-tab == 3 && show-wsl-monitor) ? 3 :
        (current-tab == 4 && show-capture) ? 4 :
        (current-tab == 5 && show-display-control) ? 5 :
        show-sys-monitor ? 0 :
        show-volume-mixer ? 1 :
        show-clipboard ? 2 :
        show-wsl-monitor ? 3 :
        show-capture ? 4 :
        show-display-control ? 5 : -1;

    callback set-master-volume(float);
    callback toggle-master-mute(bool);
    callback capture-now();
    callback open-captures-folder();
    callback open-settings();
    callback open-volume-mixer();
    callback open-clipboard-history();
    callback set-display-brightness(int, float);
    callback set-display-contrast(int, float);
    callback quit();

    VerticalBox {
        padding: 10px;
        spacing: 8px;

        Text {
            text: "Vorssaint";
            font-size: 16px;
            font-weight: 700;
            color: #e0e0e0;
        }

        if nothing-enabled: EmptyHint {
            text: "No modules with a dashboard view are enabled. Open Settings to turn some on.";
        }

        if !nothing-enabled: Rectangle {
            background: #202020;
            border-radius: 8px;

            HorizontalBox {
                padding: 4px;
                spacing: 4px;

                if show-sys-monitor: TabButton {
                    label: "SYS";
                    active: effective-tab == 0;
                    clicked => { current-tab = 0; }
                }
                if show-volume-mixer: TabButton {
                    label: "VOL";
                    active: effective-tab == 1;
                    clicked => { current-tab = 1; }
                }
                if show-clipboard: TabButton {
                    label: "CLIP";
                    active: effective-tab == 2;
                    clicked => { current-tab = 2; }
                }
                if show-wsl-monitor: TabButton {
                    label: "WSL";
                    active: effective-tab == 3;
                    clicked => { current-tab = 3; }
                }
                if show-capture: TabButton {
                    label: "CAP";
                    active: effective-tab == 4;
                    clicked => { current-tab = 4; }
                }
                if show-display-control: TabButton {
                    label: "DISP";
                    active: effective-tab == 5;
                    clicked => { current-tab = 5; }
                }
            }
        }

        ScrollView {
            VerticalLayout {
                padding: 4px;
                spacing: 8px;

                if effective-tab == 0: VerticalLayout {
                    spacing: 6px;
                    SectionTitle { text: "SYSTEM MONITOR"; }

                    Text {
                        text: "CPU  " + Math.round(system-stats.cpu-percent) + "%";
                        color: #e0e0e0;
                    }

                    Text {
                        text: "RAM  " + system-stats.ram-used-gb + " / " + system-stats.ram-total-gb + " GB";
                        color: #e0e0e0;
                    }

                    Text {
                        text: system-stats.gpu-available ? "GPU  " + Math.round(system-stats.gpu-percent) + "%  " + Math.round(system-stats.gpu-temp-c) + "\u{b0}C" : "GPU  not available";
                        color: system-stats.gpu-available ? #e0e0e0 : #666666;
                    }

                    Text {
                        text: "Net  \u{2193} " + Math.round(system-stats.net-down-kbps) + " KB/s  \u{2191} " + Math.round(system-stats.net-up-kbps) + " KB/s";
                        color: #e0e0e0;
                    }

                    Text {
                        text: "Disk  " + system-stats.disk-used-gb + " / " + system-stats.disk-total-gb + " GB";
                        color: #e0e0e0;
                    }

                    Text {
                        text: "  R " + system-stats.disk-read-mbps + " MB/s  W " + system-stats.disk-write-mbps + " MB/s";
                        font-size: 11px;
                        color: #b0b0b0;
                    }
                }

                if effective-tab == 1: VerticalLayout {
                    spacing: 6px;
                    SectionTitle { text: "VOLUME MIXER"; }

                    HorizontalBox {
                        padding: 0px;

                        Slider {
                            minimum: 0;
                            maximum: 1;
                            value: master-volume;
                            changed(new-value) => {
                                set-master-volume(new-value);
                            }
                        }

                        Text {
                            text: Math.round(master-volume * 100) + "%";
                            color: #e0e0e0;
                            width: 36px;
                        }

                        CheckBox {
                            text: "Mute";
                            checked: master-muted;
                            toggled => {
                                toggle-master-mute(self.checked);
                            }
                        }
                    }

                    Text {
                        text: volume-sessions.length == 0 ? "No active audio sessions." : volume-sessions.length + " app(s) playing audio.";
                        font-size: 11px;
                        color: #888888;
                    }

                    Button {
                        text: "Open Mixer";
                        clicked => {
                            open-volume-mixer();
                        }
                    }
                }

                if effective-tab == 2: VerticalLayout {
                    spacing: 6px;
                    SectionTitle { text: "CLIPBOARD HISTORY"; }

                    Text {
                        text: clipboard-count == 0 ? "No clipboard history yet." : clipboard-count + " entries.";
                        font-size: 11px;
                        color: #888888;
                    }

                    if clipboard-count > 0: Text {
                        text: clipboard-latest-preview;
                        font-size: 12px;
                        color: #e0e0e0;
                        overflow: elide;
                        wrap: no-wrap;
                    }

                    Button {
                        text: "Open Clipboard History";
                        clicked => {
                            open-clipboard-history();
                        }
                    }
                }

                if effective-tab == 3: VerticalLayout {
                    spacing: 6px;
                    SectionTitle { text: "WSL MONITOR"; }

                    if wsl-distros.length == 0: EmptyHint {
                        text: "No running distros.";
                    }

                    for distro in wsl-distros: VerticalLayout {
                        spacing: 2px;

                        Text {
                            text: distro.name;
                            font-weight: 600;
                            color: #e0e0e0;
                        }

                        Text {
                            text: "CPU " + Math.round(distro.cpu-percent) + "%  RAM " + Math.round(distro.ram-used-mb) + "/" + Math.round(distro.ram-total-mb) + " MB  Disk " + distro.disk-used-gb + "/" + distro.disk-total-gb + " GB";
                            font-size: 11px;
                            color: #b0b0b0;
                        }
                    }
                }

                if effective-tab == 4: VerticalLayout {
                    spacing: 6px;
                    SectionTitle { text: "SCREEN CAPTURE"; }

                    Button {
                        text: "Capture Now";
                        clicked => {
                            capture-now();
                        }
                    }

                    Text {
                        text: last-capture-path == "" ? "No captures yet." : last-capture-path;
                        font-size: 11px;
                        color: #888888;
                        wrap: word-wrap;
                    }

                    if last-capture-path != "": Button {
                        text: "Open Captures Folder";
                        clicked => {
                            open-captures-folder();
                        }
                    }
                }

                if effective-tab == 5: VerticalLayout {
                    spacing: 6px;
                    SectionTitle { text: "DISPLAYS"; }

                    if displays.length == 0: EmptyHint {
                        text: "No DDC/CI-capable displays found.";
                    }

                    for monitor in displays: VerticalLayout {
                        spacing: 2px;

                        Text {
                            text: monitor.name;
                            font-size: 12px;
                            font-weight: 600;
                            color: #e0e0e0;
                        }

                        if monitor.brightness_available: HorizontalBox {
                            padding: 0px;

                            Text {
                                text: "Brightness";
                                font-size: 11px;
                                color: #b0b0b0;
                                width: 62px;
                            }

                            Slider {
                                minimum: 0;
                                maximum: 1;
                                value: monitor.brightness_fraction;
                                changed(new-value) => {
                                    set-display-brightness(monitor.id, new-value);
                                }
                            }

                            Text {
                                text: Math.round(monitor.brightness_fraction * 100) + "%";
                                color: #e0e0e0;
                                width: 36px;
                            }
                        }

                        if monitor.contrast_available: HorizontalBox {
                            padding: 0px;

                            Text {
                                text: "Contrast";
                                font-size: 11px;
                                color: #b0b0b0;
                                width: 62px;
                            }

                            Slider {
                                minimum: 0;
                                maximum: 1;
                                value: monitor.contrast_fraction;
                                changed(new-value) => {
                                    set-display-contrast(monitor.id, new-value);
                                }
                            }

                            Text {
                                text: Math.round(monitor.contrast_fraction * 100) + "%";
                                color: #e0e0e0;
                                width: 36px;
                            }
                        }

                        if !monitor.brightness_available && !monitor.contrast_available: EmptyHint {
                            text: "DDC/CI not supported by this display.";
                        }
                    }
                }
            }
        }

        HorizontalBox {
            padding: 0px;

            Button {
                text: "Settings";
                clicked => {
                    open-settings();
                }
            }

            Button {
                text: "Quit";
                clicked => {
                    quit();
                }
            }
        }
    }
}
```

- [ ] **Step 2: Wire the new `quit` callback in `core/src/main.rs`**

Find the block that registers `window.on_open_clipboard_history` (added in
the previous commit, "Give clipboard history its own dedicated window").
Right after that block, add:

```rust
    window.on_quit(|| {
        slint::quit_event_loop().ok();
    });
```

(This mirrors the existing `quit_id` handling in the tray menu's
`MenuEvent` loop further down in the same file, which also calls
`slint::quit_event_loop().ok();`.)

- [ ] **Step 3: Build for the Windows target**

Run: `cargo build --target x86_64-pc-windows-gnu`
Expected: builds with no errors or warnings. If the Slint compiler reports
a property/callback name mismatch, check it against the property list in
Step 1 above — every property referenced in the tab bodies must appear in
the `in property` block.

- [ ] **Step 4: Manual smoke test**

Per `PROJECT_PLAN.md`'s dev-environment notes: copy the built `.exe` to a
real NTFS path and launch it synchronously in the foreground (do not
background-launch it):

```bash
cp target/x86_64-pc-windows-gnu/debug/vorssaint-win.exe \
   "/mnt/c/Users/<you>/AppData/Local/vorssaint-win-dev/vorssaint-win.exe"
timeout 180 "/mnt/c/Users/<you>/AppData/Local/vorssaint-win-dev/vorssaint-win.exe" > /tmp/vorssaint-log 2>&1
```

Confirm, with at least two dashboard modules enabled in Settings:
- The window appears with no title bar and no OS border (borderless).
- A row of tab buttons appears, one per enabled module, using the labels
  from "Global Constraints" above.
- Clicking a tab switches the content area to that module's section
  without moving or resizing the window.
- The footer's "Settings" button still opens the Settings window.
- The footer's "Quit" button closes the app.
- With every module disabled in Settings, the tab row disappears and the
  "No modules with a dashboard view are enabled..." hint shows instead.

- [ ] **Step 5: Commit**

```bash
git add ui/src/main_window.slint core/src/main.rs
git commit -m "Rebuild the panel as borderless chrome with an in-place tab bar"
```

---

## Task 3: Tray-icon click opens and positions the panel

**Files:**
- Modify: `core/Cargo.toml` (add `windows` dependency)
- Modify: `core/src/main.rs`

**Interfaces:**
- Consumes: `vorssaint_core::panel_position::{ScreenRect, ScreenSize,
  compute_panel_position}` from Task 1.
- Produces: `fn to_screen_rect(tray_icon::Rect) -> ScreenRect`, `fn
  primary_screen_size() -> ScreenSize`, `fn position_and_show(&MainWindow,
  ScreenRect)`, `fn show_panel_near_tray(&MainWindow,
  Option<ScreenRect>)`, `fn toggle_panel(&MainWindow, ScreenRect)` — all
  free functions in `core/src/main.rs`. Task 4 does not call any of these;
  it only needs the panel's `HWND`, obtained independently.

This task is also manual-verification only (tray-icon interaction and
window positioning aren't unit-testable), same rationale as Task 2.

- [ ] **Step 1: Add the `windows` dependency**

In `core/Cargo.toml`, under the existing `[target.'cfg(windows)'.dependencies]`
block, add a line so the block reads:

```toml
[target.'cfg(windows)'.dependencies]
tray-icon = "0.24.2"
slint = "1.17.1"
windows = { version = "0.62.2", features = ["Win32_UI_WindowsAndMessaging"] }
```

- [ ] **Step 2: Disable the native menu on left-click**

In `core/src/main.rs`, find `let tray = Rc::new(tray_menu::build());`.
Immediately after it, add:

```rust
    // tray-icon's menu_on_left_click defaults to true, so left-click
    // already opens the Show/Settings/Quit context menu today. Turn that
    // off so left-click is free for the panel toggle below; right-click
    // keeps showing the menu (menu_on_right_click is untouched).
    tray.tray_icon.set_show_menu_on_left_click(false);
```

- [ ] **Step 3: Add screen-size and rect-conversion helpers**

Add these free functions anywhere in `core/src/main.rs` outside of `fn
main()` (e.g. right after the `main` function's closing brace, before
`fn open_settings_window`):

```rust
fn to_screen_rect(rect: tray_icon::Rect) -> vorssaint_core::panel_position::ScreenRect {
    vorssaint_core::panel_position::ScreenRect {
        x: rect.position.x,
        y: rect.position.y,
        width: rect.size.width as f64,
        height: rect.size.height as f64,
    }
}

fn primary_screen_size() -> vorssaint_core::panel_position::ScreenSize {
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
    let (width, height) =
        unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    vorssaint_core::panel_position::ScreenSize {
        width: width as f64,
        height: height as f64,
    }
}

/// Positions the panel using `tray_rect` (the tray icon's on-screen
/// bounds) and shows it.
fn position_and_show(window: &MainWindow, tray_rect: vorssaint_core::panel_position::ScreenRect) {
    let handle = window.window();
    let panel_size = handle.size();
    let position = vorssaint_core::panel_position::compute_panel_position(
        tray_rect,
        vorssaint_core::panel_position::ScreenSize {
            width: panel_size.width as f64,
            height: panel_size.height as f64,
        },
        primary_screen_size(),
    );
    handle.set_position(slint::PhysicalPosition::new(position.x as i32, position.y as i32));
    let _ = handle.show();
}

/// Used by the tray menu's "Show Vorssaint" item, which has no click
/// position of its own - falls back to the primary screen's bottom-right
/// corner if the tray icon's rect hasn't been observed yet (e.g. before
/// the very first hover or click).
fn show_panel_near_tray(window: &MainWindow, tray_rect: Option<vorssaint_core::panel_position::ScreenRect>) {
    let screen_size = primary_screen_size();
    let tray_rect = tray_rect.unwrap_or(vorssaint_core::panel_position::ScreenRect {
        x: screen_size.width - 8.0,
        y: screen_size.height - 8.0,
        width: 0.0,
        height: 0.0,
    });
    position_and_show(window, tray_rect);
}

/// Left-click handler: hides the panel if it's already open, otherwise
/// positions and shows it.
fn toggle_panel(window: &MainWindow, tray_rect: vorssaint_core::panel_position::ScreenRect) {
    if window.window().is_visible() {
        let _ = window.window().hide();
        return;
    }
    position_and_show(window, tray_rect);
}
```

- [ ] **Step 4: Cache the tray icon's rect and handle left-click**

In `fn main()`, find `let settings_window = Rc::new(RefCell::new(None::<SettingsWindow>));`
and add a new line right before it:

```rust
    let last_tray_rect: Rc<Cell<Option<vorssaint_core::panel_position::ScreenRect>>> =
        Rc::new(Cell::new(None));
```

Add `Cell` to the existing `use std::cell::RefCell;` import so it reads
`use std::cell::{Cell, RefCell};`.

In the `tray_timer` block, find the `{ ... }` scope that clones captures
before `tray_timer.start(...)` (it currently clones `window_weak`,
`show_id`, `settings_id`, `quit_id`, `registry`, `settings`,
`settings_window`, `displays_model`). Add one more clone to that list:

```rust
        let last_tray_rect = last_tray_rect.clone();
```

Inside the timer's closure body, find the existing `while let Ok(event) =
tray_menu::menu_event_receiver().try_recv() { ... }` loop. Add a second
loop right after it (still inside the same closure):

```rust
                while let Ok(event) = tray_icon::TrayIconEvent::receiver().try_recv() {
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
                            toggle_panel(&window, screen_rect);
                        }
                    }
                }
```

Then update the existing `show_id` branch (currently `let _ =
window.show();`) to use the cached rect instead:

```rust
                    } else if event.id.0 == show_id {
                        if let Some(window) = window_weak.upgrade() {
                            show_panel_near_tray(&window, last_tray_rect.get());
                        }
```

- [ ] **Step 5: Stop auto-showing the panel at startup**

Find `window.show().expect("failed to show main window");` near the end
of `fn main()` and delete that line — the panel now starts hidden and
only appears via the tray icon.

- [ ] **Step 6: Keep the event loop alive with no visible window**

On the line right after the one just deleted, find
`slint::run_event_loop().expect("event loop failed");` and change it to:

```rust
    slint::run_event_loop_until_quit().expect("event loop failed");
```

`run_event_loop()` is documented to exit once the last window is closed
and no Slint-native system tray icon is visible; since this app's tray
icon is the third-party `tray-icon` crate (not a Slint `SystemTrayIcon`),
Slint has no way to know it's still running and would exit almost
immediately with the panel starting hidden. `run_event_loop_until_quit()`
keeps running until `slint::quit_event_loop()` is called (already wired
to both the tray menu's Quit item and the panel footer's Quit button from
Task 2) — exactly this app's intended lifecycle now that there's no
title-bar close button to accidentally rely on instead.

- [ ] **Step 7: Build for the Windows target**

Run: `cargo build --target x86_64-pc-windows-gnu`
Expected: builds with no errors or warnings.

- [ ] **Step 8: Manual smoke test**

Build, copy to an NTFS path, and launch foreground as in Task 2 Step 4.
Confirm:
- The panel does NOT appear at startup.
- Left-clicking the tray icon shows the panel positioned just above the
  tray icon (not at a default OS position).
- Left-clicking the tray icon again while the panel is open hides it.
- Right-clicking the tray icon still shows the Show/Settings/Quit context
  menu (unaffected by Step 2's change).
- The context menu's "Show Vorssaint" item shows the panel positioned
  near the tray icon too.
- Quitting via the tray menu or the panel's footer Quit button still
  exits the process cleanly (confirms Step 6's event-loop change didn't
  break shutdown).

- [ ] **Step 9: Commit**

```bash
git add core/Cargo.toml core/src/main.rs
git commit -m "Open and position the panel from the tray icon's own click events"
```

---

## Task 4: Auto-dismiss on outside click

**Files:**
- Modify: `core/Cargo.toml` (enable `raw-window-handle-06` on `slint`, add
  `Win32_Foundation` to `windows`, add `raw-window-handle` dependency)
- Modify: `core/src/main.rs`

**Interfaces:**
- Consumes: `window.window().is_visible()` / `.hide()` (standard Slint
  API, already used elsewhere in this file) — does not call anything
  produced by Task 3.
- Produces: `fn panel_hwnd(&MainWindow) -> Option<windows::Win32::Foundation::HWND>`,
  and a new `dismiss_timer: slint::Timer` local to `fn main()`. Nothing
  else in the plan consumes these.

Also manual-verification only, same rationale as Tasks 2 and 3.

- [ ] **Step 1: Update dependencies**

In `core/Cargo.toml`, change the `[target.'cfg(windows)'.dependencies]`
block (as left by Task 3) to:

```toml
[target.'cfg(windows)'.dependencies]
tray-icon = "0.24.2"
slint = { version = "1.17.1", features = ["raw-window-handle-06"] }
windows = { version = "0.62.2", features = ["Win32_UI_WindowsAndMessaging", "Win32_Foundation"] }
raw-window-handle = "0.6"
```

- [ ] **Step 2: Add the HWND helper**

Add this function in `core/src/main.rs`, next to the other free functions
added in Task 3:

```rust
/// The panel's own HWND, via Slint's raw-window-handle integration.
/// Returns `None` before the window has ever been shown (no platform
/// window exists yet) or on any non-Win32 backend.
fn panel_hwnd(window: &MainWindow) -> Option<windows::Win32::Foundation::HWND> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle: slint::WindowHandle = window.window().window_handle();
    let raw = handle.window_handle().ok()?;
    match raw.as_raw() {
        RawWindowHandle::Win32(win32) => {
            Some(windows::Win32::Foundation::HWND(win32.hwnd.get() as *mut core::ffi::c_void))
        }
        _ => None,
    }
}
```

- [ ] **Step 3: Add the dismiss-poll timer**

In `fn main()`, find the `panel_timer` block (the one refreshing the
dashboard every 500ms) and add a new timer right after its closing `}`:

```rust
    // Polls rather than subclassing the window procedure - simpler, and
    // consistent with this file's existing Timer-based patterns
    // (tray_timer, panel_timer). 150ms is imperceptible as a dismiss
    // delay but cheap to poll.
    let dismiss_timer = slint::Timer::default();
    {
        let window_weak = window.as_weak();
        dismiss_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(150),
            move || {
                let Some(window) = window_weak.upgrade() else {
                    return;
                };
                if !window.window().is_visible() {
                    return;
                }
                let Some(hwnd) = panel_hwnd(&window) else {
                    return;
                };
                let foreground =
                    unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
                if foreground != hwnd {
                    let _ = window.window().hide();
                }
            },
        );
    }
```

- [ ] **Step 4: Build for the Windows target**

Run: `cargo build --target x86_64-pc-windows-gnu`
Expected: builds with no errors or warnings.

- [ ] **Step 5: Manual smoke test**

Build, copy to an NTFS path, and launch foreground as in earlier tasks.
Confirm:
- Left-click the tray icon to open the panel, then click anywhere else on
  the desktop (not the panel, not the tray icon) — the panel hides within
  about 150ms.
- Left-click the tray icon to open the panel, then click a tab button or
  a slider inside the panel — the panel stays open (clicking inside your
  own window doesn't change the foreground window away from it).
- Left-click the tray icon to open the panel, then left-click the tray
  icon again — it still toggles hidden immediately (Task 3's toggle
  behavior isn't masked by this timer).
- Open Settings or the Volume Mixer window from the panel, then click
  back on the panel — confirm the panel doesn't unexpectedly hide itself
  just because a different one of this app's own windows had focus in
  between (if it does, note this as a follow-up: it would mean the
  dismiss check needs to also allow this app's other windows, not just
  the panel's own HWND — do not silently work around it, surface it).

- [ ] **Step 6: Commit**

```bash
git add core/Cargo.toml core/src/main.rs
git commit -m "Auto-dismiss the panel when it loses the foreground"
```

---

## Self-Review Notes

- **Spec coverage:** Borderless/always-on-top (Task 2) — covered. Tab set
  and verbatim-ported content (Task 2) — covered. Tray click open/position
  including the `menu_on_left_click` correction (Task 3) — covered.
  Auto-dismiss via polling + `raw-window-handle-06` (Task 4) — covered.
  New dependency footprint from the spec — covered across Tasks 3 and 4,
  split at the point each is first needed. Non-goals (Power/Utilities/
  Controls/Quick-Toggles tabs, inlined Volume Mixer/Clipboard content,
  final icon art) — intentionally excluded, no task touches them.
- **Placeholder scan:** no TBD/TODO markers; every step has complete code
  or exact manual-verification checklists rather than vague "test it"
  instructions.
- **Type consistency:** `ScreenRect`/`ScreenSize`/`ScreenPoint` and
  `compute_panel_position`'s signature are identical between Task 1's
  definition and Task 3's call site. `MainWindow`'s `quit` callback name
  is identical between Task 2's `.slint` addition and its `main.rs`
  wiring. `panel_hwnd`'s return type matches what Task 4's dismiss timer
  compares against `GetForegroundWindow()`'s return type (both
  `windows::Win32::Foundation::HWND`).
