# System Monitor Split Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Split the panel's single "SYS" tab into three tabs — **SYS**,
**NET**, **DSK** — each with sparkline history for what `sys_monitor`
already measures (CPU/GPU/RAM percent, network and disk throughput), a
heuristic memory-pressure badge, and session totals for network/disk.

**Architecture:** `sys_monitor` grows a bounded rolling-history buffer and
a session-totals accumulator (neither exists today — it only ever kept the
latest sample). A new pure Rust module in `core` builds Slint `Path`
command strings from that history for sparklines, since Slint's compiler
rejects `for`-loops as children of `Path` (confirmed against the compiler
source — there is no way to generate dynamic `MoveTo`/`LineTo` elements
from an array in-Slint). `main_window.slint` gains a small `Sparkline`
component wrapping `Path`, an 8-button tab bar, and three tab bodies fed
by an enlarged `SystemStatsRow`.

**Tech Stack:** Rust, Slint 1.17.1 (declarative UI) — no new dependencies.

**Spec:** `docs/superpowers/specs/2026-08-28-system-monitor-split-design.md`

## Global Constraints

- Target platform for Windows-integration and UI build/test commands:
  `x86_64-pc-windows-gnu`. Task 1's pure-logic tests run on the host
  target (no `--target` flag) — matching this codebase's established
  convention (`core/src/panel_position.rs`, `modules/window_snap/src/zones.rs`)
  of testing pure logic without needing Windows.
- No changes to any crate besides `modules/sys_monitor`, `core`, and `ui`.
- History capacity: **60 samples** (2 minutes at the poller's existing
  2-second interval).
- Memory pressure thresholds, on `ram_percent`: below 70.0 = Normal,
  70.0 through 90.0 inclusive = Caution, above 90.0 = Critical.
- Sparkline coordinate space: `viewbox-width: 100.0`, `viewbox-height:
  24.0` — used identically in every `sparkline_path(...)` call (Rust) and
  the `Sparkline` component's `viewbox-width`/`viewbox-height` (Slint).
  Rendered height: `24px`.
- New tab order and indices: `SYS`=0, `NET`=1, `DSK`=2, `VOL`=3, `CLIP`=4,
  `WSL`=5, `CAP`=6, `DISP`=7. **`DSK`, not `DISP`, is the new disk-monitor
  tab's label** — `DISP` is already the existing Displays
  (brightness/contrast) tab; reusing it for disk would collide.
- Sparkline stroke colors: CPU `#4a9eff`, GPU `#5ec8d8`, RAM `#a78bfa`,
  Net-down `#4a9eff`, Net-up `#6bcf7f`, Disk-read `#4a9eff`, Disk-write
  `#f2994a`.
- Memory pressure badge colors: Normal background `#1f3a24` / text
  `#6bcf7f`; Caution background `#3a3320` / text `#ffd166`; Critical
  background `#3a2020` / text `#ff6b6b`.
- Dark palette already established in `ui/src/main_window.slint` — reuse
  for anything not covered above: window/background `#161616`, card
  background `#202020`, primary text `#e0e0e0`, secondary text
  `#888888`/`#b0b0b0`.

---

## Task 1: Pure logic — history, session totals, memory pressure, sparkline paths

