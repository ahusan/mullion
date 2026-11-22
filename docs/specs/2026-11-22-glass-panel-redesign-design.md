# Glass panel redesign

Status: approved 2026-11-22. The owner's condition: match the mockup exactly, including its small touches (see "Fidelity").

## Why

The owner has used Mullion daily and finds it dated and clunky. The panel is
mostly empty space: text-abbreviation tabs (SYS, NET, DSK…), Slint's default
pink slider, and a Volume tab that is one master slider plus an "Open Mixer"
button to a second window. The reference they want to match is Vorssaint (a
macOS menu-bar toolkit): frosted glass, icon tabs, everything inline. They
looked at a Windows 11 Quick Settings direction and rejected it as dated.

Success is the owner opening the tray panel and it looking like the mockup
(`.superpowers/brainstorm/*/content/panels.html`): a frosted panel with the
wallpaper blurred through it, one accent colour, and the per-app mixer right
there.

## Goals

- Real frosted-glass panel over the desktop, rounded corners, dark.
- One accent colour across the UI: the Windows accent by default, or one of
  four built-ins (copper `#f0a274`, blue `#5c9dff`, mint `#4fd1a5`, violet
  `#a78bfa`), chosen in Settings.
- Icon tab strip; System, Network and Disk merged into one System tab.
- Volume tab lists every app inline (real exe icon, name, slider, %, mute),
  replacing the separate mixer window.
- System tab as in the mockup: CPU and GPU tiles with big numbers and
  sparklines, memory bar with pressure label, network down/up with sparkline,
  disk bar with read/write, uptime and session totals in the footer.
- Display tab: one card per monitor, thick brightness/contrast sliders, quick
  presets 25/50/70/100.
- Clipboard, Capture, WSL and the Settings window restyled in the same
  language (not mocked; same tokens and card shapes).

## Non-goals

