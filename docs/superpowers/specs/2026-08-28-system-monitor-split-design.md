# System Monitor split: real System / Network / Disk tabs

## Goal

Replace the panel's single, monolithic "SYS" tab (today: a flat block of
CPU/RAM/GPU/Net/Disk text lines, no history) with three tabs — **SYS**,
**NET**, **DSK** — each showing sparkline history and richer per-metric
detail, closer to how the real Vorssaint macOS app splits these concerns.
This is the second sub-project of the panel-shell rebuild (see
`docs/superpowers/specs/2026-08-28-panel-shell-design.md`), which
explicitly deferred this split as its own follow-up.

## Background: what's measured today vs. what's new

Confirmed by reading `modules/sys_monitor` directly (not assumed):

- **Already measured, cheap, on a 2s poll interval:** CPU%, RAM used/total,
  GPU% + GPU temp (NVIDIA-only via NVML, `available: false` elsewhere),
  network down/up bytes/sec, disk (system drive only) used/total bytes and
  read/write bytes/sec. All via a single shared PDH query plus direct
  `GlobalMemoryStatusEx`/`GetDiskFreeSpaceExW` syscalls — no process
  forking, no COM.
- **Not measured anywhere in this codebase, and out of scope for this
  spec:** CPU temperature (would need WMI's thermal-zone API, unreliable
  across vendors), battery (nothing exists — `GetSystemPowerStatus` would
  be easy for charge%, but this may well be a desktop with no battery at
  all), per-process network usage ("top apps"), disk SMART data, an
  internet speed test. Real Vorssaint has all of these; each is its own
  chunk of new Windows-specific instrumentation, not just UI, and is left
  for a later pass.
- **No rolling history anywhere in this codebase.** `SysMonitor::current()`
  returns a single `Option<SystemStats>` that the poller thread overwrites
  every tick (`modules/sys_monitor/src/poller.rs`). Sparklines need
  genuinely new storage — there is no existing time-series precedent to
  reuse (`wsl_monitor`'s `Vec` is "one entry per distro right now," not a
  time series).

## Data layer changes (`modules/sys_monitor`)

- `SysMonitor` keeps a bounded rolling history instead of just the latest
  sample: a `VecDeque<SystemStats>` capped at **60 entries** (2 minutes at
  the current 2-second poll interval — enough for a sparkline to show a
  real trend without unbounded growth). Oldest sample evicted once the cap
  is reached, matching a standard ring-buffer discipline.
- `current()` stays as-is (returns the latest sample) for existing callers
  (the tray tooltip, and anything that only wants "now").
- New `pub fn history(&self) -> Vec<SystemStats>` returns the buffer,
  oldest-first, for sparkline consumption.
- The eviction/capping logic is pure (no Win32 calls) and gets real unit
  tests, colocated with `stats.rs`'s existing `clamp_percent` test —
  matching this codebase's established convention (`core/src/panel_position.rs`,
  `modules/window_snap/src/zones.rs`): pure calculation extracted and
  tested without needing Windows; OS-integration code (the poller thread
  itself) stays untested as it does today.
- **Session totals** (bytes transferred/read/written since the app
  started, shown in the NET and DSK tabs): the PDH counters here are
  rate-style (`bytes/sec`), not cumulative, so totals are integrated by
  the poller — each tick adds `rate * elapsed_seconds` to a running
  `u64` accumulator for net-down, net-up, disk-read, disk-write. This
  introduces small integration error (typical for this kind of
  estimate, and consistent with how other tools compute "session total"
  from a rate-sampling loop) — not a concern worth engineering around
  further for this feature's purpose.
- `SystemStats` (or a new struct alongside it) grows to carry running
  totals so `current()`/`history()` callers can read them without a
  separate API — exact shape decided at implementation time, but the
  totals must live in the same `Mutex`-protected state the poller thread
  already updates each tick, not a second independent lock.

## UI changes (`ui/src/main_window.slint`, `core/src/main.rs`)

### Tab bar

Grows from 6 tabs to 8: `SYS`, `NET`, `DSK`, `VOL`, `CLIP`, `WSL`, `CAP`,
`DISP`. **`DSK` (not `DISP`)** is deliberately chosen for the new disk-
monitor tab — `DISP` is already taken by the existing Displays
(brightness/contrast) tab, and reusing it would be a real, confusing
collision. All three new tabs (`SYS`/`NET`/`DSK`) stay gated behind the
single existing `sys_monitor` enable/disable toggle in Settings — one
module, three tabs, not three separate toggles, no change to the
Settings UI or the `Module` trait.

