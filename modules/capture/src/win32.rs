use mullion_module_api::lock_or_recover;
use crate::paths::capture_file_path;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};
use mullion_hotkeys::{Binding, HotkeyHandle, HotkeyManager};
use mullion_module_api::ModuleError;

use windows::core::Interface;
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::{HMODULE, POINT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTOPRIMARY};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};

/// How long to wait for the capture session's first frame before giving up.
const FRAME_TIMEOUT: Duration = Duration::from_secs(2);

pub struct CaptureHandle {
    output_dir: PathBuf,
    last_path: Arc<Mutex<Option<PathBuf>>>,
    // Never read directly - keeping it alive is what keeps the hotkey
    // registered. `None` when the chord was taken: the hotkey is lost, but
    // "Capture now" still works.
    #[allow(dead_code)]
    hotkey: Option<HotkeyHandle>,
}

impl CaptureHandle {
    /// Path of the most recent successful capture (hotkey- or UI-triggered),
    /// for the capture panel to show/link to. `None` until the first one.
    pub fn last_path(&self) -> Option<PathBuf> {
        lock_or_recover(&self.last_path).clone()
    }

    /// The capture panel's "Capture now" button - same fresh-thread pipeline
    /// the hotkey uses, just triggered directly instead of via a keypress.
    pub fn trigger(&self) {
        spawn_capture(self.output_dir.clone(), self.last_path.clone());
    }
}

/// Registers the capture hotkey. Each press (or `CaptureHandle::trigger()`)
/// spawns its own short-lived thread that does the whole WinRT/D3D11
/// capture pipeline and exits - mirroring volume_mixer's "fresh thread per
/// action" approach, since (like COM) WinRT activation is apartment/thread-
/// sensitive and a brand-new thread starts with no inherited state to
/// conflict with.
pub fn spawn(
    hotkeys: &HotkeyManager,
    output_dir: PathBuf,
    binding: Binding,
) -> Result<CaptureHandle, ModuleError> {
    let last_path = Arc::new(Mutex::new(None));
    let hotkey = {
        let output_dir = output_dir.clone();
        let last_path = last_path.clone();
        hotkeys
            .register(binding.modifiers, binding.vkey, move || {
                spawn_capture(output_dir.clone(), last_path.clone());
            })
            .map_err(|e| {
                mullion_module_api::diagnostics::log(&format!("capture: {binding} unbound: {}", e.0))
            })
            .ok()
    };
    Ok(CaptureHandle {
        output_dir,
        last_path,
        hotkey,
    })
}

fn spawn_capture(output_dir: PathBuf, last_path: Arc<Mutex<Option<PathBuf>>>) {
    std::thread::spawn(move || match capture_primary_monitor(&output_dir) {
        Ok(path) => *lock_or_recover(&last_path) = Some(path),
        Err(e) => mullion_module_api::diagnostics::log(&format!("capture: {e}")),
    });
}

fn capture_primary_monitor(output_dir: &Path) -> Result<PathBuf, ModuleError> {
    unsafe {
        RoInitialize(RO_INIT_MULTITHREADED)
            .map_err(|e| ModuleError(format!("RoInitialize failed: {e}")))?;
        let result = capture_primary_monitor_inner(output_dir);
        RoUninitialize();
        result
    }
}

