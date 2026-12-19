# Mullion

A modular Windows system toolkit in native Rust. No Electron, no webview, no
.NET runtime — it sits in the notification area and stays out of the way.

Named for the bar that divides a window into panes.

## Modules

Each one runs independently and can be switched off from Settings. A disabled
module holds no threads, hooks or handles.

| Module | What it does | Default |
| --- | --- | --- |
| Clipboard History | The last 200 copies, text and images, searchable and kept across restarts; Ctrl+Alt+Win+V pops them up at the mouse to paste; ✕ on a row removes it | on |
| Per-App Volume Mixer | Master volume plus every app inline, with app icons | on |
| System Monitor | CPU, RAM, GPU, network and disk, with sparklines | on |
| Window Snapping | Snap windows to half-screen zones by hotkey | on |
| App Switcher | Alt-tab replacement with live previews | on |
| Screenshots | Windows' Screenshots folder in a grid, newest first, one click to copy again; full-screen captures by hotkey save there too; ✕ sends a screenshot to the Recycle Bin | on |
| WSL Monitor | Per-distro CPU/RAM/disk, which Task Manager can't show | off |
| Display Control | Monitor brightness and contrast over DDC/CI | off |

`wsl_monitor` and `display_control` are opt-in: the first shells into each
distro on a timer, and DDC/CI support varies enough across monitors, docks and
KVMs that it shouldn't be assumed to work.

<p align="center"><img src="site/img/clipboard-demo.gif" width="440" alt="Copying text, searching the clipboard history, and a new snip landing in the Screenshots grid, one click from the clipboard"></p>

## In the tray

- **Numbers on the taskbar.** CPU %, RAM % and GPU temperature sit next to
  the clock as live numbers, each in its own tray icon. On Windows 11 22H2
  and later Mullion keeps them out of the ^ overflow on first run; an icon
  you hide yourself stays hidden. On Windows 10, drag them out once. Each
  stat has its own colour (CPU blue, RAM purple, GPU orange), with the key
  beside its toggle under Settings → On the taskbar, where you pick which
  ones show. They need System Monitor.
- **Hover card.** Resting the mouse on any Mullion icon shows a card with
  the stats chosen under Settings → Hover card. It never takes focus from
  the app you're in.
- **Quick paste.** Ctrl+Alt+Win+V opens the clipboard history at the mouse:
  type to filter, ↑/↓ and Enter (or a click) to paste into the app you were
  in, Delete to remove the highlighted entry, Esc to close. Apps running as
  administrator refuse the paste, but the entry is still on the clipboard
  for Ctrl+V.
- **Removing one thing.** ✕ on a clipboard row or a screenshot removes just
  that one. A snip is both, so removing it from either place removes both:
  the clipboard entry goes, and the file goes to the Recycle Bin, where you
  can restore it.
- **Keep awake.** Click the cup at the top of the panel (or right-click the
  tray icon → Keep awake) and pick 30 minutes, 1 hour, 2 hours or until you
  turn it off. The cup lights up with the time left, or "Awake" when it runs
  until turned off; click it again to change or turn it off. While it's on, the PC doesn't
  sleep and the screen stays on (no screen saver); the tooltip and hover
  card show the time left. It ends when Mullion quits, so a forgotten session
  can't outlive a restart. An IT policy that locks the PC after a set idle
  time may still lock it.

## Installing

Download `Mullion-Setup-<version>.exe` from the
[latest release](../../releases/latest) and run it. It installs per-user into
`%LOCALAPPDATA%\Programs\Mullion`, so there's no administrator prompt, and it
offers a Start Menu shortcut and a "start at sign-in" option. Uninstall from
Add/Remove Programs like anything else.

**Windows will warn you the first time.** Mullion is unsigned: publicly-trusted
code-signing keys have to live on a hardware token or a cloud HSM, which isn't
worth it for a project this size. SmartScreen will say "Windows protected your
PC" — click **More info → Run anyway**.

If you'd rather check the download first, every release publishes a `.sha256`
alongside the installer:

```powershell
Get-FileHash .\Mullion-Setup-<version>.exe -Algorithm SHA256
```

Releases are built from a tag by GitHub Actions, so the workflow log shows the
commit each installer came from and the checksum it produced.

Settings live in `%APPDATA%\Mullion\config.toml` and survive uninstalling. An
existing `vorssaint-win` config is picked up automatically on first run.

Hotkeys are listed in Settings and rebound by editing `config.toml` while
Mullion is closed (it saves over edits made while it runs) — for example:

```toml
[hotkeys]
"capture.screen" = "Ctrl+Shift+4"
```

A file that fails to parse is kept as `config.toml.bad` and Mullion starts
on defaults. If something goes wrong, `%APPDATA%\Mullion\mullion.log` records it. The app
has no console, so that file is the only place errors surface.

## Building

Development happens on WSL2, cross-compiling to Windows.

```sh
rustup target add x86_64-pc-windows-gnu
sudo apt install -y mingw-w64 nsis

cargo test --workspace --target x86_64-pc-windows-gnu   # runs via WSL interop
installer/build-installer.sh                            # -> dist/Mullion-Setup-<version>.exe
```

`cargo test` (no `--target`) also works on the host for the pure logic —
settings, the registry, volume command coalescing — since every module gates
its Win32 surface behind `cfg(windows)`.

The app icon is generated, not checked in as opaque artwork:

```sh
python3 assets/generate_icon.py
```

### Running a dev build

Copy the exe to a real NTFS path before launching it. Run straight out of
`target/`, and its image path is a `\\wsl.localhost\...` UNC that Windows can
lose track of once the WSL VM goes idle — which shows up as a blank window or
a "can't find mullion.exe" error while the process is still alive.

```sh
cp target/x86_64-pc-windows-gnu/release/mullion.exe \
   "/mnt/c/Users/<you>/AppData/Local/mullion-dev/mullion.exe"
```

Launch it in the foreground rather than backgrounding it — see the dev notes
in `PROJECT_PLAN.md`.

## Design notes

- Every module that touches slow hardware owns a background worker thread and
  publishes a cached snapshot. The UI thread only ever takes a mutex read, so
  a COM round-trip or a DDC/CI exchange can never stall a frame.
- Writes from a slider are posted to that worker, coalesced to the newest
  value, and shielded by a short echo-suppression window so a poll landing
  mid-drag can't yank the control backwards. See
  `modules/volume_mixer/src/commands.rs`.
- No telemetry and no network calls.

Design notes for individual subsystems live in [`docs/specs/`](docs/specs).

## License

MIT — see [LICENSE](LICENSE).
