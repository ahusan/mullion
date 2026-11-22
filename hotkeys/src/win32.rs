use mullion_module_api::lock_or_recover;
use crate::types::Modifiers;
use std::collections::HashMap;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock, Weak};
use std::thread::JoinHandle;
use mullion_module_api::ModuleError;

use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
    MOD_SHIFT, MOD_WIN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, PeekMessageW, PostThreadMessageW, TranslateMessage, MSG,
    PM_NOREMOVE, WM_APP, WM_HOTKEY,
};

/// Wakes the worker's message loop to drain `command_rx` (a new Register/
/// Unregister request is waiting).
const WM_WAKE: u32 = WM_APP + 1;
/// Tells the worker to unregister everything and exit.
const WM_SHUTDOWN: u32 = WM_APP + 2;

type Callback = Box<dyn Fn() + Send>;

enum Command {
    Register {
        id: i32,
        modifiers: Modifiers,
        vkey: u32,
        callback: Callback,
        reply: mpsc::Sender<Result<(), ModuleError>>,
    },
    Unregister {
        id: i32,
        reply: mpsc::Sender<Result<(), ModuleError>>,
    },
}

/// One shared worker thread + `RegisterHotKey`/`UnregisterHotKey` calls for
/// the whole process, since Win32 hotkeys are registered per-thread.
/// Refcounted via `Arc` (see `shared_inner`) so it starts on first use by any
/// module and stops once every module holding a registration has shut down.
pub struct Inner {
    thread_id: u32,
    command_tx: mpsc::Sender<Command>,
    next_id: AtomicI32,
    join: Mutex<Option<JoinHandle<()>>>,
}

static SHARED: OnceLock<Mutex<Weak<Inner>>> = OnceLock::new();

pub fn shared_inner() -> Result<Arc<Inner>, ModuleError> {
    let slot = SHARED.get_or_init(|| Mutex::new(Weak::new()));
    // Recovering rather than unwrapping: this guards a `Weak`, which has no
    // invalid state a panic could leave behind, and poisoning it would make
    // `HotkeyManager::shared()` fail forever - silently killing window_snap,
    // capture and switcher together until the app restarts.
    let mut guard = lock_or_recover(slot);
    if let Some(inner) = guard.upgrade() {
        return Ok(inner);
    }
    let inner = Arc::new(Inner::start()?);
    *guard = Arc::downgrade(&inner);
    Ok(inner)
}

impl Inner {
    fn start() -> Result<Self, ModuleError> {
        let (command_tx, command_rx) = mpsc::channel::<Command>();
        let (ready_tx, ready_rx) = mpsc::channel::<u32>();
        let join = std::thread::spawn(move || unsafe { run(command_rx, ready_tx) });
        let thread_id = ready_rx
            .recv()
            .map_err(|_| ModuleError("hotkey worker thread exited before starting".to_string()))?;
        Ok(Self {
            thread_id,
            command_tx,
            next_id: AtomicI32::new(1),
            join: Mutex::new(Some(join)),
        })
    }

    pub fn register(
        &self,
        modifiers: Modifiers,
        vkey: u32,
        callback: Callback,
    ) -> Result<i32, ModuleError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (reply_tx, reply_rx) = mpsc::channel();
        self.command_tx
            .send(Command::Register {
                id,
                modifiers,
                vkey,
                callback,
                reply: reply_tx,
            })
            .map_err(|_| ModuleError("hotkey worker thread is gone".to_string()))?;
        self.wake();
        reply_rx
            .recv()
            .map_err(|_| ModuleError("hotkey worker thread is gone".to_string()))??;
        Ok(id)
    }

    pub fn unregister(&self, id: i32) {
        let (reply_tx, reply_rx) = mpsc::channel();
        if self
            .command_tx
            .send(Command::Unregister {
                id,
                reply: reply_tx,
            })
            .is_err()
        {
            return;
        }
        self.wake();
        let _ = reply_rx.recv();
    }

    fn wake(&self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_WAKE, WPARAM(0), LPARAM(0));
        }
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_SHUTDOWN, WPARAM(0), LPARAM(0));
        }
        // A panic inside a drop that runs while unwinding aborts the whole
        // process, so this is the most dangerous `.unwrap()` of the set. It
        // guards a single `Option<JoinHandle>` take.
        if let Some(join) = lock_or_recover(&self.join).take() {
            let _ = join.join();
        }
    }
}

unsafe fn run(command_rx: mpsc::Receiver<Command>, ready_tx: mpsc::Sender<u32>) {
    let mut callbacks: HashMap<i32, Callback> = HashMap::new();
    let mut msg = MSG::default();

    // A thread's message queue is created lazily on its first GetMessage/
    // PeekMessage call. wake() below relies on PostThreadMessageW, which
    // silently fails if the queue doesn't exist yet - so force queue
    // creation with a no-op peek *before* announcing readiness, or a
    // register() racing ahead of thread startup can post into the void and
    // hang forever waiting for a reply that's never sent.
    let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
    let _ = ready_tx.send(GetCurrentThreadId());

    loop {
        let got_message = GetMessageW(&mut msg, None, 0, 0);
        if !got_message.as_bool() {
            break;
        }

        match msg.message {
            WM_HOTKEY => {
                let id = msg.wParam.0 as i32;
                if let Some(callback) = callbacks.get(&id) {
                    callback();
                }
            }
            WM_WAKE => {
                while let Ok(command) = command_rx.try_recv() {
                    match command {
                        Command::Register {
                            id,
                            modifiers,
                            vkey,
                            callback,
                            reply,
                        } => {
                            let result =
                                RegisterHotKey(None, id, to_win32_modifiers(modifiers), vkey)
                                    .map_err(|e| {
                                        ModuleError(format!("RegisterHotKey failed: {e}"))
                                    });
                            if result.is_ok() {
                                callbacks.insert(id, callback);
                            }
                            let _ = reply.send(result);
                        }
                        Command::Unregister { id, reply } => {
                            callbacks.remove(&id);
                            let result = UnregisterHotKey(None, id)
                                .map_err(|e| ModuleError(format!("UnregisterHotKey failed: {e}")));
                            let _ = reply.send(result);
                        }
                    }
                }
            }
            WM_SHUTDOWN => break,
            _ => {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    for id in callbacks.keys() {
        let _ = UnregisterHotKey(None, *id);
    }
}

fn to_win32_modifiers(modifiers: Modifiers) -> HOT_KEY_MODIFIERS {
    let mut bits = MOD_NOREPEAT.0;
    if modifiers.alt {
        bits |= MOD_ALT.0;
    }
    if modifiers.ctrl {
        bits |= MOD_CONTROL.0;
    }
    if modifiers.shift {
        bits |= MOD_SHIFT.0;
    }
    if modifiers.win {
        bits |= MOD_WIN.0;
    }
    HOT_KEY_MODIFIERS(bits)
}