unsafe fn capture_primary_monitor_inner(output_dir: &Path) -> Result<PathBuf, ModuleError> {
    let mut device: Option<ID3D11Device> = None;
    let mut context: Option<ID3D11DeviceContext> = None;
    D3D11CreateDevice(
        None,
        D3D_DRIVER_TYPE_HARDWARE,
        HMODULE::default(),
        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        None,
        D3D11_SDK_VERSION,
        Some(&mut device),
        None,
        Some(&mut context),
    )
    .map_err(|e| ModuleError(format!("D3D11CreateDevice failed: {e}")))?;
    let device =
        device.ok_or_else(|| ModuleError("D3D11CreateDevice returned no device".to_string()))?;
    let context =
        context.ok_or_else(|| ModuleError("D3D11CreateDevice returned no context".to_string()))?;

    let dxgi_device: IDXGIDevice = device
        .cast()
        .map_err(|e| ModuleError(format!("IDXGIDevice cast failed: {e}")))?;
    let inspectable = CreateDirect3D11DeviceFromDXGIDevice(&dxgi_device)
        .map_err(|e| ModuleError(format!("CreateDirect3D11DeviceFromDXGIDevice failed: {e}")))?;
    let d3d_device: IDirect3DDevice = inspectable
        .cast()
        .map_err(|e| ModuleError(format!("IDirect3DDevice cast failed: {e}")))?;

    let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
    let interop: IGraphicsCaptureItemInterop =
        windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
            .map_err(|e| ModuleError(format!("failed to get capture item factory: {e}")))?;
    let item: GraphicsCaptureItem = interop
        .CreateForMonitor(monitor)
        .map_err(|e| ModuleError(format!("CreateForMonitor failed: {e}")))?;
    let size = item
        .Size()
        .map_err(|e| ModuleError(format!("GraphicsCaptureItem::Size failed: {e}")))?;

    let frame_pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
        &d3d_device,
        DirectXPixelFormat::B8G8R8A8UIntNormalized,
        2,
        size,
    )
    .map_err(|e| ModuleError(format!("CreateFreeThreaded failed: {e}")))?;

    // FrameArrived (rather than polling TryGetNextFrame directly) is the
    // documented way to know a frame is genuinely ready - the ergonomic
    // wrapper's null-vs-error behavior for "nothing yet" isn't something to
    // rely on.
    let (frame_tx, frame_rx) = mpsc::channel::<()>();
    frame_pool
        .FrameArrived(&TypedEventHandler::new(move |_sender, _args| {
            let _ = frame_tx.send(());
            Ok(())
        }))
        .map_err(|e| ModuleError(format!("FrameArrived subscription failed: {e}")))?;

    let session = frame_pool
        .CreateCaptureSession(&item)
        .map_err(|e| ModuleError(format!("CreateCaptureSession failed: {e}")))?;
    session
        .StartCapture()
        .map_err(|e| ModuleError(format!("StartCapture failed: {e}")))?;

    frame_rx
        .recv_timeout(FRAME_TIMEOUT)
        .map_err(|_| ModuleError("timed out waiting for a captured frame".to_string()))?;

    let frame = frame_pool
        .TryGetNextFrame()
        .map_err(|e| ModuleError(format!("TryGetNextFrame failed: {e}")))?;
    let surface = frame
        .Surface()
        .map_err(|e| ModuleError(format!("Frame::Surface failed: {e}")))?;
    let access: IDirect3DDxgiInterfaceAccess = surface
        .cast()
        .map_err(|e| ModuleError(format!("IDirect3DDxgiInterfaceAccess cast failed: {e}")))?;
    let texture: ID3D11Texture2D = access
        .GetInterface()
        .map_err(|e| ModuleError(format!("GetInterface<ID3D11Texture2D> failed: {e}")))?;

    let mut desc = D3D11_TEXTURE2D_DESC::default();
    texture.GetDesc(&mut desc);

    let staging_desc = D3D11_TEXTURE2D_DESC {
        Width: desc.Width,
        Height: desc.Height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
    };
    let mut staging: Option<ID3D11Texture2D> = None;
    device
        .CreateTexture2D(&staging_desc, None, Some(&mut staging))
        .map_err(|e| ModuleError(format!("CreateTexture2D failed: {e}")))?;
    let staging =
        staging.ok_or_else(|| ModuleError("CreateTexture2D returned no texture".to_string()))?;

    context.CopyResource(&staging, &texture);

    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    context
        .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
        .map_err(|e| ModuleError(format!("Map failed: {e}")))?;
    let rgba = bgra_to_rgba(mapped, desc.Width as usize, desc.Height as usize);
    context.Unmap(&staging, 0);

    let _ = session.Close();
    let _ = frame.Close();
    let _ = frame_pool.Close();

    let image = image::RgbaImage::from_raw(desc.Width, desc.Height, rgba).ok_or_else(|| {
        ModuleError("captured pixel buffer had the wrong size for its dimensions".to_string())
    })?;
    std::fs::create_dir_all(output_dir)
        .map_err(|e| ModuleError(format!("failed to create {}: {e}", output_dir.display())))?;
    let path = capture_file_path(output_dir, SystemTime::now());
    image
        .save(&path)
        .map_err(|e| ModuleError(format!("failed to save {}: {e}", path.display())))?;
    // On the clipboard too, so it's one Ctrl+V away; the clipboard listener
    // records it in the history. A busy clipboard doesn't fail the capture.
    if let Err(e) = clipboard::set_image(&image) {
        eprintln!("capture: couldn't put the capture on the clipboard: {}", e.0);
    }

    #[cfg(debug_assertions)]
    eprintln!("capture: saved {}", path.display());

    Ok(path)
}