- No per-app output device picker and no volume boost above 100%
  (Vorssaint has both; the mockup doesn't).
- No light theme. The panel is dark glass only.
- No animation work beyond what Slint widgets already do.

## Anti-goals

- Copying Vorssaint's code, icons or artwork. It is GPL-3.0; Mullion is MIT.
  Ideas and layout only; icons are drawn fresh as simple stroke paths.
- Looking like a Windows 11 flyout or a Fluent control gallery.
- A redesign that regresses the volume fix: sliders must stay two-way bound
  (`<=>`) and rows updated in place (`set_row_data`).

## Constraints

- Slint 1.17.1, default winit backend with the FemtoVG renderer;
  `raw-window-handle-06` is already enabled, so the panel's HWND is available.
- windows-rs 0.62. Cross-compiled from WSL; gates are clippy (zero warnings)
  and `cargo test --workspace --target x86_64-pc-windows-gnu`, which run the
  Windows binaries natively through WSL interop.
- Pure logic stays host-testable (the existing `cfg(windows)` split).

## Approaches

| | How | Trade-off |
| --- | --- | --- |
| **A. Real DWM blur (chosen)** | Panel window background transparent; DWM draws an acrylic backdrop behind it. | Real glass with the live desktop behind it. Needs a see-through Slint window (unproven, so it's spiked first) and some DWM code. Windows 11 22H2+ only. |
| B. Fake glass | Semi-opaque dark tint, no blur. | Works everywhere, no Windows code, but reads as a dark card, not glass. |

The owner picked A. B is kept as the automatic fallback wherever A is
unavailable (Windows 10, older Windows 11, transparency effects turned off,
or the DWM call failing).

## Design

### 1. Glass (spike first)

On the panel window, after it is created and before first show:

- `DwmSetWindowAttribute(DWMWA_USE_IMMERSIVE_DARK_MODE, TRUE)` so the
  acrylic is the dark variant.
- `DwmSetWindowAttribute(DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_TRANSIENTWINDOW)`.
- `DwmExtendFrameIntoClientArea` with all margins `-1`.
- `DwmSetWindowAttribute(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND)`.

The Slint `MainWindow` background becomes a translucent tint
(`rgba(30,30,36,.55)`-ish) over the backdrop when glass is on, and a solid
`#1c1c22` when off. Core decides with an `in property <bool> glass` set from:
the backdrop call succeeded **and** `HKCU\Software\Microsoft\Windows\
CurrentVersion\Themes\Personalize\EnableTransparency` is not `0`.

**The spike is step one of the plan and gates the rest.** Today the panel
is a Slint `no-frame`, `always-on-top` winit window that core positions with
`set_position` and hides on focus loss. The spike applies the DWM calls to
that window's HWND (via `raw-window-handle-06`) with a transparent Slint
background.

- **Pass:** the blurred desktop is visible through the panel, the corners are
  rounded, and there is no black or white fringe. It is checked by eye on the
  owner's machine.
- **Allowed while spiking (my call):**
  - Adding window styles the backdrop needs, such as a thick frame with no
    caption, as long as focus-loss dismissal and positioning still work.
  - Switching to another Slint built-in renderer (Skia, or the software
    renderer), if FemtoVG's OpenGL surface won't composite alpha, as long as
    the cross-compile and gates keep working.
- **Fail:** none of that works. Stop and bring it back to the owner before
  any restyling, because B alone is a different-looking product.

The Settings and clipboard history windows get the same glass and Theme in
this plan; they share the helper (my call). Fallback look on Windows 10:
solid `#1c1c22` with square corners. Rounding there would need a
transparent window anyway, and it isn't worth it (my call).

### 2. Theme and accent

A `Theme` global in a new `ui/src/theme.slint` holds every colour, radius and
spacing token (values from the mockup's `:root`). Every `.slint` file uses it;
no hex literals outside it. `accent` is an `in-out` property set from Rust.

Settings gains an `[appearance]` section:

```toml
[appearance]
accent = "windows"   # or "copper", "blue", "mint", "violet"
```

Unknown values fall back to `"windows"` (logged). An accent change is pushed
to every window that is open at the time, not only the ones opened later
(my call). Resolving `"windows"`:
`UISettings::GetColorValue(UIColorType::AccentLight2)`. It is the lighter
accent shade Windows itself uses on dark surfaces, so it stays readable on
dark glass. Fallback is copper if WinRT fails. Re-read each time the panel
opens, so a change in Windows shows up without restarting.

Settings window gets an Appearance section: five swatches (Windows accent
first, showing its current colour), applied immediately and saved.

### 3. Tabs

An icon strip at the top, as mocked: System, Volume, Clipboard, Capture,
WSL, Display: six tabs, each shown only if its module is on (today's
`effective-tab` fallback logic carries over). Icons are small stroke-path
`Path` elements in a `ui/src/icons.slint`. The gear in the header opens
Settings; Quit moves into the Settings window and stays in the tray's
existing right-click menu (Show / Settings / Quit), freeing the footer.

### 4. Volume tab

- Master card: output device name (read-only, from the default endpoint's
  friendly name, refreshed on the same poll as master volume), a thick slider with speaker icon, percentage, mute button.
- "Apps · N playing" section: one row per grouped app (the grouping shipped
  in 2c994c1): exe icon, display name, % (or "muted"), thin slider, mute
  button. A hover "hide" action on the row hides the app.
- "Hidden apps (N)" collapsed line at the bottom; expanding it lists hidden
  apps with an unhide action. Persistence already exists:
  `[volume_mixer] hidden_apps`, keyed by exe name. Rows reuse today's
  `sessions_model` and `set_row_data` sync unchanged.
- The separate mixer window, its LineEdit typed-percentage entry and the
  "Open Mixer" button are removed. (Builder's call, recorded: typed entry is
  dropped; the slider plus % readout covers it.)

**Exe icons:** `AudioSession` gains `image_path: Option<String>` (the path
`com.rs` already resolves). Core extracts a 32px icon per distinct path,
using `SHGetFileInfoW`/`ExtractIconExW` to get the HICON, then `GetIconInfo` +
`GetDIBits` to get the RGBA. Icons are cached by path for the life of the
process and turned into `slint::Image`. If there is no path or the extraction
fails, the row shows a rounded tile in a colour derived from the name, with
the name's first letter. The colour derivation is pure, so it can be tested.

### 5. System tab

Grid as mocked, from data that exists today (`SystemStats`, history
sparklines, session totals):

- CPU and GPU tiles: big %, sparkline. The CPU header shows the current
  clock, `\Processor Information(_Total)\Processor Frequency` ×
  `% Processor Performance` / 100, formatted `4.6 GHz`. The GPU header shows
  the temperature when it is known (`temp_c > 0`).
- Memory: used / total GB, %, bar, pressure chip from the existing
  three-level `MemoryPressure` (Normal / Caution / Critical).
- Network: ↓ and ↑ rates, two-line sparkline (down in the accent colour, up
  in dim white). The header shows the kind of the busiest physical adapter,
  `Wi-Fi` or `Ethernet`, read from `GetAdaptersAddresses` `IfType` (71 or 6)
  at startup.
- Disk: used / total, bar, read/write rates.
- Footer: uptime (`GetTickCount64`, formatted `3 d 7 h`, a pure and tested
  formatter) and session download/upload totals.

### 6. Display tab

One card per monitor: name, then a connection line such as `DisplayPort ·
DDC/CI` (the output technology comes from `QueryDisplayConfig`'s
`DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY`; the line is just "DDC/CI" if that
lookup fails), thick brightness and
contrast sliders with icons and %, presets 25/50/70/100 (a preset calls the
existing `set-display-brightness`). Monitors without DDC/CI get a dimmed card
saying so. Brightness/contrast stay one-way bound (Slint can't two-way bind
through the enclosing `if`). The display worker's latest-value coalescing
already handles the drag case.

### 7. Clipboard, Capture, WSL, Settings

Same cards, section headers and buttons. Settings window: cards for Modules
(switches), Appearance (swatches), Tray tooltip, Startup, Hotkeys (read-only
list), and Quit.

### 8. Size and overflow

The panel keeps today's fixed size (about 460×620). A tab's content scrolls
inside it, as it does now; long app lists and many monitors scroll, and the
window never grows (my call).

## Fidelity

The owner approved the mockup itself, so these are requirements, not
polish:

- **Header:** the Mullion window mark drawn in the accent colour, the title,
  and a gear at the right.
- **Tab strip:** a recessed dark track. The active tab is a raised pill with a
  1px top highlight, and its icon is in the accent colour. Inactive icons are
  dim.
- **Thick sliders:** an accent fill with the icon inside it. Used for master
  volume, brightness and contrast.
- **App rows:**
  - A rounded app icon.
  - The name, with the % or "muted" right-aligned in a dim colour.
  - A thin slider with a white knob.
  - A square mute button that turns red-tinted when muted, with the slider
    fill dimmed.
- **Section labels:** small caps, with dim inline detail ("APPS · 5 playing").
- **Sparklines:** an accent line with a soft accent fill under it.
- **Memory pressure chip:** a pill, green, amber or red.
- **Footer:** uptime and session totals in dim text.
- **Display cards:**
  - A monitor icon, with the connection on a subtitle line.
  - Preset chips; the preset matching the current value is highlighted in the
    accent colour.
  - A dimmed card for screens without DDC/CI.
- **Surfaces:** cards are a faint white tint on the glass, with a hairline
  border and 12px radius; the panel has a 16px radius.

The last step of the plan compares release screenshots of each tab side by
side with the mockup, item by item down this list.

## Left to the builder

Exact spacing, font sizes and icon paths (match the mockup by eye); how the
`Theme` global is threaded to the other windows; the colour-hash function for
fallback app tiles; the plumbing that reads the endpoint name.

## Testing

- Pure and host-tested: CPU clock and adapter-kind formatting;
  output-technology to label mapping; accent setting parse and fallback; `"windows"`
  resolution's fallback path; uptime formatter; fallback app-tile colour
  being stable for a name; the existing grouping tests.
- Windows-target tests (run natively via interop): icon extraction returns a
  non-empty image for `C:\Windows\explorer.exe`; reading the accent colour
  returns something.
- The glass spike is verified by eye on the owner's machine, with a
  screenshot.
- Final check: build release, run it, screenshot each tab and compare with
  the mockup; then those screenshots fill `site/img/`.
