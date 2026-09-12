# Mullion — Project Plan

A modular, native Windows system toolkit in pure Rust. No webview, no Electron, no .NET runtime. Menu-bar/tray-resident app where each feature (module) can be toggled on/off independently, mirroring Vorssaint's macOS design.

## Tech stack decisions

- **Language:** Rust (stable toolchain)
- **GUI:** Slint (declarative, own renderer, low memory, good design tooling) — fallback option: iced, if Slint's licensing terms become a blocker for any module
- **Windows API bindings:** `windows-rs` (official Microsoft crate, covers Win32 + COM + WinRT)
- **Tray icon / system tray integration:** `tray-icon` crate
- **Settings persistence:** `serde` + `toml`, stored in `%APPDATA%\mullion\config.toml`
- **Installer:** NSIS → a per-user `Setup.exe` (no UAC prompt), cross-built from WSL. Chosen over `cargo-wix`/MSI because WiX needs a Windows host to package, which would split the build across two machines; see `installer/`.
- **Modularity model (v1):** compile-time feature flags + runtime enable/disable per module. Idle modules spin down threads/hooks to near-zero CPU/RAM. True dynamic `.dll` plugin loading is a v2 consideration once ABI strategy is settled — do not attempt in v1.

## Workspace structure

```
mullion/
├── Cargo.toml                 # workspace root
├── core/
│   ├── src/
│   │   ├── main.rs            # entry point, tray icon, event loop
│   │   ├── registry.rs        # ModuleRegistry: holds enabled modules
│   │   ├── settings.rs        # load/save config.toml
│   │   └── module_trait.rs    # trait Module { init, shutdown, is_running, name }
├── modules/
│   ├── volume_mixer/          # Core Audio: IAudioSessionManager2 / ISimpleAudioVolume
│   ├── sys_monitor/           # PDH counters, NVAPI (GPU), tray display
│   ├── window_snap/           # SetWindowPos, EnumDisplayMonitors, hotkeys
│   ├── clipboard/             # WM_CLIPBOARDUPDATE listener + snippet store
│   ├── switcher/              # EnumWindows, DwmRegisterThumbnail, WinEventHook
│   ├── capture/               # Windows.Graphics.Capture (WinRT)
│   └── wsl_monitor/           # per-distro CPU/RAM/disk stats, opt-in only (off by default)
├── ui/
│   ├── src/
│   │   ├── main_window.slint  # module list / toggle switches
│   │   ├── settings.slint     # per-module settings panels
│   │   └── tray_menu.rs       # right-click tray menu wiring
└── installer/
    ├── nsis/mullion.nsi       # per-user installer definition
    └── build-installer.sh     # cross-builds exe + packages Setup.exe
```

## Module trait contract

Every module implements:

```rust
trait Module {
    fn name(&self) -> &'static str;
    fn init(&mut self) -> Result<(), ModuleError>;   // start hooks/threads
    fn shutdown(&mut self);                          // tear down cleanly
    fn is_running(&self) -> bool;
    fn settings_panel(&self) -> Option<SlintComponent>; // optional per-module UI
}
```

Core registry iterates enabled modules from `config.toml` at startup and calls `init()` only on those. Toggling a module off in the UI calls `shutdown()` and drops all its resources — no dangling threads.

## Build order (v0.1 → v1.0)

Ship incrementally, one working module at a time, so there's always a testable app.

1. **Scaffold core shell** — tray icon, empty module registry, Slint window showing a list with on/off toggles that do nothing yet. Settings persist to disk. This is the skeleton everything else plugs into.
2. **Clipboard history + snippets** — simplest Win32 surface (`WM_CLIPBOARDUPDATE`), immediate daily-use value, good first real module to validate the trait contract.
3. **Per-app volume mixer** — Core Audio COM interop, moderate complexity, self-contained (no window management needed).
4. **System monitor** — PDH counters for CPU/RAM (straightforward), NVAPI for GPU (harder, vendor-specific — stub with "unsupported GPU" fallback if needed for v0.1).
5. **Window snapping/layout** — `SetWindowPos` + monitor enumeration + global hotkeys. Needs a hotkey-registration layer shared with the switcher module, so build this before switcher.
6. **App switcher w/ live previews** — hardest module (DWM thumbnail API, `WinEventHook` for foreground tracking). Do this after window_snap so hotkey infrastructure already exists.
7. **Screen capture** — `Windows.Graphics.Capture`, treat as an independent late addition since nothing else depends on it.
8. **WSL monitor** — independent, no dependency on other modules. Ships disabled by default (see notes below); only appears active once a user opts in.
9. **Installer polish** — ~~MSI via cargo-wix~~ done as a per-user NSIS `Setup.exe` (`installer/build-installer.sh`); code signing still outstanding (optional, but avoids SmartScreen warnings).

## WSL monitor module — design notes

