//! The listener thread: a message-only window on `WM_CLIPBOARDUPDATE` that
//! reads each copy, skips private ones, and records text or an image. All
//! clipboard reading, decoding, PNG encoding and disk writes happen here,
//! never on the UI thread.

use crate::history::{is_private, is_spreadsheet_copy, ClipboardHistory, Entry, EntryKind, PRIVACY_FORMATS, SPREADSHEET_FORMATS};
use crate::image_codec::{dib_to_rgba, pixel_hash, png_to_rgba, rgba_to_dib, rgba_to_png};
use crate::store::Store;
use crate::Shared;
use mullion_module_api::{lock_or_recover, ModuleError};
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, CloseClipboard, EmptyClipboard, GetClipboardData,
    GetClipboardSequenceNumber, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, RemoveClipboardFormatListener, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::{CF_DIB, CF_DIBV5, CF_UNICODETEXT};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    PostThreadMessageW, RegisterClassW, TranslateMessage, HWND_MESSAGE, MSG, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_APP, WM_CLIPBOARDUPDATE, WNDCLASSW,
};

/// Posted from `stop()` on another thread: unwind the loop and exit.
const WM_MULLION_SHUTDOWN: u32 = WM_APP + 1;
/// Posted from `clear()`: empty the history and delete its files here, so
/// no image write on this thread can interleave with the deletion.
const WM_MULLION_CLEAR: u32 = WM_APP + 2;
/// Posted from `remove()`, with the entry id in WPARAM: drop that entry
/// and its files here, for the same reason as Clear.
const WM_MULLION_REMOVE: u32 = WM_APP + 3;

struct Listener {
    shared: Arc<Mutex<Shared>>,
    store: Arc<Store>,
}

thread_local! {
    static LISTENER: RefCell<Option<Listener>> = const { RefCell::new(None) };
}

pub struct ListenerHandle {
    thread_id: u32,
    join: Option<JoinHandle<()>>,
}

impl ListenerHandle {
    pub fn stop(mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_MULLION_SHUTDOWN, WPARAM(0), LPARAM(0));
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }

    pub fn clear(&self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_MULLION_CLEAR, WPARAM(0), LPARAM(0));
        }
    }

    pub fn remove(&self, id: u64) {
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_MULLION_REMOVE, WPARAM(id as usize), LPARAM(0));
        }
    }
}

/// Spawns the listener thread. It loads the saved history before it
/// reports ready, so the first panel build already shows it.
pub fn spawn(shared: Arc<Mutex<Shared>>, store: Arc<Store>, capacity: usize) -> Result<ListenerHandle, ModuleError> {
    let (ready_tx, ready_rx) = mpsc::channel::<Result<u32, String>>();
    let join = std::thread::spawn(move || unsafe { run(Listener { shared, store }, capacity, ready_tx) });
    match ready_rx.recv() {
        Ok(Ok(thread_id)) => Ok(ListenerHandle { thread_id, join: Some(join) }),
        Ok(Err(reason)) => Err(ModuleError(reason)),
        Err(_) => Err(ModuleError("clipboard listener thread exited before starting".into())),
    }
}

unsafe fn run(listener: Listener, capacity: usize, ready_tx: mpsc::Sender<Result<u32, String>>) {
    let loaded = listener.store.load();
    lock_or_recover(&listener.shared).history = ClipboardHistory::from_entries(capacity, loaded);
    LISTENER.with(|cell| *cell.borrow_mut() = Some(listener));

    let class_name: Vec<u16> = "MullionClipboardListener\0".encode_utf16().collect();
    let hinstance = match GetModuleHandleW(PCWSTR::null()) {
        Ok(module) => module.into(),
        Err(e) => {
            let _ = ready_tx.send(Err(format!("GetModuleHandleW failed: {e}")));
            return;
        }
    };
    let window_class = WNDCLASSW {
        lpfnWndProc: Some(wndproc),
        hInstance: hinstance,
        lpszClassName: PCWSTR(class_name.as_ptr()),
        ..Default::default()
    };
    RegisterClassW(&window_class);

    let hwnd = match CreateWindowExW(
        WINDOW_EX_STYLE(0),
        PCWSTR(class_name.as_ptr()),
        PCWSTR::null(),
        WINDOW_STYLE(0),
        0,
        0,
        0,
        0,
        Some(HWND_MESSAGE),
        None,
        Some(hinstance),
        None,
    ) {
        Ok(hwnd) => hwnd,
        Err(e) => {
            let _ = ready_tx.send(Err(format!("CreateWindowExW failed: {e}")));
            return;
        }
    };

    if let Err(e) = AddClipboardFormatListener(hwnd) {
        let _ = ready_tx.send(Err(format!("AddClipboardFormatListener failed: {e}")));
        let _ = DestroyWindow(hwnd);
        return;
    }

    let _ = ready_tx.send(Ok(GetCurrentThreadId()));

    let mut msg = MSG::default();
    loop {
        let has_message = GetMessageW(&mut msg, None, 0, 0);
        if !has_message.as_bool() || msg.message == WM_MULLION_SHUTDOWN {
            break;
        }
        if msg.message == WM_MULLION_CLEAR {
            with_listener(clear_everything);
            continue;
        }
        if msg.message == WM_MULLION_REMOVE {
            let id = msg.wParam.0 as u64;
            with_listener(|listener| remove_one(listener, id));
            continue;
        }
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }

    let _ = RemoveClipboardFormatListener(hwnd);
    let _ = DestroyWindow(hwnd);
    LISTENER.with(|cell| *cell.borrow_mut() = None);
}

