# Mullion: the foundation slice

Date: 2026-09-13

Prepares the eight modules for a round of depth work by fixing four
cross-cutting problems that would otherwise be solved eight times, badly. No
new features ship here. The visible result is that the app can tell you what
went wrong, and that its knobs live in `config.toml` instead of in `const`
declarations.

## What prompted this

A user report — "enabling WSL crashes the app" — took a full code read to
diagnose, because the installed app had no way to say anything at all.

The actual cause was one missing flag: `modules/wsl_monitor/src/poller.rs`
spawned `wsl.exe` without `CREATE_NO_WINDOW`. Mullion is a GUI-subsystem
process with no console of its own, so Windows handed every spawn a fresh
console window, which took the foreground; the panel's focus-loss
auto-dismiss (`core/src/main.rs`'s `foreground_is_own_process`) read that as
the user clicking away and hid itself, once per three-second poll. Nothing
crashed. The panel was being dismissed, correctly, in response to a signal
that was wrong.

That has been fixed. What it exposed is the subject of this document:

- **The app was blind.** No panic hook, no log, and 28 `eprintln!` calls
  writing to a stderr that a `windows_subsystem = "windows"` build does not
  have. (`eprintln!` does not fail there — a detached stderr reports success
  and discards the line — so those calls were silently useless rather than
  dangerous.)
- **A worker panic is an app-killer.** The poller held its snapshot behind
  `.lock().unwrap()`, so any panic on that thread poisoned the mutex and made
  every subsequent UI refresh panic too. The same pattern is in five other
  modules.
- **Nothing is configurable but on/off.** Poll intervals, clipboard capacity,
  capture directory and every hotkey are compile-time constants.

## 1. Diagnostics moves down into `module-api`

`core/src/diagnostics.rs` already exists: a panic hook plus an appending,
size-rotated log at `%APPDATA%\Mullion\mullion.log`. It is in the wrong crate.
`core` depends on every module, so no module can reach it — which is precisely
why those `eprintln!` calls were written in the first place. There was nowhere
else to put them.

Move it to `mullion-module-api`, the zero-dependency contract crate that
everything already depends on. `module-api` also takes ownership of
`config_dir()`, and `core::settings::config_path()` becomes
`module_api::config_dir().join("config.toml")` — so the log and the config
agree on one location by construction rather than by two copies of the same
`%APPDATA%` join.

Then sweep the 27 remaining `eprintln!` calls onto it. Calls already gated
behind `#[cfg(debug_assertions)]` (per-poll stat dumps in `sys_monitor`,
`wsl_monitor` and `volume_mixer`) stay as they are: they are development
tracing, they are genuinely noisy, and a release build compiles them out. What
moves is every call reporting a real failure — `registry.rs`'s module-start
error (already moved), `window_snap`'s per-hotkey registration failures,
`capture`'s save errors, `settings`'s migration failure.

## 2. `lock_or_recover` in `module-api`

```rust
pub fn lock_or_recover<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
```

Replaces the 25 `.lock().unwrap()` call sites outside test code, and absorbs
the `lock_stats` helper added to `wsl_monitor` with the WSL fix:

| Crate | Sites |
| --- | --- |
| `display_control` | 6 |
| `sys_monitor` | 6 |
| `volume_mixer` | 6 |
| `clipboard` | 3 |
| `capture` | 2 |
| `hotkeys` | 2 |

Twenty-three of these guard a plain cached snapshot — a `MixerSnapshot`, a
`VecDeque<SystemStats>`, a `Vec<MonitorInfo>`, an `Option<PathBuf>`, a
`ClipboardHistory` — with no invariant spanning more than a single assignment.
A panic cannot leave one half-updated, so recovering the value yields at worst
a stale reading, where the alternative yields a permanently unusable app.

**The two in `hotkeys` are not snapshots, and were read individually rather
than assumed.** Both still convert, for stronger reasons than the rest:

- `hotkeys/src/win32.rs:56` guards `SHARED: OnceLock<Mutex<Weak<Inner>>>`, the
  process-wide manager slot. A `Weak` has no invalid state — it either upgrades
  or it does not — so there is nothing a panic could corrupt. Poisoning it,
  by contrast, makes `HotkeyManager::shared()` fail forever, which silently
  kills `window_snap`, `capture` and `switcher` together until restart.
- `hotkeys/src/win32.rs:133` guards an `Option<JoinHandle>` inside
  `impl Drop for Inner`. A panic in a drop that runs during unwinding aborts
  the process outright, so `.unwrap()` here is the most dangerous of the
  twenty-five. It guards a single `take()`.

So all twenty-five convert; these two simply carry different reasoning in
their comments than the snapshot cases do.

## 3. Settings: every module owns its own shape

The eight hardcoded `bool`s in `ModuleToggles` are not the real problem. The
real problem is that `hidden_volume_apps` — a `volume_mixer` concept — lives in
`core`'s global `Settings` struct, because there is nowhere else for it to
live. That is the reason adding any module setting means editing several files
in `core`.

Each module crate gains its own `Settings` type, and `core` composes them,
since `core` is already the one place allowed to depend on every module crate:

```rust
pub struct Settings {
    pub modules: ModuleToggles,               // still just on/off
    pub hotkeys: HotkeyBindings,              // see section 4
    pub clipboard: clipboard::Settings,       // capacity
    pub volume_mixer: volume_mixer::Settings, // hidden_volume_apps moves here
    pub capture: capture::Settings,           // output dir
    pub sys_monitor: sys_monitor::Settings,   // poll interval
    pub wsl_monitor: wsl_monitor::Settings,   // poll interval
    pub tray_readouts: Vec<String>,           // core's own; stays
}
```

**The `Module` trait does not change.** `core::build_registry()` already
constructs every module and already knows all of them, so it becomes
`build_registry(&settings)` and each module's constructor takes its own
settings struct. Settings changed at runtime reach a module through
`registry.get_as::<T>()` — the same downcast path `core/src/main.rs` already
uses to read clipboard history and audio sessions for its panels. No new trait
method, no `toml::Value` in the contract crate, no dynamic typing.

`ModuleToggles` keeps its named fields (they are what makes `config.toml`
readable) but its `Default`, `get` and `set` arms come from one declarative
macro over a single module list, instead of four hand-maintained copies that
must be kept in sync.

### Config compatibility

`hidden_volume_apps` moving from the top level into `[volume_mixer]` would,
under `#[serde(default)]`, silently reset an existing install's hidden-app
list. `settings::load` therefore gets a migration step in the same spirit as
the existing `vorssaint-win` one: parse into a permissive intermediate that
also accepts the old top-level key, fold any value found into the new section,
and write the migrated file back on first save. A test pins this: a
`config.toml` in the old shape must round-trip to the new shape with the list
intact.

## 4. Hotkeys become bindings rather than constants

Every hotkey today is `Modifiers::ctrl_alt_win()` plus a hardcoded virtual-key,
in `window_snap`, `capture` and `switcher`. There is no way to rebind one, and
no way to see from the UI what the bindings are.

`mullion-hotkeys` gains a serializable `Binding { modifiers, key }` with
`FromStr` and `Display` over the obvious text form — `"Ctrl+Alt+Win+Left"` —
plus a virtual-key name table covering letters, digits, arrows and F-keys.
`Modifiers` is already plain data with no `windows-rs` types in its public API,
so it serializes as-is.

`HotkeyBindings` in settings maps an action id to a binding string:

| Action id | Default |
| --- | --- |
| `window_snap.left` / `.right` / `.up` / `.down` | `Ctrl+Alt+Win+Left` … |
| `capture.screen` | `Ctrl+Alt+Win+C` |
| `switcher.next` | `Ctrl+Alt+Win+Tab` |

Defaults reproduce today's bindings exactly, so an existing install sees no
behavioural change. Only overridden actions are stored, so a fresh
`config.toml` stays short and a default can be changed later without
rewriting everyone's file. Modules read their binding from the settings they
are constructed with instead of calling `Modifiers::ctrl_alt_win()` directly.

Two failure modes, handled differently:

- **An override that does not parse** (a typo) logs and falls back to that
  action's default chord. A typo should cost the user their customisation,
  not the feature — leaving the action silently unbound would be a worse
  outcome than ignoring the bad line.
- **A binding that parses but cannot be registered**, because another app
  already holds that chord, logs and leaves that one action unbound. This is
  the existing behaviour in `window_snap::register_all`, which already
  collects per-hotkey failures and keeps going; it is preserved as-is.

The Settings window displays each action and its current binding, read-only.

**Out of scope: click-to-record rebinding.** Capturing a chord correctly needs
a low-level keyboard hook and careful handling of modifier-only presses — a
day of fiddly Win32 work to replace an edit to `config.toml` that gets done
roughly twice. Text in the config file is the right cut here. Revisit only if
rebinding turns out to be frequent.

## 5. README correction

Two rows in the module table describe things that do not exist:

- *Clipboard History — "Recent clips and snippets."* There is no snippet store
  in `modules/clipboard`.
- *Screen Capture — "Region and window capture."* `modules/capture/src/win32.rs`
  has only `capture_primary_monitor`.

Both stay in the table, marked as planned rather than shipped, since both are
on the near roadmap — clipboard snippets are the very next slice.

## Out of scope

No module gains a user-visible feature in this slice. Specifically deferred to
their own slices: clipboard persistence and snippets, region and window
capture, extra snap zones, the switcher grid, per-process CPU/RAM, per-app
audio device routing. Non-NVIDIA GPU support and a click-to-record hotkey UI
are deferred indefinitely, pending an actual need.

## Testing

Every part of this is testable from WSL without a desktop session, which is the
point of the existing `cfg(windows)` split.

- `format_utc` and the log-path derivation already have unit tests. The log's
  IO half splits into `log_line` (formatting) and `append_line` (writing to a
  given path) so both get real tests — append-creates-parents, and
  rotate-past-the-size-cap — against a temp directory. Installing the panic
  hook itself is not unit-tested: the hook is process-global and its
  destination is the real config directory, so a test would either race every
  other test in the binary or write to the user's own log. The end-to-end path
  is covered by the manual smoke test instead (a deliberately malformed
  hotkey override must produce a log line).
- `lock_or_recover` gets a test that deliberately poisons a mutex on a child
  thread and asserts the value is still readable afterwards.
- `Binding`'s `FromStr`/`Display` get a round-trip test over the full key
  table, plus rejection cases for garbage input.
- The settings migration gets the old-shape-to-new-shape round-trip test
  described above, and the existing `ModuleToggles` default tests
  (`wsl_monitor` and `display_control` must stay off) must keep passing
  through the macro rewrite.
- Gates: `cargo clippy --workspace --target x86_64-pc-windows-gnu
  --all-targets` clean, and `cargo test --workspace --target
  x86_64-pc-windows-gnu` green.

## Risks

**This is a wide, shallow diff.** The lock sweep and the settings split touch
every module crate. Each individual change is mechanical, but the blast radius
is the whole workspace, so it should land as one reviewed unit and not be
interleaved with feature work.

**The settings split is the only part that can lose user data**, via the
`hidden_volume_apps` move. The migration test above is the guard; it should be
written before the move, not after.
