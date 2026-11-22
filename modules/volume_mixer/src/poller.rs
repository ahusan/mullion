//! The background thread that owns every Core Audio interface.
//!
//! Core Audio calls are COM round-trips - individually only a few
//! milliseconds, but a slider drag emits `changed` continuously, and the
//! earlier design paid for a thread spawn, a `CoInitializeEx`, a device
//! enumeration and a full session scan on the *UI thread* for every one of
//! those events. That is what made the mixer feel like mud.
//!
//! This mirrors what `display_control` already does for DDC/CI: one
//! long-lived worker owns the hardware, reads are a cheap mutex read of a
//! cached snapshot, and writes are fire-and-forget commands posted to the
//! worker. The two refinements a volume slider specifically needs -
//! coalescing a drag's burst of writes, and letting a just-written value
//! outrank a stale read - live in `commands`.

use mullion_module_api::lock_or_recover;
use crate::com::Device;
use crate::commands::{coalesce, Command, EchoGuard, Target};
use crate::friendly_name::FriendlyNameCache;
use crate::model::MixerSnapshot;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use mullion_module_api::ModuleError;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

/// Only needs to be fast enough to notice changes made *outside* this app
/// (the system tray slider, a game's own volume control). Our own writes
/// update the cache immediately, so this is not the latency the user feels
/// when they move a slider here.
const POLL_INTERVAL: Duration = Duration::from_millis(400);

pub struct PollerHandle {
    command_tx: mpsc::Sender<Command>,
    join: Option<JoinHandle<()>>,
}

impl PollerHandle {
    /// Fire-and-forget on purpose: applied on the worker thread, which owns
    /// the COM interfaces and updates the shared cache itself. Making this
    /// synchronous is what the whole module is structured to avoid.
    pub fn send(&self, command: Command) {
        let _ = self.command_tx.send(command);
    }

    pub fn stop(mut self) {
        let _ = self.command_tx.send(Command::Stop);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

/// Spawns the worker and blocks until its first snapshot is in `state`, so a
/// caller never observes a half-started module (same contract as
/// `display_control::win32::spawn`).
pub fn spawn(state: Arc<Mutex<MixerSnapshot>>) -> Result<PollerHandle, ModuleError> {
    let (command_tx, command_rx) = mpsc::channel::<Command>();
    let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
    let join = std::thread::spawn(move || run(state, command_rx, ready_tx));

    match ready_rx.recv() {
        Ok(Ok(())) => Ok(PollerHandle {
            command_tx,
            join: Some(join),
        }),
        Ok(Err(reason)) => Err(ModuleError(reason)),
        Err(_) => Err(ModuleError(
            "volume_mixer poller thread exited before starting".to_string(),
        )),
    }
}

fn run(
    state: Arc<Mutex<MixerSnapshot>>,
    command_rx: mpsc::Receiver<Command>,
    ready_tx: mpsc::Sender<Result<(), String>>,
) {
    // This thread, and only this thread, is in a COM apartment for the
    // lifetime of the module - so nothing here has to reason about whatever
    // apartment state the UI thread's accessibility stack has established.
    if let Err(e) = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok() } {
        let _ = ready_tx.send(Err(format!("CoInitializeEx failed: {e}")));
        return;
    }

    let mut device = match unsafe { Device::open() } {
        Ok(device) => device,
        Err(e) => {
            let _ = ready_tx.send(Err(format!("no default audio endpoint: {e}")));
            unsafe { CoUninitialize() };
            return;
        }
    };

    let mut names = FriendlyNameCache::default();
    let mut echo = EchoGuard::default();

    match unsafe { device.snapshot(&mut names) } {
        Ok(snapshot) => *lock_or_recover(&state) = snapshot,
        Err(e) => {
            let _ = ready_tx.send(Err(format!("initial audio snapshot failed: {e}")));
            unsafe { CoUninitialize() };
            return;
        }
    }
    let _ = ready_tx.send(Ok(()));

    loop {
        let first = match command_rx.recv_timeout(POLL_INTERVAL) {
            Ok(command) => command,
            Err(RecvTimeoutError::Timeout) => {
                poll(&mut device, &mut names, &mut echo, &state);
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => break,
        };

        let mut batch = vec![first];
        while let Ok(next) = command_rx.try_recv() {
            batch.push(next);
        }
        if batch.contains(&Command::Stop) {
            break;
        }

        let now = Instant::now();
        for command in coalesce(batch) {
            let applied = match command {
                Command::SetVolume(target, level) => match target {
                    Target::Master => unsafe { device.set_master_volume(level) },
                    Target::Session(pid) => unsafe { device.set_session_volume(pid, level) },
                },
                Command::SetMuted(target, muted) => match target {
                    Target::Master => unsafe { device.set_master_muted(muted) },
                    Target::Session(pid) => unsafe { device.set_session_muted(pid, muted) },
                },
                Command::Stop => unreachable!("handled above"),
            };

            if let Err(_e) = applied {
                // A session that ended between the UI reading it and this
                // write is routine, not an error worth surfacing.
                #[cfg(debug_assertions)]
                eprintln!("volume_mixer: {command:?} failed: {_e}");
                continue;
            }
            echo.record(command, now);
        }

        // Reflect the write immediately rather than waiting for the next
        // poll, so the UI's very next refresh already agrees with what the
        // user just did.
        let mut current = lock_or_recover(&state);
        echo.apply(&mut current, now);
    }

    unsafe { CoUninitialize() };
}

fn poll(
    device: &mut Device,
    names: &mut FriendlyNameCache,
    echo: &mut EchoGuard,
    state: &Arc<Mutex<MixerSnapshot>>,
) {
    // Switching the default output leaves the old endpoint working, so
    // the snapshot below would keep reading (and the master slider keep
    // driving) the device the user just moved away from.
    if !unsafe { device.is_default() } {
        if let Ok(reopened) = unsafe { Device::open() } {
            *device = reopened;
        }
    }
    let fresh = match unsafe { device.snapshot(names) } {
        Ok(fresh) => fresh,
        Err(_) => {
            // The usual cause is the default output device changing or going
            // away underneath us; reopening picks up the new one. If that
            // fails too, keep serving the last good snapshot rather than
            // blanking the panel.
            if unsafe { device.is_stale() } {
                if let Ok(reopened) = unsafe { Device::open() } {
                    *device = reopened;
                }
            }
            return;
        }
    };

    let now = Instant::now();
    echo.prune(now);
    let mut current = lock_or_recover(state);
    *current = fresh;
    echo.apply(&mut current, now);
}