fn with_listener(f: impl FnOnce(&Listener)) {
    LISTENER.with(|cell| {
        if let Some(listener) = cell.borrow().as_ref() {
            f(listener);
        }
    });
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_CLIPBOARDUPDATE {
        with_listener(record);
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn now() -> Duration {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default()
}

enum Copied {
    Text(String),
    Image(image::RgbaImage),
}

/// One clipboard change: our own copy-back promotes its entry; anything
/// else is read and, unless private, recorded.
fn record(listener: &Listener) {
    let seq = unsafe { GetClipboardSequenceNumber() };
    {
        let mut shared = lock_or_recover(&listener.shared);
        if let Some((pending_seq, id)) = shared.pending.take() {
            if pending_seq == seq {
                shared.history.promote(id, now().as_secs());
                drop(shared);
                persist(listener, &[]);
                return;
            }
        }
    }
    let Some(copied) = (unsafe { read_clipboard() }) else { return };
    let time = now();
    let id = lock_or_recover(&listener.shared).history.next_id(time.as_millis() as u64);
    let kind = match copied {
        Copied::Text(text) => EntryKind::Text(text),
        Copied::Image(image) => {
            let Ok(png_bytes) = listener.store.write_image(id, &image) else { return };
            let (width, height) = image.dimensions();
            EntryKind::Image { hash: pixel_hash(&image), width, height, png_bytes }
        }
    };
    let gone = lock_or_recover(&listener.shared).history.push(Entry { id, copied_at: time.as_secs(), kind });
    persist(listener, &gone);
}

/// Saves the index from a snapshot taken under the lock, so the UI never
/// waits on the disk, then deletes the files of entries that left.
fn persist(listener: &Listener, gone: &[u64]) {
    let snapshot = lock_or_recover(&listener.shared).history.entries().clone();
    let _ = listener.store.save(&snapshot);
    listener.store.delete_images(gone);
}

fn remove_one(listener: &Listener, id: u64) {
    let removed = {
        let mut shared = lock_or_recover(&listener.shared);
        if shared.pending.is_some_and(|(_, pending)| pending == id) {
            shared.pending = None;
        }
        shared.history.remove(id)
    };
    if let Some(entry) = removed {
        let gone: &[u64] = if matches!(entry.kind, EntryKind::Image { .. }) { &[id] } else { &[] };
        persist(listener, gone);
    }
}

fn clear_everything(listener: &Listener) {
    {
        let mut shared = lock_or_recover(&listener.shared);
        shared.history.clear();
        shared.pending = None;
    }
    persist(listener, &[]);
    listener.store.delete_all_files();
}

fn registered(name: &str) -> u32 {
    unsafe { RegisterClipboardFormatW(&HSTRING::from(name)) }
}

/// Retries for up to 100 ms: another app (or our own copy-back) may have
/// the clipboard open for a moment.
unsafe fn open_clipboard() -> Result<(), ModuleError> {
    let mut last = None;
    for _ in 0..5 {
        match OpenClipboard(None) {
            Ok(()) => return Ok(()),
            Err(e) => last = Some(e),
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Err(ModuleError(format!("OpenClipboard failed: {}", last.map(|e| e.to_string()).unwrap_or_default())))
}

/// The bytes of `format`, if the open clipboard has it.
unsafe fn clipboard_bytes(format: u32) -> Option<Vec<u8>> {
    let handle = HGLOBAL(GetClipboardData(format).ok()?.0);
    let ptr = GlobalLock(handle) as *const u8;
    if ptr.is_null() {
        return None;
    }
    let bytes = std::slice::from_raw_parts(ptr, GlobalSize(handle)).to_vec();
    let _ = GlobalUnlock(handle);
    Some(bytes)
}

unsafe fn read_clipboard() -> Option<Copied> {
    open_clipboard().ok()?;
    let copied = read_open_clipboard();
    let _ = CloseClipboard();
    copied
}

unsafe fn read_open_clipboard() -> Option<Copied> {
    let present: Vec<(&str, Option<u32>)> = PRIVACY_FORMATS
        .iter()
        .filter(|name| IsClipboardFormatAvailable(registered(name)).is_ok())
        .map(|&name| {
            let value = (name == "CanIncludeInClipboardHistory")
                .then(|| clipboard_bytes(registered(name)))
                .flatten()
                .and_then(|b| Some(u32::from_le_bytes(b.get(..4)?.try_into().ok()?)));
            (name, value)
        })
        .collect();
    if is_private(&present) {
        return None;
    }

    // Spreadsheet cells come with a picture of themselves; the text is the
    // data, so it wins. Anything else with an image is an image.
    let cells: Vec<&str> = SPREADSHEET_FORMATS
        .iter()
        .copied()
        .filter(|name| IsClipboardFormatAvailable(registered(name)).is_ok())
        .collect();
    let text_wins = is_spreadsheet_copy(&cells) && IsClipboardFormatAvailable(CF_UNICODETEXT.0 as u32).is_ok();

    let image = if text_wins {
        None
    } else {
        clipboard_bytes(registered("PNG"))
            .and_then(|png| png_to_rgba(&png))
            .or_else(|| clipboard_bytes(CF_DIBV5.0 as u32).and_then(|dib| dib_to_rgba(&dib)))
            .or_else(|| clipboard_bytes(CF_DIB.0 as u32).and_then(|dib| dib_to_rgba(&dib)))
    };
    if let Some(image) = image {
        return Some(Copied::Image(image));
    }

    let wide = clipboard_bytes(CF_UNICODETEXT.0 as u32)?;
    let units: Vec<u16> = wide.as_chunks::<2>().0.iter().map(|&c| u16::from_le_bytes(c)).collect();
    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    Some(Copied::Text(String::from_utf16_lossy(&units[..end])))
}

/// Empties the clipboard and puts `items` (format, bytes) on it.
unsafe fn put_on_clipboard(items: &[(u32, &[u8])]) -> Result<(), ModuleError> {
    open_clipboard()?;
    let result = (|| {
        EmptyClipboard().map_err(|e| ModuleError(format!("EmptyClipboard failed: {e}")))?;
        for &(format, bytes) in items {
            let hglobal = GlobalAlloc(GMEM_MOVEABLE, bytes.len())
                .map_err(|e| ModuleError(format!("GlobalAlloc failed: {e}")))?;
            let ptr = GlobalLock(hglobal) as *mut u8;
            if ptr.is_null() {
                let _ = GlobalFree(Some(hglobal));
                return Err(ModuleError("GlobalLock returned null".to_string()));
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
            let _ = GlobalUnlock(hglobal);
            if let Err(e) = SetClipboardData(format, Some(HANDLE(hglobal.0))) {
                let _ = GlobalFree(Some(hglobal));
                return Err(ModuleError(format!("SetClipboardData failed: {e}")));
            }
        }
        Ok(())
    })();
    let _ = CloseClipboard();
    result
}

fn text_bytes(text: &str) -> Vec<u8> {
    text.encode_utf16().chain(std::iter::once(0)).flat_map(u16::to_le_bytes).collect()
}

/// Puts an image on the clipboard as `CF_DIB` and `PNG`, so terminals,
/// browsers and Office all take it. The listener records it as a copy.
pub fn set_image(image: &image::RgbaImage) -> Result<(), ModuleError> {
    let (dib, png) = (rgba_to_dib(image), rgba_to_png(image));
    unsafe { put_on_clipboard(&[(CF_DIB.0 as u32, &dib), (registered("PNG"), &png)]) }
}

/// Copies history entry `id` back. Holding the lock across the set means
/// the listener sees `pending` by the time it handles our own update, and
/// promotes the entry instead of recording it again.
fn copy_back(shared: &Mutex<Shared>, id: u64, items: &[(u32, &[u8])]) -> Result<(), ModuleError> {
    let mut guard = lock_or_recover(shared);
    unsafe { put_on_clipboard(items)? };
    guard.pending = Some((unsafe { GetClipboardSequenceNumber() }, id));
    Ok(())
}

pub fn copy_text_back(shared: &Mutex<Shared>, id: u64, text: &str) -> Result<(), ModuleError> {
    copy_back(shared, id, &[(CF_UNICODETEXT.0 as u32, &text_bytes(text))])
}

/// Reads and decodes `png` on a thread of its own, then copies it back;
/// a large image never holds up the caller.
pub fn copy_image_back(shared: Arc<Mutex<Shared>>, id: u64, png: PathBuf) {
    std::thread::spawn(move || {
        let Ok(bytes) = std::fs::read(&png) else { return };
        let Some(image) = png_to_rgba(&bytes) else { return };
        let dib = rgba_to_dib(&image);
        let _ = copy_back(&shared, id, &[(CF_DIB.0 as u32, &dib), (registered("PNG"), &bytes)]);
    });
}
