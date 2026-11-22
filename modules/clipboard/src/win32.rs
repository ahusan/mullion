use mullion_module_api::lock_or_recover;
use crate::history::ClipboardHistory;
use std::cell::RefCell;
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;

use mullion_module_api::ModuleError;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard,
    RemoveClipboardFormatListener, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    PostThreadMessageW, RegisterClassW, TranslateMessage, HWND_MESSAGE, MSG, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_APP, WM_CLIPBOARDUPDATE, WNDCLASSW,
};

/// Custom message telling the listener's own message loop to unwind and let
/// the thread exit, posted from `shutdown()` on a different thread.
const WM_MULLION_SHUTDOWN: u32 = WM_APP + 1;

thread_local! {
    static HISTORY: RefCell<Option<Arc<Mutex<ClipboardHistory>>>> = const { RefCell::new(None) };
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
}

/// Spawns the dedicated thread that owns the message-only window and the
/// `WM_CLIPBOARDUPDATE` hook. Blocks until the window is up and listening (or
/// creation failed), so a caller never observes a half-started module.
pub fn spawn(history: Arc<Mutex<ClipboardHistory>>) -> Result<ListenerHandle, ModuleError> {
    let (ready_tx, ready_rx) = mpsc::channel::<Result<u32, String>>();
    let join = std::thread::spawn(move || unsafe { run(history, ready_tx) });
    match ready_rx.recv() {
        Ok(Ok(thread_id)) => Ok(ListenerHandle {
            thread_id,
            join: Some(join),
        }),
        Ok(Err(reason)) => Err(ModuleError(reason)),
        Err(_) => Err(ModuleError(
            "clipboard listener thread exited before starting".into(),
        )),
    }
}

unsafe fn run(history: Arc<Mutex<ClipboardHistory>>, ready_tx: mpsc::Sender<Result<u32, String>>) {
    HISTORY.with(|cell| *cell.borrow_mut() = Some(history));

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
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }

    let _ = RemoveClipboardFormatListener(hwnd);
    let _ = DestroyWindow(hwnd);
    HISTORY.with(|cell| *cell.borrow_mut() = None);
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_CLIPBOARDUPDATE {
        if let Some(text) = read_clipboard_text() {
            #[cfg(debug_assertions)]
            eprintln!("clipboard: captured {} chars", text.chars().count());
            HISTORY.with(|cell| {
                if let Some(history) = cell.borrow().as_ref() {
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default();
                    let mut history = lock_or_recover(history);
                    let id = history.next_id(now.as_millis() as u64);
                    history.push(crate::Entry {
                        id,
                        copied_at: now.as_secs(),
                        kind: crate::EntryKind::Text(text),
                    });
                }
            });
        }
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

/// Writes `text` to the system clipboard (for "click a history entry to
/// copy it back"). This will trigger our own WM_CLIPBOARDUPDATE listener
/// like any other clipboard change - harmless here, since re-pushing the
/// same text either no-ops (immediate-repeat dedup) or promotes it back to
/// the front of history, which is the right behavior for "used again".
pub fn set_clipboard_text(text: &str) -> Result<(), ModuleError> {
    unsafe {
        OpenClipboard(None).map_err(|e| ModuleError(format!("OpenClipboard failed: {e}")))?;
        let result = set_clipboard_text_inner(text);
        let _ = CloseClipboard();
        result
    }
}

unsafe fn set_clipboard_text_inner(text: &str) -> Result<(), ModuleError> {
    EmptyClipboard().map_err(|e| ModuleError(format!("EmptyClipboard failed: {e}")))?;

    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = std::mem::size_of_val(wide.as_slice());
    let hglobal = GlobalAlloc(GMEM_MOVEABLE, byte_len)
        .map_err(|e| ModuleError(format!("GlobalAlloc failed: {e}")))?;

    let ptr = GlobalLock(hglobal) as *mut u16;
    if ptr.is_null() {
        let _ = GlobalFree(Some(hglobal));
        return Err(ModuleError("GlobalLock returned null".to_string()));
    }
    std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
    let _ = GlobalUnlock(hglobal);

    if let Err(e) = SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(hglobal.0))) {
        let _ = GlobalFree(Some(hglobal));
        return Err(ModuleError(format!("SetClipboardData failed: {e}")));
    }
    Ok(())
}

unsafe fn read_clipboard_text() -> Option<String> {
    OpenClipboard(None).ok()?;
    let text = (|| {
        let handle = GetClipboardData(CF_UNICODETEXT.0 as u32).ok()?;
        let ptr = GlobalLock(HGLOBAL(handle.0)) as *const u16;
        if ptr.is_null() {
            return None;
        }
        let mut len = 0usize;
        while *ptr.add(len) != 0 {
            len += 1;
        }
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
        let _ = GlobalUnlock(HGLOBAL(handle.0));
        Some(text)
    })();
    let _ = CloseClipboard();
    text
}
