# Panel shell: tray-flyout redesign

## Goal

Replace `MainWindow` (today's tile-grid dashboard, an ordinary bordered/titled
window) with a single tray-anchored flyout panel that mirrors the real
Vorssaint macOS app: borderless, positioned at the tray icon, dismisses on
outside click, with an icon tab row that switches sections in place instead
of stacking every module's content in one scrolling grid.

This is the first of several sub-projects toward matching Vorssaint's actual
UI (confirmed via vorssaint.com and the open-source
github.com/vorssaint/vorssaint-utils repo — see "Reference" below). It is
scoped to the panel's *shell*: chrome, positioning, dismiss behavior, and tab
switching. It deliberately does **not** redesign any module's internal
content — see Non-goals.

## Reference: what real Vorssaint does

Vorssaint's panel is a ~332pt-wide dark rounded card. Header: brand mark +
app name + a status pill. Below it, a horizontal icon-only tab bar in a
pill container (active tab gets a filled highlight) switches the content
area in place. Section content has a caps-case title + edit icon. Footer:
Settings + Quit buttons. Settings and per-utility actions (e.g. Clipboard)
open as their own separate windows — only navigation between the metric/
control tabs happens in-place.

Vorssaint's tabs, for reference (most have no equivalent module in this repo
yet — see the mapping table in Non-goals):
Keep Awake, Volume Mixer, System, Network, Disk, Power, Utilities, Controls,
and a conditional Brightness tab.

## Architecture

`ui/src/main_window.slint`'s `MainWindow` component is restructured into a
`PanelWindow`:

- `no-frame: true` — removes the OS title bar/border (a real, wired-through
  Slint `Window` property; verified against `i-slint-core-1.17.1/items.rs`
  and `i-slint-backend-winit-1.17.1/winitwindowadapter.rs`, which maps it to
  winit's `set_decorations`).
- `always-on-top: true` — keeps it above other windows while shown (same
  verification path).
- Fixed width ~360px (Slint px; not a pixel-for-pixel match to Vorssaint's
  332pt, just the same visual proportions). Height is NOT fixed — the
  content area sizes to its tab's natural content, capped by a max-height
  with an internal `ScrollView` (reusing the pattern already in
  `main_window.slint` today) so a tall tab (e.g. many WSL distros) scrolls
  instead of growing the window off-screen.
- Structure top to bottom: header (app name + a simple status readout),
  tab bar, content area (one visible section at a time), footer (Settings +
  Quit buttons, replacing today's header-embedded Settings button). The
  tray icon's right-click menu is unchanged and keeps its own Settings/Quit
  items too (see "Tray interaction" below) — having both is harmless
  redundancy, not a conflict.

### Tabs for this phase

One tab per **enabled** module, in this fixed order (matching the existing
`DASHBOARD_MODULES` order in `core/src/main.rs`):

1. System Monitor
2. Volume Mixer
3. Clipboard
4. WSL Monitor
5. Capture
6. Displays

Each tab's content is **the current `DashboardTile` body, moved verbatim** —
same text, sliders, and buttons as today, just switched via tabs instead of
laid out in the two-column scrolling grid. Concretely:

- System Monitor tab: today's CPU/RAM/GPU/Net/Disk text block, unchanged.
- Volume Mixer tab: today's slider + mute checkbox + session-count text +
  "Open Mixer" button (still opens `VolumeMixerWindow` as a separate
  window). The mixer's own per-app sliders are **not** inlined into the tab
  in this phase.
- Clipboard tab: today's count/preview text + "Open Clipboard History"
  button (still opens `ClipboardHistoryWindow` separately).
- WSL Monitor, Capture, Displays tabs: today's tile bodies, unchanged.

If zero modules are enabled, no tabs render; the content area shows today's
"No modules with a dashboard view are enabled..." hint, unchanged.

Tab buttons are placeholder text labels for this phase — short caps
abbreviations (`SYS`, `VOL`, `CLIP`, `WSL`, `CAP`, `DISP`) in a pill-row
container with the active tab given a filled/highlighted background,
matching Vorssaint's tab-bar treatment structurally. Real glyph icons are a
follow-up (see Non-goals).

## Tray interaction

Today: `tray-icon`'s `menu_on_left_click` defaults to `true`, so **both**
left- and right-click currently show the same native context menu (Show
Vorssaint / Settings... / Quit) via `MenuEvent` — confirmed by reading
`tray-icon-0.24.2`'s Windows platform impl (`WM_LBUTTONUP` triggers the menu
whenever `menu_on_left_click` is set, which it is by default). This phase
calls `tray.tray_icon.set_show_menu_on_left_click(false)` once at startup
(a real public method) so left-click stops opening that menu, freeing it up
for the panel toggle. `menu_on_right_click` is untouched, so right-click
keeps showing the context menu exactly as today.

With that done, this phase adds handling for `TrayIconEvent` (from
`TrayIconEvent::receiver()`, polled the same way `MenuEvent` already is in
the tray timer loop):

- **Left click**, acted on at `button_state: MouseButtonState::Up` only
  (Windows sends a separate `Click` event for button-down and button-up;
  acting on both would toggle the panel open then immediately shut on the
  same physical click) (`TrayIconEvent::Click { button: MouseButton::Left,
  button_state: MouseButtonState::Up, rect, .. }`): toggle the panel. If
  hidden, position it (see "Positioning" below) using `rect` and show it;
  if shown, hide it.
- The tray icon's most recently observed `rect` is cached in an
  `Rc<Cell<Option<Rect>>>` so the right-click menu's existing "Show
  Vorssaint" item can reuse the same open/position logic (falling back to
  the primary monitor's bottom-right corner if no rect has been observed
  yet, e.g. before the first hover/click). The right-click menu is
  otherwise unchanged (Show Vorssaint / Settings... / Quit all keep working
  as today).