**Files:**
- Create: `modules/sys_monitor/src/history.rs`
- Modify: `modules/sys_monitor/src/lib.rs` (add `mod history;` and the
  re-export line, described in Task 2 — this task only creates the file
  and its tests; wiring it into `SysMonitor` happens in Task 2 so this
  task's diff is reviewable purely as "is this pure logic correct")
- Create: `core/src/sparkline.rs`
- Modify: `core/src/lib.rs` (add `pub mod sparkline;`)

**Interfaces:**
- Consumes: `sys_monitor::stats::{SystemStats, NetworkStats, DiskStats}`
  (already exist, unchanged).
- Produces (for Task 2): `history::HISTORY_CAPACITY: usize`,
  `history::push_capped(buf: &mut VecDeque<SystemStats>, cap: usize,
  sample: SystemStats)`, `history::SessionTotals { net_down_bytes: u64,
  net_up_bytes: u64, disk_read_bytes: u64, disk_write_bytes: u64 }`,
  `history::accumulate_session_totals(totals: SessionTotals, network:
  NetworkStats, disk: DiskStats, elapsed_secs: f64) -> SessionTotals`,
  `history::MemoryPressure` (enum: `Normal`, `Caution`, `Critical`, with
  `fn as_str(self) -> &'static str`), `history::memory_pressure(ram_percent:
  f32) -> MemoryPressure`.
- Produces (for Task 3): `sparkline::sparkline_path(values: &[f32],
  max_value: f32, viewbox_width: f32, viewbox_height: f32) -> String`,
  `sparkline::shared_max(a: &[f32], b: &[f32]) -> f32`.

- [ ] **Step 1: Write `modules/sys_monitor/src/history.rs` with its tests**

```rust
use crate::stats::{DiskStats, NetworkStats, SystemStats};
use std::collections::VecDeque;

/// How many past samples `SysMonitor` keeps for sparkline history - 60
/// samples at the poller's 2-second interval is 2 minutes, enough to show
/// a real trend without the buffer growing unbounded.
pub const HISTORY_CAPACITY: usize = 60;

/// Pushes `sample` onto the back of `buf`, evicting the oldest entry
/// first if `buf` is already at `cap` - a plain ring-buffer discipline,
/// oldest-first iteration order preserved.
pub fn push_capped(buf: &mut VecDeque<SystemStats>, cap: usize, sample: SystemStats) {
    if buf.len() >= cap {
        buf.pop_front();
    }
    buf.push_back(sample);
}

/// Bytes transferred/read/written since the module started, accumulated
/// tick by tick since none of the PDH counters this module reads are
/// cumulative - they're all `.../sec` rate counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SessionTotals {
    pub net_down_bytes: u64,
    pub net_up_bytes: u64,
    pub disk_read_bytes: u64,
    pub disk_write_bytes: u64,
}

/// Adds one tick's worth of transferred bytes (`rate * elapsed_secs`) to
/// `totals`. Integrating a rate sample over the poll interval like this
/// carries some error versus a true cumulative counter, which is an
/// accepted tradeoff here - none of the underlying PDH counters expose a
/// true running total, only instantaneous rates.
pub fn accumulate_session_totals(
    totals: SessionTotals,
    network: NetworkStats,
    disk: DiskStats,
    elapsed_secs: f64,
) -> SessionTotals {
    SessionTotals {
        net_down_bytes: totals.net_down_bytes
            + (network.down_bytes_per_sec * elapsed_secs) as u64,
        net_up_bytes: totals.net_up_bytes + (network.up_bytes_per_sec * elapsed_secs) as u64,
        disk_read_bytes: totals.disk_read_bytes
            + (disk.read_bytes_per_sec * elapsed_secs) as u64,
        disk_write_bytes: totals.disk_write_bytes
            + (disk.write_bytes_per_sec * elapsed_secs) as u64,
    }
}

/// A coarse read on memory pressure, since Windows has no single API
/// exposing a pressure level the way macOS does - this is a plain
/// threshold on `ram_percent` (already computed by `read_ram`), not a
/// real OS-reported signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryPressure {
    Normal,
    Caution,
    Critical,
}

impl MemoryPressure {
    pub fn as_str(self) -> &'static str {
        match self {
            MemoryPressure::Normal => "Normal",
            MemoryPressure::Caution => "Caution",
            MemoryPressure::Critical => "Critical",
        }
    }
}

pub fn memory_pressure(ram_percent: f32) -> MemoryPressure {
    if ram_percent > 90.0 {
        MemoryPressure::Critical
    } else if ram_percent >= 70.0 {
        MemoryPressure::Caution
    } else {
        MemoryPressure::Normal
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(cpu_percent: f32) -> SystemStats {
        SystemStats {
            cpu_percent,
            ..Default::default()
        }
    }

    #[test]
    fn keeps_every_sample_under_capacity() {
        let mut buf = VecDeque::new();
        push_capped(&mut buf, 3, sample(1.0));
        push_capped(&mut buf, 3, sample(2.0));
        assert_eq!(
            buf.iter().map(|s| s.cpu_percent).collect::<Vec<_>>(),
            vec![1.0, 2.0]
        );
    }

    #[test]
    fn evicts_the_oldest_sample_once_over_capacity() {
        let mut buf = VecDeque::new();
        push_capped(&mut buf, 2, sample(1.0));
        push_capped(&mut buf, 2, sample(2.0));
        push_capped(&mut buf, 2, sample(3.0));
        assert_eq!(
            buf.iter().map(|s| s.cpu_percent).collect::<Vec<_>>(),
            vec![2.0, 3.0]
        );
    }

    #[test]
    fn accumulates_bytes_across_multiple_ticks() {
        let network = NetworkStats {
            down_bytes_per_sec: 1000.0,
            up_bytes_per_sec: 500.0,
        };
        let disk = DiskStats {
            used_bytes: 0,
            total_bytes: 0,
            read_bytes_per_sec: 2000.0,
            write_bytes_per_sec: 100.0,
        };
        let totals = accumulate_session_totals(SessionTotals::default(), network, disk, 2.0);
        let totals = accumulate_session_totals(totals, network, disk, 2.0);
        assert_eq!(totals.net_down_bytes, 4000);
        assert_eq!(totals.net_up_bytes, 2000);
        assert_eq!(totals.disk_read_bytes, 8000);
        assert_eq!(totals.disk_write_bytes, 400);
    }

    #[test]
    fn memory_pressure_is_normal_below_seventy_percent() {
        assert_eq!(memory_pressure(69.9), MemoryPressure::Normal);
    }

    #[test]
    fn memory_pressure_is_caution_at_the_seventy_percent_boundary() {
        assert_eq!(memory_pressure(70.0), MemoryPressure::Caution);
    }

    #[test]
    fn memory_pressure_is_caution_at_ninety_percent() {
        assert_eq!(memory_pressure(90.0), MemoryPressure::Caution);
    }

    #[test]
    fn memory_pressure_is_critical_above_ninety_percent() {
        assert_eq!(memory_pressure(90.1), MemoryPressure::Critical);
    }
}
```

Add `mod history;` as the first line of `modules/sys_monitor/src/lib.rs`
(above the existing `mod stats;`) — do not wire `SysMonitor` to use it
yet; that's Task 2. This line alone is enough for `history`'s own tests
to compile and run.

- [ ] **Step 2: Run `modules/sys_monitor`'s tests and confirm the new ones pass**

Run: `cargo test -p sys_monitor`
Expected: the 5 new tests in `history::tests` pass, plus the pre-existing
`clamps_out_of_range_percentages` test. This runs on the host target
(no `--target` flag) since `history.rs` has no Windows dependency.

- [ ] **Step 3: Write `core/src/sparkline.rs` with its tests**

```rust
/// Builds an SVG path-commands string for a Slint `Path` element from a
/// series of values, plotted oldest-first left-to-right and normalized
/// against `max_value` into a `viewbox_width` x `viewbox_height`
/// coordinate space with (0, 0) at the top-left (higher value -> smaller
/// y, i.e. higher on screen). Slint's compiler rejects `for`-loops as
/// children of `Path` (no dynamic MoveTo/LineTo generation), so the path
/// has to be built as a single command string here instead of in the
/// .slint file.
///
/// Returns an empty string for fewer than 2 values - a single point
/// can't draw a line, and an empty `commands` renders nothing.
pub fn sparkline_path(
    values: &[f32],
    max_value: f32,
    viewbox_width: f32,
    viewbox_height: f32,
) -> String {
    if values.len() < 2 {
        return String::new();
    }
    // A max_value of 0 (e.g. no network/disk activity yet) would divide
    // by zero; floor it so a flat-zero history still draws a flat line
    // at the bottom rather than NaN coordinates.
    let max_value = if max_value > 0.0 { max_value } else { 1.0 };
    let step = viewbox_width / (values.len() - 1) as f32;

    let mut commands = String::new();
    for (i, &value) in values.iter().enumerate() {
        let x = i as f32 * step;
        let fraction = (value / max_value).clamp(0.0, 1.0);
        let y = viewbox_height - fraction * viewbox_height;
        let command = if i == 0 { "M" } else { "L" };
        commands.push_str(&format!("{command} {x:.2} {y:.2} "));
    }
    commands
}

/// The larger peak across two related series (e.g. network down/up, or
/// disk read/write) sharing one sparkline scale, floored at 1.0 so a
/// flat-zero pair still gets a usable (non-zero) `max_value`.
pub fn shared_max(a: &[f32], b: &[f32]) -> f32 {
    a.iter().chain(b.iter()).copied().fold(1.0f32, f32::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn returns_empty_string_for_fewer_than_two_values() {
        assert_eq!(sparkline_path(&[], 100.0, 100.0, 24.0), "");
        assert_eq!(sparkline_path(&[50.0], 100.0, 100.0, 24.0), "");
    }

    #[test]
    fn plots_two_points_at_the_expected_coordinates() {
        // 0% and 100% of a 100-max range, over a 100x24 viewbox: the
        // first point sits at the bottom-left (y = viewbox_height), the
        // second at the top-right (y = 0).
        let path = sparkline_path(&[0.0, 100.0], 100.0, 100.0, 24.0);
        assert_eq!(path, "M 0.00 24.00 L 100.00 0.00 ");
    }

    #[test]
    fn clamps_a_value_above_max_to_the_top_of_the_viewbox() {
        let path = sparkline_path(&[0.0, 200.0], 100.0, 100.0, 24.0);
        assert_eq!(path, "M 0.00 24.00 L 100.00 0.00 ");
    }

    #[test]
    fn treats_a_non_positive_max_value_as_one() {
        // max_value <= 0 would otherwise divide by zero; flooring it to
        // 1.0 keeps the fraction/clamp math well-defined.
        let path = sparkline_path(&[0.5, 1.0], 0.0, 100.0, 24.0);
        assert_eq!(path, "M 0.00 12.00 L 100.00 0.00 ");
    }

    #[test]
    fn shared_max_picks_the_larger_peak_across_both_series() {
        assert_eq!(shared_max(&[1.0, 5.0], &[2.0, 3.0]), 5.0);
        assert_eq!(shared_max(&[2.0, 3.0], &[1.0, 5.0]), 5.0);
    }

    #[test]
    fn shared_max_floors_at_one_when_both_series_are_zero() {
        assert_eq!(shared_max(&[0.0, 0.0], &[0.0, 0.0]), 1.0);
    }
}
```

Add `pub mod sparkline;` to `core/src/lib.rs`, above the existing
`pub mod panel_position;` line (or below — position doesn't matter,
alphabetical or not; this codebase's `lib.rs` doesn't currently sort
these).

- [ ] **Step 4: Run `core`'s tests and confirm the new ones pass**

Run: `cargo test -p vorssaint-core sparkline`
Expected: the 6 new tests in `sparkline::tests` pass. Host target, no
Windows dependency.

- [ ] **Step 5: Commit**

```bash
git add modules/sys_monitor/src/history.rs modules/sys_monitor/src/lib.rs \
        core/src/sparkline.rs core/src/lib.rs
git commit -m "Add pure history/session-totals/pressure/sparkline logic"
```

---

## Task 2: Wire history and session totals into `SysMonitor` and the poller

**Files:**
- Modify: `modules/sys_monitor/src/lib.rs`
- Modify: `modules/sys_monitor/src/poller.rs`

**Interfaces:**
- Consumes: `history::{HISTORY_CAPACITY, push_capped, SessionTotals,
  accumulate_session_totals}` from Task 1 (all in the same crate, via
  `crate::history::...`).
- Produces (for Task 3): `SysMonitor::history(&self) -> Vec<SystemStats>`
  (oldest-first), `SysMonitor::session_totals(&self) -> SessionTotals`.
  `SysMonitor::current(&self) -> Option<SystemStats>` keeps its existing
  signature and behavior.

This is Windows-only integration work (the poller thread does real PDH/
NVML/syscall work) — manual-verification only, same rationale as the
panel-shell plan's Windows-integration tasks: build success plus a
non-crashing launch are what's checkable in this environment; the actual
sampling behavior needs a real Windows run to observe.

- [ ] **Step 1: Replace `SysMonitor`'s state in `modules/sys_monitor/src/lib.rs`**

Replace this block:

```rust
pub use stats::{DiskStats, GpuStats, NetworkStats, SystemStats};

use std::sync::{Arc, Mutex};
use vorssaint_module_api::{Module, ModuleError};

pub struct SysMonitor {
    stats: Arc<Mutex<Option<SystemStats>>>,
    #[cfg(windows)]
    poller: Option<poller::PollerHandle>,
    #[cfg(not(windows))]
    running: bool,
}

impl Default for SysMonitor {
    fn default() -> Self {
        Self {
            stats: Arc::new(Mutex::new(None)),
            #[cfg(windows)]
            poller: None,
            #[cfg(not(windows))]
            running: false,
        }
    }
}

impl SysMonitor {
    /// Latest CPU/RAM/GPU snapshot, for a future tray display. `None` until
    /// the module has been running long enough for its first sample.
    pub fn current(&self) -> Option<SystemStats> {
        *self.stats.lock().unwrap()
    }
}
```

with:

```rust
pub use history::{memory_pressure, MemoryPressure, SessionTotals};
pub use stats::{DiskStats, GpuStats, NetworkStats, SystemStats};

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use vorssaint_module_api::{Module, ModuleError};

/// Everything the poller thread updates each tick, behind one lock so a
/// reader always sees `current`/`history`/`totals` from the same tick
/// rather than three independently-updated pieces of state.
#[derive(Default)]
struct MonitorState {
    current: Option<SystemStats>,
    history: VecDeque<SystemStats>,
    totals: SessionTotals,
}

pub struct SysMonitor {
    state: Arc<Mutex<MonitorState>>,
    #[cfg(windows)]
    poller: Option<poller::PollerHandle>,
    #[cfg(not(windows))]
    running: bool,
}

impl Default for SysMonitor {
    fn default() -> Self {
        Self {
            state: Arc::new(Mutex::new(MonitorState::default())),
            #[cfg(windows)]
            poller: None,
            #[cfg(not(windows))]
            running: false,
        }
    }
}

impl SysMonitor {
    /// Latest CPU/RAM/GPU snapshot, for a future tray display. `None` until
    /// the module has been running long enough for its first sample.
    pub fn current(&self) -> Option<SystemStats> {
        self.state.lock().unwrap().current
    }

    /// Up to `history::HISTORY_CAPACITY` past samples, oldest-first, for
    /// sparkline history. Empty until the module has enough ticks behind
    /// it to have pushed anything.
    pub fn history(&self) -> Vec<SystemStats> {
        self.state.lock().unwrap().history.iter().copied().collect()
    }

    /// Bytes transferred/read/written since the module started.
    pub fn session_totals(&self) -> SessionTotals {
        self.state.lock().unwrap().totals
    }
}
```

Then update the two `#[cfg(windows)]` methods further down in the same
file that reference the old `stats`/`poller` fields:

- `init()`'s windows branch: change `self.poller = Some(poller::spawn(self.stats.clone())?);`
  to `self.poller = Some(poller::spawn(self.state.clone())?);`
- `shutdown()`'s windows branch: change `*self.stats.lock().unwrap() = None;`
  to `*self.state.lock().unwrap() = MonitorState::default();`

(`MonitorState` is a private struct at the crate root; `poller.rs`, a
child module of this same crate, can reference it as `crate::MonitorState`
and access its private fields directly — Rust's privacy rules make a
private item visible to its defining module and all descendants, and
`poller` is a descendant of the crate root where `MonitorState` lives.)

- [ ] **Step 2: Update `modules/sys_monitor/src/poller.rs` to use the new state**

Add `use crate::history;` and `use crate::MonitorState;` to the existing
import block at the top of the file (alongside `use crate::gpu::GpuSource;`
etc.).

Change the `spawn` function's signature and body:

```rust
pub fn spawn(state: Arc<Mutex<MonitorState>>) -> Result<PollerHandle, ModuleError> {
    let (stop_tx, stop_rx) = mpsc::channel::<()>();
    let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
    let join = std::thread::spawn(move || unsafe { run(state, stop_rx, ready_tx) });

    match ready_rx.recv() {
        Ok(Ok(())) => Ok(PollerHandle {
            stop_tx,
            join: Some(join),
        }),
        Ok(Err(reason)) => Err(ModuleError(reason)),
        Err(_) => Err(ModuleError(
            "sys_monitor poller thread exited before starting".to_string(),
        )),
    }
}
```

(Only the parameter name/type changed from `stats: Arc<Mutex<Option<SystemStats>>>`
to `state: Arc<Mutex<MonitorState>>` — the body is otherwise identical.)

Change the `run` function's signature and its tick-handling body. Find:

```rust
unsafe fn run(
    stats: Arc<Mutex<Option<SystemStats>>>,
    stop_rx: mpsc::Receiver<()>,
    ready_tx: mpsc::Sender<Result<(), String>>,
) {
```

and the final block inside the `Err(RecvTimeoutError::Timeout) =>` arm:

```rust
                *stats.lock().unwrap() = Some(SystemStats {
                    cpu_percent,
                    ram_used_bytes,
                    ram_total_bytes,
                    ram_percent,
                    gpu,
                    network,
                    disk,
                });
```

Replace the signature's first parameter with `state: Arc<Mutex<MonitorState>>`,
and replace that final block with:

```rust
                let sample = SystemStats {
                    cpu_percent,
                    ram_used_bytes,
                    ram_total_bytes,
                    ram_percent,
                    gpu,
                    network,
                    disk,
                };

                let mut state = state.lock().unwrap();
                history::push_capped(&mut state.history, history::HISTORY_CAPACITY, sample);
                state.totals = history::accumulate_session_totals(
                    state.totals,
                    network,
                    disk,
                    POLL_INTERVAL.as_secs_f64(),
                );
                state.current = Some(sample);
```

(`network` and `disk` are still valid to read here after being copied
into `sample` — both `NetworkStats` and `DiskStats` are `Copy`.)

- [ ] **Step 3: Build for the Windows target**

Run: `cargo build --target x86_64-pc-windows-gnu`
Expected: builds with no errors or warnings.

- [ ] **Step 4: Run the full test suite**

Run: `cargo test --workspace --lib`
Expected: all tests still pass, including Task 1's new tests and every
pre-existing test in this workspace — no test touches `poller.rs`
directly (it's Windows-only glue with no existing coverage, per this
crate's established convention), so this step confirms nothing else
broke.

- [ ] **Step 5: Manual smoke test**

Per `PROJECT_PLAN.md`'s dev-environment notes: copy the built `.exe` to
a real NTFS path and launch it synchronously in the foreground.

```bash
cp target/x86_64-pc-windows-gnu/debug/vorssaint-win.exe \
   "/mnt/c/Users/<you>/AppData/Local/vorssaint-win-dev/vorssaint-win.exe"
timeout 180 "/mnt/c/Users/<you>/AppData/Local/vorssaint-win-dev/vorssaint-win.exe" > /tmp/vorssaint-log 2>&1
```

Confirm: the app runs without crashing for the duration, and (if
`#[cfg(debug_assertions)]` logging is visible, e.g. by running a debug
build directly rather than backgrounding it) the existing per-tick
`eprintln!` in `poller.rs` keeps printing on schedule — this task doesn't
change that logging, so its continued presence is a quick sanity check
that the poller loop is still ticking normally after the refactor.

- [ ] **Step 6: Commit**

```bash
git add modules/sys_monitor/src/lib.rs modules/sys_monitor/src/poller.rs
git commit -m "Track rolling history and session totals in SysMonitor"
```

---

## Task 3: Extend `SystemStatsRow` and rewrite the sys_monitor half of `refresh_dashboard`

**Files:**
- Modify: `ui/src/main_window.slint` (only the `SystemStatsRow` struct
  declaration — no tab bar or tab body changes; those are Task 4)
- Modify: `core/src/main.rs`

**Interfaces:**
- Consumes: `SysMonitor::history()`/`session_totals()` from Task 2;
  `sparkline::{sparkline_path, shared_max}` and
  `sys_monitor::memory_pressure` from Task 1.
- Produces (for Task 4): every field on the enlarged `SystemStatsRow`,
  populated and ready to bind in `.slint` tab bodies. Task 4 does not
  touch `core/src/main.rs` at all — this task's Rust wiring is complete
  and self-contained.

Nothing in the UI reads these new fields yet (that's Task 4), so this
task's manual verification is build success and a non-crashing launch —
matching Task 2's tier. There is no way to visually confirm data that
nothing displays yet; that comes with Task 4.

- [ ] **Step 1: Replace the `SystemStatsRow` struct in `ui/src/main_window.slint`**

Replace:

```slint
export struct SystemStatsRow {
    cpu_percent: float,
    ram_used_gb: float,
    ram_total_gb: float,
    gpu_available: bool,
    gpu_percent: float,
    gpu_temp_c: float,
    net_down_kbps: float,
    net_up_kbps: float,
    disk_used_gb: float,
    disk_total_gb: float,
    disk_read_mbps: float,
    disk_write_mbps: float,
}
```

with:

```slint
export struct SystemStatsRow {
    cpu_percent: float,
    cpu_history_path: string,
    ram_used_gb: float,
    ram_total_gb: float,
    ram_percent: float,
    ram_pressure: string,
    ram_history_path: string,
    gpu_available: bool,
    gpu_percent: float,
    gpu_temp_c: float,
    gpu_history_path: string,
    net_down_kbps: float,
    net_up_kbps: float,
    net_down_total_mb: float,
    net_up_total_mb: float,
    net_down_history_path: string,
    net_up_history_path: string,
    disk_used_gb: float,
    disk_total_gb: float,
    disk_read_mbps: float,
    disk_write_mbps: float,
    disk_read_total_mb: float,
    disk_write_total_mb: float,
    disk_read_history_path: string,
    disk_write_history_path: string,
}
```

(`*_history_path` fields hold a precomputed SVG path-commands string from
`sparkline::sparkline_path` — see Task 1's comment on why this is built
in Rust rather than in Slint. `ram_pressure` holds one of the exact
strings `"Normal"`, `"Caution"`, `"Critical"` from
`MemoryPressure::as_str()`.)

- [ ] **Step 2: Add the `sparkline` import to `core/src/main.rs`**

Add `use vorssaint_core::sparkline;` to the existing import block near
the top of the file (alongside `use vorssaint_core::registry::ModuleRegistry;`
and `use vorssaint_core::settings::{self, Settings};`).

- [ ] **Step 3: Replace the sys_monitor block in `refresh_dashboard`**

Replace:

```rust
    if let Some(monitor) = registry.get_as::<sys_monitor::SysMonitor>("sys_monitor") {
        if registry.is_running("sys_monitor") {
            if let Some(stats) = monitor.current() {
                window.set_system_stats(SystemStatsRow {
                    cpu_percent: stats.cpu_percent,
                    ram_used_gb: (stats.ram_used_bytes as f64 / GIB) as f32,
                    ram_total_gb: (stats.ram_total_bytes as f64 / GIB) as f32,
                    gpu_available: stats.gpu.available,
                    gpu_percent: stats.gpu.percent,
                    gpu_temp_c: stats.gpu.temp_c,
                    net_down_kbps: (stats.network.down_bytes_per_sec / KIB) as f32,
                    net_up_kbps: (stats.network.up_bytes_per_sec / KIB) as f32,
                    disk_used_gb: (stats.disk.used_bytes as f64 / GIB) as f32,
                    disk_total_gb: (stats.disk.total_bytes as f64 / GIB) as f32,
                    disk_read_mbps: (stats.disk.read_bytes_per_sec / MIB) as f32,
                    disk_write_mbps: (stats.disk.write_bytes_per_sec / MIB) as f32,
                });
            }
        }
    }
```

with:

```rust
    if let Some(monitor) = registry.get_as::<sys_monitor::SysMonitor>("sys_monitor") {
        if registry.is_running("sys_monitor") {
            if let Some(stats) = monitor.current() {
                let history = monitor.history();
                let totals = monitor.session_totals();

                let cpu_values: Vec<f32> = history.iter().map(|s| s.cpu_percent).collect();
                let gpu_values: Vec<f32> = history.iter().map(|s| s.gpu.percent).collect();
                let ram_values: Vec<f32> = history.iter().map(|s| s.ram_percent).collect();
                let net_down_values: Vec<f32> = history
                    .iter()
                    .map(|s| s.network.down_bytes_per_sec as f32)
                    .collect();
                let net_up_values: Vec<f32> = history
                    .iter()
                    .map(|s| s.network.up_bytes_per_sec as f32)
                    .collect();
                let disk_read_values: Vec<f32> = history
                    .iter()
                    .map(|s| s.disk.read_bytes_per_sec as f32)
                    .collect();
                let disk_write_values: Vec<f32> = history
                    .iter()
                    .map(|s| s.disk.write_bytes_per_sec as f32)
                    .collect();

                let net_max = sparkline::shared_max(&net_down_values, &net_up_values);
                let disk_max = sparkline::shared_max(&disk_read_values, &disk_write_values);

                window.set_system_stats(SystemStatsRow {
                    cpu_percent: stats.cpu_percent,
                    cpu_history_path: sparkline::sparkline_path(&cpu_values, 100.0, 100.0, 24.0)
                        .into(),
                    ram_used_gb: (stats.ram_used_bytes as f64 / GIB) as f32,
                    ram_total_gb: (stats.ram_total_bytes as f64 / GIB) as f32,
                    ram_percent: stats.ram_percent,
                    ram_pressure: sys_monitor::memory_pressure(stats.ram_percent)
                        .as_str()
                        .into(),
                    ram_history_path: sparkline::sparkline_path(&ram_values, 100.0, 100.0, 24.0)
                        .into(),
                    gpu_available: stats.gpu.available,
                    gpu_percent: stats.gpu.percent,
                    gpu_temp_c: stats.gpu.temp_c,
                    gpu_history_path: sparkline::sparkline_path(&gpu_values, 100.0, 100.0, 24.0)
                        .into(),
                    net_down_kbps: (stats.network.down_bytes_per_sec / KIB) as f32,
                    net_up_kbps: (stats.network.up_bytes_per_sec / KIB) as f32,
                    net_down_total_mb: (totals.net_down_bytes as f64 / MIB) as f32,
                    net_up_total_mb: (totals.net_up_bytes as f64 / MIB) as f32,
                    net_down_history_path: sparkline::sparkline_path(
                        &net_down_values,
                        net_max,
                        100.0,
                        24.0,
                    )
                    .into(),
                    net_up_history_path: sparkline::sparkline_path(
                        &net_up_values,
                        net_max,
                        100.0,
                        24.0,
                    )
                    .into(),
                    disk_used_gb: (stats.disk.used_bytes as f64 / GIB) as f32,
                    disk_total_gb: (stats.disk.total_bytes as f64 / GIB) as f32,
                    disk_read_mbps: (stats.disk.read_bytes_per_sec / MIB) as f32,
                    disk_write_mbps: (stats.disk.write_bytes_per_sec / MIB) as f32,
                    disk_read_total_mb: (totals.disk_read_bytes as f64 / MIB) as f32,
                    disk_write_total_mb: (totals.disk_write_bytes as f64 / MIB) as f32,
                    disk_read_history_path: sparkline::sparkline_path(
                        &disk_read_values,
                        disk_max,
                        100.0,
                        24.0,
                    )
                    .into(),
                    disk_write_history_path: sparkline::sparkline_path(
                        &disk_write_values,
                        disk_max,
                        100.0,
                        24.0,
                    )
                    .into(),
                });
            }
        }
    }
```

- [ ] **Step 4: Build for the Windows target**

Run: `cargo build --target x86_64-pc-windows-gnu`
Expected: builds with no errors or warnings. If the Slint compiler
complains about `SystemStatsRow` field mismatches elsewhere, check
whether anything else in `main_window.slint` still constructs or reads
this struct with the old field set (it shouldn't — Task 4 is what adds
the `.slint` code that reads the new fields, and this task doesn't touch
any `.slint` code that reads `system_stats` at all).

- [ ] **Step 5: Run the full test suite**

Run: `cargo test --workspace --lib`
Expected: all tests still pass.

- [ ] **Step 6: Manual smoke test**

Same as Task 2 Step 5 — build, copy to an NTFS path, launch foreground,
confirm no crash. Nothing new is visible in the UI yet (Task 4 adds
that), so this is purely a "did the wiring compile and run" check.

- [ ] **Step 7: Commit**

```bash
git add ui/src/main_window.slint core/src/main.rs
git commit -m "Feed sparkline paths and session totals into SystemStatsRow"
```

---

## Task 4: Sparkline component, 8-tab bar, and SYS/NET/DSK tab bodies

**Files:**
- Modify: `ui/src/main_window.slint` (everything from the `Sparkline`
  component addition through the end of the tab bar and tab-body
  sections — full rewrite of that region, given how interconnected the
  tab indices are; the struct declarations above it and the header/footer
  below it are unchanged)

**Interfaces:**
- Consumes: every field on `SystemStatsRow` added in Task 3.
- Produces: nothing further downstream — this is the last task.

Manual-verification-only, same rationale as every UI task in the
panel-shell plan. Given that work's own experience — a real sizing bug
that only surfaced during actual interactive testing on Windows, not
from build success or code review — **an interactive pass on a real
Windows machine is required before this task is considered done, not
optional.**

- [ ] **Step 1: Add the `Sparkline` component**

In `ui/src/main_window.slint`, add this component alongside the existing
`EmptyHint`/`SectionTitle`/`TabButton` local components (order among
these four doesn't matter — place it after `TabButton`):

```slint
component Sparkline inherits Path {
    width: 100%;
    height: 24px;
    viewbox-width: 100;
    viewbox-height: 24;
    stroke-width: 1.5px;
    fill: transparent;
}
```

- [ ] **Step 2: Replace the tab-selection properties**

Replace:

```slint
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
```

with:

```slint
    property <int> current-tab: 0;
    property <int> effective-tab:
        (current-tab == 0 && show-sys-monitor) ? 0 :
        (current-tab == 1 && show-sys-monitor) ? 1 :
        (current-tab == 2 && show-sys-monitor) ? 2 :
        (current-tab == 3 && show-volume-mixer) ? 3 :
        (current-tab == 4 && show-clipboard) ? 4 :
        (current-tab == 5 && show-wsl-monitor) ? 5 :
        (current-tab == 6 && show-capture) ? 6 :
        (current-tab == 7 && show-display-control) ? 7 :
        show-sys-monitor ? 0 :
        show-volume-mixer ? 3 :
        show-clipboard ? 4 :
        show-wsl-monitor ? 5 :
        show-capture ? 6 :
        show-display-control ? 7 : -1;
```

(Tabs 0/1/2 — SYS/NET/DSK — are all gated on the same `show-sys-monitor`
flag, matching the single `sys_monitor` module toggle.)

- [ ] **Step 3: Replace the tab bar**

Replace:

```slint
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
```

with:

```slint
                if show-sys-monitor: TabButton {
                    label: "SYS";
                    active: effective-tab == 0;
                    clicked => { current-tab = 0; }
                }
                if show-sys-monitor: TabButton {
                    label: "NET";
                    active: effective-tab == 1;
                    clicked => { current-tab = 1; }
                }
                if show-sys-monitor: TabButton {
                    label: "DSK";
                    active: effective-tab == 2;
                    clicked => { current-tab = 2; }
                }
                if show-volume-mixer: TabButton {
                    label: "VOL";
                    active: effective-tab == 3;
                    clicked => { current-tab = 3; }
                }
                if show-clipboard: TabButton {
                    label: "CLIP";
                    active: effective-tab == 4;
                    clicked => { current-tab = 4; }
                }
                if show-wsl-monitor: TabButton {
                    label: "WSL";
                    active: effective-tab == 5;
                    clicked => { current-tab = 5; }
                }
                if show-capture: TabButton {
                    label: "CAP";
                    active: effective-tab == 6;
                    clicked => { current-tab = 6; }
                }
                if show-display-control: TabButton {
                    label: "DISP";
                    active: effective-tab == 7;
                    clicked => { current-tab = 7; }
                }
```

- [ ] **Step 4: Replace the SYS tab body and insert the NET/DSK tab bodies**

Replace:

```slint
                if effective-tab == 0: VerticalLayout {
                    spacing: 6px;
                    SectionTitle { text: "SYSTEM MONITOR"; }

                    Text {
                        text: "CPU  " + Math.round(system-stats.cpu-percent) + "%";
                        color: #e0e0e0;
                    }

                    Text {
                        text: "RAM  " + (Math.round(system-stats.ram-used-gb * 10) / 10) + " / " + (Math.round(system-stats.ram-total-gb * 10) / 10) + " GB";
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
                        text: "Disk  " + (Math.round(system-stats.disk-used-gb * 10) / 10) + " / " + (Math.round(system-stats.disk-total-gb * 10) / 10) + " GB";
                        color: #e0e0e0;
                    }

                    Text {
                        text: "  R " + (Math.round(system-stats.disk-read-mbps * 10) / 10) + " MB/s  W " + (Math.round(system-stats.disk-write-mbps * 10) / 10) + " MB/s";
                        font-size: 11px;
                        color: #b0b0b0;
                    }
                }
```

with:

```slint
                if effective-tab == 0: VerticalLayout {
                    spacing: 6px;
                    SectionTitle { text: "SYSTEM MONITOR"; }

                    Text {
                        text: "CPU  " + Math.round(system-stats.cpu-percent) + "%";
                        color: #e0e0e0;
                    }

                    if system-stats.cpu-history-path != "": Sparkline {
                        commands: system-stats.cpu-history-path;
                        stroke: #4a9eff;
                    }

                    Text {
                        text: system-stats.gpu-available ? "GPU  " + Math.round(system-stats.gpu-percent) + "%  " + Math.round(system-stats.gpu-temp-c) + "\u{b0}C" : "GPU  not available";
                        color: system-stats.gpu-available ? #e0e0e0 : #666666;
                    }

                    if system-stats.gpu-available && system-stats.gpu-history-path != "": Sparkline {
                        commands: system-stats.gpu-history-path;
                        stroke: #5ec8d8;
                    }

                    SectionTitle { text: "MEMORY"; }

                    HorizontalBox {
                        padding: 0px;

                        Text {
                            text: "RAM  " + (Math.round(system-stats.ram-used-gb * 10) / 10) + " / " + (Math.round(system-stats.ram-total-gb * 10) / 10) + " GB";
                            color: #e0e0e0;
                            horizontal-stretch: 1;
                        }

                        Rectangle {
                            background: system-stats.ram-pressure == "Critical" ? #3a2020 : system-stats.ram-pressure == "Caution" ? #3a3320 : #1f3a24;
                            border-radius: 8px;

                            HorizontalLayout {
                                padding: 6px;

                                Text {
                                    text: system-stats.ram-pressure;
                                    font-size: 10px;
                                    font-weight: 600;
                                    color: system-stats.ram-pressure == "Critical" ? #ff6b6b : system-stats.ram-pressure == "Caution" ? #ffd166 : #6bcf7f;
                                    vertical-alignment: center;
                                }
                            }
                        }
                    }

                    if system-stats.ram-history-path != "": Sparkline {
                        commands: system-stats.ram-history-path;
                        stroke: #a78bfa;
                    }
                }

                if effective-tab == 1: VerticalLayout {
                    spacing: 6px;
                    SectionTitle { text: "NETWORK"; }

                    Text {
                        text: "\u{2193} " + Math.round(system-stats.net-down-kbps) + " KB/s   \u{2191} " + Math.round(system-stats.net-up-kbps) + " KB/s";
                        color: #e0e0e0;
                    }

                    if system-stats.net-down-history-path != "" || system-stats.net-up-history-path != "": Rectangle {
                        height: 24px;

                        Sparkline {
                            commands: system-stats.net-down-history-path;
                            stroke: #4a9eff;
                        }

                        Sparkline {
                            commands: system-stats.net-up-history-path;
                            stroke: #6bcf7f;
                        }
                    }

                    Text {
                        text: "This session:  \u{2193} " + (Math.round(system-stats.net-down-total-mb * 10) / 10) + " MB   \u{2191} " + (Math.round(system-stats.net-up-total-mb * 10) / 10) + " MB";
                        font-size: 11px;
                        color: #888888;
                    }
                }

                if effective-tab == 2: VerticalLayout {
                    spacing: 6px;
                    SectionTitle { text: "DISK"; }

                    Text {
                        text: "Used  " + (Math.round(system-stats.disk-used-gb * 10) / 10) + " / " + (Math.round(system-stats.disk-total-gb * 10) / 10) + " GB";
                        color: #e0e0e0;
                    }

                    Text {
                        text: "R " + (Math.round(system-stats.disk-read-mbps * 10) / 10) + " MB/s   W " + (Math.round(system-stats.disk-write-mbps * 10) / 10) + " MB/s";
                        color: #e0e0e0;
                    }

                    if system-stats.disk-read-history-path != "" || system-stats.disk-write-history-path != "": Rectangle {
                        height: 24px;

                        Sparkline {
                            commands: system-stats.disk-read-history-path;
                            stroke: #4a9eff;
                        }

                        Sparkline {
                            commands: system-stats.disk-write-history-path;
                            stroke: #f2994a;
                        }
                    }

                    Text {
                        text: "This session:  R " + (Math.round(system-stats.disk-read-total-mb * 10) / 10) + " MB   W " + (Math.round(system-stats.disk-write-total-mb * 10) / 10) + " MB";
                        font-size: 11px;
                        color: #888888;
                    }
                }
```

The `Rectangle { height: 24px; Sparkline {...} Sparkline {...} }` pattern
for NET/DSK overlays both lines at the same position (a plain `Rectangle`
with no `*Layout` child doesn't arrange its children — they each render
at their own `width`/`height`, which `Sparkline` already fixes at
`100%`/`24px`, so both fill and overlap the same 24px-tall area) — this
needs visual confirmation during Step 7's interactive pass, since it's
the one piece of layout behavior in this task without a directly-verified
precedent elsewhere in this file.

- [ ] **Step 5: Renumber the remaining tab bodies**

The five tab bodies below the one just replaced keep their content
completely unchanged — only their `effective-tab == N` guard changes,
shifted by +2 each:

- `if effective-tab == 1: VerticalLayout { ... SectionTitle { text: "VOLUME MIXER"; } ... }`
  becomes `if effective-tab == 3: VerticalLayout { ... }` (same body).
- `if effective-tab == 2: VerticalLayout { ... SectionTitle { text: "CLIPBOARD HISTORY"; } ... }`
  becomes `if effective-tab == 4: VerticalLayout { ... }` (same body).
- `if effective-tab == 3: VerticalLayout { ... SectionTitle { text: "WSL MONITOR"; } ... }`
  becomes `if effective-tab == 5: VerticalLayout { ... }` (same body).
- `if effective-tab == 4: VerticalLayout { ... SectionTitle { text: "SCREEN CAPTURE"; } ... }`
  becomes `if effective-tab == 6: VerticalLayout { ... }` (same body).
- `if effective-tab == 5: VerticalLayout { ... SectionTitle { text: "DISPLAYS"; } ... }`
  becomes `if effective-tab == 7: VerticalLayout { ... }` (same body).

Change only the number after `effective-tab ==` on each of these five
`if` lines — every other line inside each block (the `SectionTitle`, the
`Text`/`Button`/`Slider`/`for` content) stays byte-for-byte identical to
what's in the file today.

- [ ] **Step 6: Build for the Windows target**

Run: `cargo build --target x86_64-pc-windows-gnu`
Expected: builds with no errors or warnings. A Slint compiler error
naming an unknown property almost always means a typo in one of the
`system-stats.*-path`/`*-total-mb`/`ram-pressure` bindings versus the
exact field names Task 3 added to `SystemStatsRow` — check those first.

- [ ] **Step 7: Manual smoke test — interactive pass required**

Build, copy to an NTFS path, and launch foreground as in prior tasks,
**and this time actually click through the app** (not just confirm it
launches without crashing):

- The tab bar shows 8 buttons — `SYS`, `NET`, `DSK`, `VOL`, `CLIP`,
  `WSL`, `CAP`, `DISP` — and all 8 fit within the panel without visibly
  overflowing or wrapping. (The panel is 460px wide as of the prior
  panel-shell work, wider than when this tab bar only had 6 buttons, so
  this is expected to fit comfortably — confirm rather than assume.)
- Clicking `SYS` shows CPU and GPU usage with a sparkline under each
  (the sparkline should start appearing once ~2 samples have landed,
  i.e. a few seconds after the panel first opens — an empty/blank
  sparkline area immediately on first open, before enough history
  exists, is expected, not a bug), plus a Memory section with a colored
  pressure badge (`Normal`/`Caution`/`Critical`) next to the RAM
  used/total text, and its own sparkline.
- Clicking `NET` shows down/up rate text, an overlaid two-line sparkline
  underneath (down and up should visually appear as two distinct-colored
  lines sharing the same small chart area, not stacked as two separate
  rows), and a "This session" totals line that grows over time.
- Clicking `DSK` shows the same pattern for disk read/write.
- If GPU is unavailable on this machine (no NVIDIA GPU), confirm the GPU
  row still shows "GPU not available" with no sparkline underneath it,
  matching today's existing gated behavior.
- If any of the above doesn't look right (tab bar overflow, sparklines
  not rendering, the NET/DSK overlay stacking instead of overlaying,
  colors clashing with the dark background), note it as a concern in the
  report rather than silently adjusting colors/sizes without recording
  what changed and why.

- [ ] **Step 8: Commit**

```bash
git add ui/src/main_window.slint
git commit -m "Add Sparkline component and split SYS into SYS/NET/DSK tabs"
```

---

## Self-Review Notes

- **Spec coverage:** rolling history + session totals data layer (Tasks
  1-2) — covered. Sparkline path generation, worked around Slint's
  `for`-in-`Path` restriction confirmed against the compiler source
  (Task 1) — covered. `SystemStatsRow` extension and Rust-side wiring
  (Task 3) — covered. Tab bar growing to 8 with `DSK` avoiding the
  `DISP` collision, SYS/NET/DSK tab bodies, memory pressure badge,
  overlaid dual-line sparklines for NET/DSK (Task 4) — covered.
  Non-goals from the spec (CPU temp, battery, per-app network, SMART,
  speed test, dual-line styling beyond NET/DSK, Settings/Module trait
  changes, panel-shell chrome changes) — untouched by any task, as
  intended.
- **Placeholder scan:** no TBD/TODO markers; every step has complete
  code, exact test cases with hand-verified expected values, or a
  concrete manual-verification checklist.
- **Type consistency:** `history::SessionTotals`'s four field names match
  between its Task 1 definition and Task 3's `totals.*_bytes` reads.
  `sparkline::sparkline_path`'s four-parameter signature matches between
  Task 1's definition and every call site added in Task 3. Every
  `SystemStatsRow` field name is spelled identically between Task 3's
  Rust struct-literal construction and Task 4's `.slint` bindings
  (cross-checked field by field while writing both tasks). The
  `MonitorState`/`history()`/`session_totals()` names introduced in
  Task 2 match what Task 3 calls on `SysMonitor`.