Growing the tab bar to 8 buttons in a 460px-wide panel (`TabButton`
components today auto-size to their label with no fixed width) is a real
layout risk that needs verifying once built — the design doesn't
pre-solve this with a specific font-size/padding number; whoever
implements it must build it, look at it, and adjust `TabButton`'s sizing
if it visibly overflows or wraps badly. This is exactly the kind of thing
this project's own interactive-testing pass (not a screenshot-only
review) needs to catch, per the precedent already set on the panel-shell
work.

### New `Sparkline` component

Slint has no chart primitive, so this is a small new local component
(alongside `EmptyHint`/`SectionTitle`/`TabButton` in `main_window.slint`),
built from a `Path` element:

```
in property <[float]> values;   // oldest-first
in property <color> line-color;
in property <float> max-value;  // values are normalized against this
```

Renders a simple line (no fill needed for this pass — real Vorssaint uses
filled/dual-line sparklines for some metrics, e.g. disk read+write on one
shared scale, but a single-line sparkline per metric is enough for this
iteration; a shared-scale dual-line sparkline, if wanted later, is a
follow-up, not blocking this spec). Height ~22-30px, matching the
proportions in the reference screenshots reviewed during the panel-shell
brainstorming. Handles the trivial edge cases: `values.length < 2` (draw
nothing, not a degenerate single-point line) and a `max-value` of 0 (avoid
a divide-by-zero in the normalization — clamp to a minimum of 1.0).

### SYS tab

- CPU row: existing usage text + a new sparkline below it, fed from
  `history()`'s `cpu_percent` values.
- GPU row: same pattern, still gated on `gpu-available` exactly as today
  (no sparkline or bar rendered at all when unavailable — unchanged
  behavior, just extended with a sparkline when available).
- Memory section (new): used/total (already shown today, kept), plus a
  pressure badge computed from RAM percent — **Normal** below 70%,
  **Caution** 70–90%, **Critical** above 90%. Windows has no native
  memory-pressure signal equivalent to macOS's; this is a plain threshold
  heuristic on `ram_percent` (already computed today), stated here
  explicitly so it isn't mistaken for a real OS-reported pressure level.
  Badge + a memory-percent sparkline, same visual treatment as CPU/GPU.
- No CPU-temperature cells, no battery section (out of scope, per
  Background above).

### NET tab

- Down/up rate columns (already shown today as one combined line — split
  into the same up/down layout real Vorssaint uses, still just text) plus
  a shared-scale sparkline underneath (down and up as two lines on one
  scale, matching the "peak of both" normalization approach the reference
  screenshots showed).
- Session totals row: bytes down/up since the app started, from the new
  poller-side accumulator.

### DSK tab

- Usage: used/total for the system drive (already shown today, kept as
  plain text — no bar widget added in this pass, since none of the other
  ported tiles have one either and adding one is pure polish, not part of
  this spec's scope).
- Activity: read/write rate columns (already shown today) plus a
  shared-scale sparkline (read+write on one scale, same normalization
  approach as NET).
- Session totals row: bytes read/written since the app started.

## Non-goals (explicitly out of scope for this spec)

- CPU temperature, battery (charge/health/cycles), per-process network
  breakdown ("top apps"), disk SMART data, per-volume disk selector,
  eject/protection actions, disk tools (open-in-Explorer/Storage
  Settings), and an internet speed test. All present in real Vorssaint;
  none measured anywhere in this codebase today; each is its own future
  sub-project.
- A dual-line/filled sparkline style beyond the single-line (or
  simple two-line-on-one-scale for NET/DSK) treatment described above.
- Any change to the Settings UI or the `Module` trait — the three new
  tabs share the existing single `sys_monitor` toggle.
- Any change to the panel shell itself (chrome, positioning, dismiss
  behavior) — that work is already done and verified interactively on a
  real Windows machine (see the panel-shell spec's own history).

## Testing

- Pure logic (ring-buffer eviction/capping, session-total accumulation
  math, the memory-pressure threshold function, `Sparkline`'s
  divide-by-zero guard if extracted as testable Rust rather than pure
  Slint) gets real unit tests, run via `cargo test -p sys_monitor` (host
  target, no Windows dependency needed) — matching this codebase's
  established convention.
- The poller thread's actual Win32/PDH sampling stays untested, as it
  does today — no test infrastructure exists for it and none is being
  added here.
- No automated UI test for the tab split or sparkline rendering — same
  manual-verification approach as the panel-shell work. Given that work's
  own experience (a real, user-visible sizing bug that only surfaced
  during actual interactive testing on Windows, not from build success or
  code review alone), an interactive pass on a real Windows machine is
  treated as a required step before considering this done, not an
  optional nice-to-have.