/// Copies a mapped BGRA staging texture into a tightly-packed RGBA buffer,
/// respecting `RowPitch` (the mapped buffer's row stride can be wider than
/// `width * 4` due to GPU alignment padding) and swapping the B/R channels.
unsafe fn bgra_to_rgba(mapped: D3D11_MAPPED_SUBRESOURCE, width: usize, height: usize) -> Vec<u8> {
    let row_pitch = mapped.RowPitch as usize;
    let src = mapped.pData as *const u8;
    let mut rgba = vec![0u8; width * height * 4];

    for y in 0..height {
        let src_row = std::slice::from_raw_parts(src.add(y * row_pitch), width * 4);
        let dst_row = &mut rgba[y * width * 4..(y + 1) * width * 4];
        for x in 0..width {
            let pixel = &src_row[x * 4..x * 4 + 4];
            dst_row[x * 4] = pixel[2];
            dst_row[x * 4 + 1] = pixel[1];
            dst_row[x * 4 + 2] = pixel[0];
            dst_row[x * 4 + 3] = pixel[3];
        }
    }

    rgba
}

/// Windows' own Screenshots folder (where Win+PrtScn and Snipping Tool
/// save), created if it doesn't exist yet.
pub fn screenshots_dir() -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Screenshots, SHGetKnownFolderPath, KF_FLAG_CREATE};
    unsafe {
        let raw = SHGetKnownFolderPath(&FOLDERID_Screenshots, KF_FLAG_CREATE, None).ok()?;
        let path = raw.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(raw.0 as *const _));
        path
    }
}

/// How `recycle` deletes: to the Recycle Bin, without prompts or progress,
/// except that a file which can't be recycled (a network folder, a full or
/// disabled bin) asks before it's deleted for good rather than going
/// silently.
const RECYCLE_FLAGS: u16 = {
    use windows::Win32::UI::Shell::{FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING};
    (FOF_ALLOWUNDO.0 | FOF_NOCONFIRMATION.0 | FOF_SILENT.0 | FOF_NOERRORUI.0 | FOF_WANTNUKEWARNING.0) as u16
};

/// Sends `path` to the Recycle Bin, silently. True if it went.
pub fn recycle(path: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::{SHFileOperationW, FO_DELETE, SHFILEOPSTRUCTW};
    // pFrom is a list of paths, each NUL-terminated, ending in another NUL.
    let mut from: Vec<u16> = path.as_os_str().encode_wide().collect();
    from.extend([0, 0]);
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        fFlags: RECYCLE_FLAGS,
        ..Default::default()
    };
    unsafe { SHFileOperationW(&mut op) == 0 && !op.fAnyOperationsAborted.as_bool() }
}

#[cfg(test)]
mod recycle_tests {
    use super::*;
    use windows::Win32::UI::Shell::{FOF_ALLOWUNDO, FOF_WANTNUKEWARNING};

    /// Where a file can't be recycled (a network folder, a full or
    /// disabled bin), Windows deletes it for good unless asked to warn.
    #[test]
    fn recycling_never_deletes_for_good_without_asking() {
        assert_ne!(RECYCLE_FLAGS & FOF_ALLOWUNDO.0 as u16, 0);
        assert_ne!(RECYCLE_FLAGS & FOF_WANTNUKEWARNING.0 as u16, 0);
    }
}
