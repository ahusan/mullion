# Mullion: volume mixer fix, daily-drive essentials, rename, installer

Date: 2026-09-12

Turns `vorssaint-win` into **Mullion**, a tray app that is actually pleasant to
daily-drive: the per-app volume mixer stops fighting the user, the app stops
launching twice and looking like a green square, and there is a real installer.

## 1. Volume mixer: why it is glitchy

Three compounding causes, all in the same place.

**Blocking COM on the UI thread.** `modules/volume_mixer/src/com.rs`'s
`run_on_com_thread` spawns an OS thread per call and `join()`s it. That join
runs on the Slint UI thread. Every slider `changed` event during a drag pays
for: thread spawn, `CoInitializeEx`, `CoCreateInstance(MMDeviceEnumerator)`,
`GetDefaultAudioEndpoint`, `Activate`, a full session enumeration, a linear
scan for the pid, the set, then `CoUninitialize`. Tens of milliseconds,
synchronously, per event.

**The poll fights the drag.** `core/src/main.rs`'s 500ms `panel_timer` calls
`refresh_mixer_window` -> `snapshot()`, another blocking COM round-trip that
additionally does `OpenProcess` plus a version-resource read *per session*. It
then writes the polled volume back into the model, and the slider's
`value: session.volume` binding yanks the thumb to a value read *before* the
user's last write landed. This is the "slider jumps backwards" symptom.

**No coalescing or echo suppression.** Nothing throttles the write stream, and
there is no window after a local write during which the poll leaves that row
alone.

The dashboard tile is worse still: `core/src/main.rs` replaces the entire
`volume_sessions` model every 500ms, tearing down and rebuilding every row's
widgets at 2Hz.

### The fix: adopt the pattern `display_control` already uses

The audit's central finding is that this problem is already solved in this
repo. `display_control` drives DDC/CI, which is far slower than Core Audio, and
handles it correctly: a background poller thread owns the hardware handles,
`list_monitors()` is a cheap mutex read, and `set_brightness()` posts a command
to that thread instead of blocking. `sys_monitor`, `wsl_monitor`, `clipboard`
and `capture` all share that shape. `volume_mixer` is the only module that
never got it.

So the change is not a new architecture; it is bringing `volume_mixer` in line.

- **One long-lived COM thread.** `CoInitializeEx` once, hold the device
  enumerator and `IAudioSessionManager2` across polls, write snapshots into
  `Arc<Mutex<MixerSnapshot>>`. Removes per-call thread spawn and COM init.
- **Writes become non-blocking commands** over an `mpsc` channel, mirroring
  `PollerHandle::set_brightness`.
- **Coalesce the drag stream.** Drain the channel and keep only the newest
  value per `(target, kind)` before applying, so a fast drag applies its final
  position rather than replaying every intermediate one. A queued `Stop` is
  never stuck behind that backlog.
- **Optimistic echo with a suppression window.** A user write updates the
  shared snapshot immediately and stamps that row; the poller does not
  overwrite a stamped row from a hardware read until the window expires
  (~400ms). This is the specific mechanism that stops the snap-back.
- **UI reads become mutex reads.** `refresh_dashboard` and
  `refresh_mixer_window` do zero COM.
- **Stop the 2Hz full model replace** on the dashboard tile; reuse the pid
  diffing the mixer panel already has. The near-duplicate helper in `main.rs`
  gets unified.
- **Cache friendly-name lookups** keyed by exe path, so a poll no longer does
  `OpenProcess` plus a version-resource read for every session every tick.

Explicitly **not** doing `IAudioSessionEvents` push notifications. It is the
theoretically-correct Core Audio design, but it means COM callback objects with
fiddly lifetimes and marshalling. A dedicated poll thread with echo suppression
will feel instant. Revisit only if it does not.

### Testing

The coalescing and echo-suppression logic is pure and gets unit tests that run
without COM. The existing `#[ignore]`d live round-trip test stays.

## 2. Daily-drive essentials

- **Single-instance guard.** A named mutex; a second launch signals the running
  instance to show its panel, then exits. Today a second launch yields two tray
  icons, two pollers, and a second `RegisterHotKey` that silently loses.
- **Autostart.** `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, toggled
  from Settings and persisted.
- **A real icon.** `ui/src/tray_menu.rs` currently fills an RGBA buffer with a
  flat `#2e7d32`. Replaced with a designed Mullion mark (a window frame split
  by its mullion bar), generated as a multi-size `.ico`, embedded in the exe
  and used for the tray.

## 3. Rename to Mullion

Package names, binary to `mullion.exe`, window titles, tray tooltip, log
prefixes, docs. Config moves to `%APPDATA%\Mullion\config.toml`, **with a
migration** that adopts an existing `vorssaint-win\config.toml` on first run so
no settings are lost.

## 4. Installer

`installer/nsis/mullion.nsi` plus a build script that cross-builds the release
exe and runs `makensis`.

- Per-user install to `%LOCALAPPDATA%\Programs\Mullion`
- `RequestExecutionLevel user`, so no UAC prompt
- Start Menu shortcut
- A "start at login" checkbox writing the same registry key as the Settings toggle
- Uninstaller with an Add/Remove Programs entry
- Closes a running instance before install and uninstall

NSIS was chosen over WiX/MSI because it cross-builds from WSL, so the installer
can be produced and verified in the same environment as the rest of the build.
WiX needs a Windows host and would split the pipeline.

## Verification

`cargo check`, `clippy` and `test` against `x86_64-pc-windows-gnu`; unit tests
for the new pure logic; and a foreground smoke-launch of the real exe from an
NTFS path, per `PROJECT_PLAN.md`'s guidance about UNC paths and background
launches.