No existing Windows GUI tool does this well: Task Manager only shows an aggregated `Vmmem`/`VmmemWSL` figure covering WSL2 plus Docker Desktop, Hyper-V, Sandbox, and Android emulators combined — no per-distro breakdown. This module fills that gap.

- **Distro discovery:** `wsl --list --verbose` (or the WSL COM/API equivalent if `windows-rs` exposes one) to enumerate running distros.
- **Per-distro CPU/RAM:** shell into each running distro (`wsl -d <name> -- cat /proc/stat`, `/proc/meminfo`) on a polling interval — cheap enough at low frequency (e.g. every 2–5s), avoid polling faster than needed since this is explicitly an opt-in, not-everyone-wants-it feature and shouldn't burn cycles for users who never open its panel.
- **Aggregate VM footprint:** cross-reference against the same PDH-based approach used in `sys_monitor` to show the host-side `Vmmem` figure alongside the per-distro breakdown, so a user can see "the OS says X total, here's the split."
- **Disk:** `df -h /` inside each distro for used/free; VHDX file size on the Windows side via filesystem metadata if useful.
- **Opt-in behavior:** this module must default to **disabled** in `config.toml` and not spawn any WSL shell calls, threads, or polling until a user explicitly enables it from the module list — unlike core modules (volume, clipboard, window snap) which are reasonable defaults-on, this one is niche and has real per-poll overhead, so it should never run silently in the background for someone who didn't ask for it.

## Notes for Claude Code

- Target Windows 10 1903+ / Windows 11 (needed for `Windows.Graphics.Capture` and modern DWM APIs).
- Use `windows-rs` typed bindings, not raw FFI, wherever a binding exists — far fewer unsafe blocks to audit.
- Each module should be its own crate in `modules/` so it can be compiled out entirely via Cargo features if a user wants a minimal build — even before runtime toggling exists.
- No telemetry, no network calls except an optional, user-controlled update check (matches Vorssaint's own stance and fits a "very efficient, no bloat" goal).

## Dev environment note

Primary development happens on WSL2/Linux, which has no Windows GUI session. The crate targets `x86_64-pc-windows-gnu` for fast `cargo check` iteration from WSL (this only needs the `rustup` target, not a linker, since `cargo check` doesn't link). Producing an actual runnable `.exe` needs either:

- a `mingw-w64` cross linker installed in WSL (`sudo apt-get install mingw-w64`) plus `cargo build --target x86_64-pc-windows-gnu`, then launching the `.exe` from WSL via Windows interop (it runs as a real Windows process with full desktop/tray access), or
- building natively on a real Windows machine with the MSVC toolchain (`x86_64-pc-windows-msvc`) — required anyway for `cargo-wix`/MSI packaging and code signing in the installer step.

With `mingw-w64` installed, WSL's interop also runs `.exe` test binaries transparently, so `cargo test --target x86_64-pc-windows-gnu [-p <crate>]` executes real Windows-target tests directly from WSL — no separate Windows shell needed for that. Module crates gate real OS integration behind `cfg(windows)` (see `clipboard`, `volume_mixer`) with a no-op fallback elsewhere, so pure logic (`cargo test -p <crate>` on the host target) and the real Windows path (`--target x86_64-pc-windows-gnu`) can both be exercised from this box. Tests that touch live system state (e.g. `volume_mixer`'s mute round-trip) are `#[ignore]`d and meant to be run manually with `-- --ignored`.

**Launch the built `.exe` from a native Windows path, not the WSL mount.** Running it straight out of `target/x86_64-pc-windows-gnu/debug/` means its backing image path is `\\wsl.localhost\...` — after the WSL VM sits idle for a while, Windows can lose track of that UNC path for background operations (taskbar previews, DWM's periodic checks on running windows), producing a "can't find mullion.exe" error and/or a blank white window, even though the process is still technically alive. Fix: copy the built `.exe` to a real NTFS path before launching, e.g.:

```
cp target/x86_64-pc-windows-gnu/debug/mullion.exe \
   "/mnt/c/Users/<you>/AppData/Local/mullion-dev/mullion.exe"
```

then launch from there. This survives the WSL VM going idle.

**Don't background-launch it (`&`, `nohup`, or the agent's `run_in_background`) for testing.** A prior bug in the shared `hotkeys` worker thread meant `RegisterHotKey`/`PostThreadMessageW` could race the thread's message-queue creation and hang forever if the register call landed too early (now fixed — the worker forces queue creation with a `PeekMessageW` priming call before announcing it's ready) — background-launching happened to make that race far more likely to lose, hanging the whole app before it ever reached tray/window creation. It's fixed now, but a synchronous foreground launch (`timeout 180 ./mullion.exe > log 2>&1`, blocking the shell for the duration) remains the more reliable way to smoke-test a build, since it gives the process's early startup path a normal scheduling window.