- Other `TrayIconEvent` variants (`Enter`/`Move`/`Leave`/`DoubleClick`) are
  ignored.

### Positioning

Given the tray icon's `rect: Rect { position, size }` (physical pixels) and
the panel's logical size:

1. Horizontal: center the panel on the icon's horizontal midpoint
   (`rect.position.x + rect.size.width / 2`), clamped so the panel's left
   edge is >= 8px from the screen's left edge and its right edge is <= 8px
   from the screen's right edge.
2. Vertical: place the panel's bottom edge 8px above the icon's top edge
   (`rect.position.y - panel_height - 8`) — correct for the common
   bottom-taskbar case. If that would put the panel's top above the
   screen's top edge (very tall content on a short screen), clamp the top
   edge to 8px instead.
3. Apply via `window.window().set_position(...)` — a real public API
   (`i-slint-core-1.17.1/api.rs::Window::set_position`), taking a physical
   or logical position.

Screen dimensions come from the existing `slint::Window` / winit monitor
APIs available through the same `raw-window-handle-06` feature added below,
or via `tray-icon`'s own rect data cross-referenced with `GetSystemMetrics`
if simpler at implementation time — exact source is an implementation
detail, not a design constraint.

### Auto-dismiss on outside click

Rather than subclassing the window procedure (`SetWindowSubclass`/
`SetWindowsHookEx`), which is more code and more failure modes, this reuses
the polling pattern already used elsewhere in `core/src/main.rs`
(`panel_timer`, `tray_timer`):

- A new `slint::Timer` (~150ms interval, matching the existing timers'
  granularity) compares `GetForegroundWindow()` (via the `windows` crate)
  against the panel's own `HWND`.
- The panel's `HWND` is obtained once via Slint's `raw-window-handle-06`
  feature: `window.window().window_handle()` →
  `raw_window_handle_06::RawWindowHandle::Win32(handle)` → `handle.hwnd`.
  This requires enabling the `raw-window-handle-06` feature on the `slint`
  dependency in `core/Cargo.toml` (currently not enabled).
- On mismatch (foreground window is neither the panel nor, if open, a
  window it legitimately spawned like a system dropdown — none exist yet
  in this phase), hide the panel. Only runs while the panel is visible; the
  timer is a no-op (or simply not started) otherwise, so it doesn't run
  unconditionally in the background.
- Clicking the tray icon again while the panel is open is handled by the
  left-click toggle above, not by this timer (the toggle check happens
  first).

### New dependency footprint

- `core/Cargo.toml`: enable `raw-window-handle-06` feature on the existing
  `slint = "1.17.1"` dependency (Windows-only `[target.'cfg(windows)']`
  block, same place `slint` is already declared).
- `core/Cargo.toml`: add `windows = { version = "0.62.2", features =
  ["Win32_UI_WindowsAndMessaging", "Win32_Foundation"] }` under the same
  `[target.'cfg(windows)'.dependencies]` block (version pinned to match
  what `hotkeys/Cargo.toml` already uses, for consistency).

No changes to any module crate (`modules/*`) — this is purely
`core`/`ui` chrome work.

## Visual fidelity notes (risks, not blockers)

- **Rounded corners / blur**: Vorssaint's card has rounded corners and a
  glass/blur background. Slint's winit backend requests a transparent
  surface by default for some configurations
  (`with_transparent(true)` in `winitwindowadapter.rs`), which — combined
  with a `Rectangle` filling the window with `border-radius` and a
  transparent window background — may produce genuine rounded corners with
  the OS desktop showing through outside the rounded shape. This is
  unverified against the actual femtovg-on-Windows render path (this
  repo's default renderer). **Fallback**: a plain rectangular borderless
  panel with square corners — still a large visual improvement over
  today's titled window, and everything else in this spec (positioning,
  dismiss, tabs) works identically either way. Verify empirically during
  implementation; do not block the rest of the work on this.
- **Tab icons**: text-label placeholders per "Tabs for this phase" above,
  not Vorssaint's SF Symbol-style glyphs. A follow-up sub-project should
  pick a concrete icon approach (bundled icon font vs. hand-drawn `Path`
  icons) once the shell itself is working.

## Non-goals (explicitly out of scope for this sub-project)

- Splitting System Monitor's combined tile into real System / Network /
  Disk tabs with sparkline history and a memory-pressure badge (own
  sub-project — needs a rolling-history data layer that doesn't exist yet
  in `sys_monitor`).
- Inlining Volume Mixer's real per-app sliders into its tab instead of
  opening a separate window.
- Any tab with no existing module backing it: Power, Utilities, Controls,
  Quick Toggles, Keep Awake. None of these have a corresponding module in
  this repo today (window_snap/switcher are the closest analogue to
  Controls, but are headless/hotkey-only with no UI currently — wiring
  them into a Controls-style tab is future scope).
- WSL Monitor and Capture have no Vorssaint equivalent at all (Windows/WSL-
  specific additions) — they get a tab here for shell-consistency, no
  attempt is made to reconcile them with the reference design.
- Final icon artwork.

## Testing

- `cargo test --target x86_64-pc-windows-gnu` continues to pass unchanged
  (no module-crate logic changes).
- Manual smoke test per `PROJECT_PLAN.md`'s dev-environment notes (build,
  copy the `.exe` to an NTFS path, launch foreground/synchronous): confirm
  left-click opens the panel positioned at the tray icon, right-click menu
  still works, clicking outside the panel dismisses it, tab switching shows
  the right content per enabled module, and toggling modules off in
  Settings removes their tab immediately (same mechanism as today's tile
  visibility).
- No new automated UI test is planned — Slint window-chrome/positioning
  behavior isn't practically unit-testable; this stays a manual verification
  item, consistent with how `SettingsWindow`/`VolumeMixerWindow` are
  verified today.
