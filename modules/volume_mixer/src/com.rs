use crate::model::{AudioSession, MixerSnapshot};
use vorssaint_module_api::ModuleError;
use windows::core::Interface;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    eConsole, eRender, AudioSessionStateExpired, IAudioSessionControl2, IAudioSessionManager2,
    IMMDevice, IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};

/// Every Core Audio call runs on a fresh, short-lived thread so this module
/// never has to reason about whatever COM apartment state the UI thread (or
/// its accessibility stack) is already in — a brand-new thread has none.
fn run_on_com_thread<T, F>(f: F) -> Result<T, ModuleError>
where
    T: Send + 'static,
    F: FnOnce() -> windows::core::Result<T> + Send + 'static,
{
    let outcome = std::thread::spawn(move || unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let result = f();
        CoUninitialize();
        result
    })
    .join()
    .map_err(|_| ModuleError("audio worker thread panicked".to_string()))?;

    outcome.map_err(|e| ModuleError(format!("Core Audio error: {e}")))
}

pub fn list_sessions() -> Result<Vec<AudioSession>, ModuleError> {
    run_on_com_thread(|| unsafe { list_sessions_impl(&session_manager()?) })
}

/// Master volume + every session in one COM round-trip, for the mixer
/// panel's poll loop.
pub fn snapshot() -> Result<MixerSnapshot, ModuleError> {
    run_on_com_thread(|| unsafe {
        let device = endpoint_device()?;
        let endpoint: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None)?;
        let master_volume = endpoint.GetMasterVolumeLevelScalar()?;
        let master_muted = endpoint.GetMute()?.as_bool();
        let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
        let sessions = list_sessions_impl(&manager)?;
        Ok(MixerSnapshot {
            master_volume,
            master_muted,
            sessions,
        })
    })
}

pub fn set_volume(pid: u32, level: f32) -> Result<(), ModuleError> {
    let level = crate::model::clamp_volume(level);
    run_on_com_thread(move || unsafe {
        with_session_volume(pid, |volume| {
            volume.SetMasterVolume(level, std::ptr::null())
        })
    })
}

pub fn set_muted(pid: u32, muted: bool) -> Result<(), ModuleError> {
    run_on_com_thread(move || unsafe {
        with_session_volume(pid, |volume| volume.SetMute(muted, std::ptr::null()))
    })
}

pub fn set_master_volume(level: f32) -> Result<(), ModuleError> {
    let level = crate::model::clamp_volume(level);
    run_on_com_thread(move || unsafe {
        let endpoint: IAudioEndpointVolume = endpoint_device()?.Activate(CLSCTX_ALL, None)?;
        endpoint.SetMasterVolumeLevelScalar(level, std::ptr::null())
    })
}

pub fn set_master_muted(muted: bool) -> Result<(), ModuleError> {
    run_on_com_thread(move || unsafe {
        let endpoint: IAudioEndpointVolume = endpoint_device()?.Activate(CLSCTX_ALL, None)?;
        endpoint.SetMute(muted, std::ptr::null())
    })
}

unsafe fn endpoint_device() -> windows::core::Result<IMMDevice> {
    let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
    enumerator.GetDefaultAudioEndpoint(eRender, eConsole)
}

unsafe fn session_manager() -> windows::core::Result<IAudioSessionManager2> {
    endpoint_device()?.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None)
}

unsafe fn list_sessions_impl(
    manager: &IAudioSessionManager2,
) -> windows::core::Result<Vec<AudioSession>> {
    let sessions = manager.GetSessionEnumerator()?;
    let count = sessions.GetCount()?;

    let mut result = Vec::new();
    for i in 0..count {
        let control = sessions.GetSession(i)?;
        if control.GetState()? == AudioSessionStateExpired {
            continue;
        }

        let control2: IAudioSessionControl2 = control.cast()?;
        let pid = control2.GetProcessId()?;
        // The system's own mixer channel (pid 0) isn't a per-app session; skip it.
        if pid == 0 {
            continue;
        }

        let volume_control: ISimpleAudioVolume = control.cast()?;
        let volume = volume_control.GetMasterVolume()?;
        let muted = volume_control.GetMute()?.as_bool();

        let path = process_image_path(pid);
        let process_name = process_file_name(pid, path.as_deref());
        let friendly_name = path.as_deref().and_then(crate::friendly_name::friendly_app_name);

        result.push(AudioSession::new(pid, process_name, friendly_name, volume, muted));
    }
    Ok(result)
}

unsafe fn with_session_volume<F>(pid: u32, apply: F) -> windows::core::Result<()>
where
    F: FnOnce(&ISimpleAudioVolume) -> windows::core::Result<()>,
{
    let manager = session_manager()?;
    let sessions = manager.GetSessionEnumerator()?;
    let count = sessions.GetCount()?;

    for i in 0..count {
        let control = sessions.GetSession(i)?;
        let control2: IAudioSessionControl2 = control.cast()?;
        if control2.GetProcessId()? == pid {
            let volume_control: ISimpleAudioVolume = control.cast()?;
            return apply(&volume_control);
        }
    }
    Err(windows::core::Error::from_hresult(
        windows::core::HRESULT::from_win32(windows::Win32::Foundation::ERROR_NOT_FOUND.0),
    ))
}

/// Full path to a process's executable, e.g.
/// `C:\Program Files\Google\Chrome\Application\chrome.exe` - used both to
/// derive the plain file name (`process_name`, for "hide this app") and to
/// look up the exe's friendly `FileDescription` (`friendly_name`).
fn process_image_path(pid: u32) -> Option<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;

        let mut buffer = [0u16; 260];
        let mut size = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buffer.as_mut_ptr()),
            &mut size,
        )
        .is_ok();

        let _ = CloseHandle(handle);
        ok.then(|| String::from_utf16_lossy(&buffer[..size as usize]))
    }
}

fn process_file_name(pid: u32, path: Option<&str>) -> String {
    path.and_then(|p| p.rsplit(['\\', '/']).next())
        .map(str::to_string)
        .unwrap_or_else(|| format!("pid {pid}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Touches live system audio state, so it's `#[ignore]`d by default.
    /// Run manually on real Windows (this crate's Win32 target, e.g. from
    /// WSL via `cargo test --target x86_64-pc-windows-gnu -p volume_mixer --
    /// --ignored --nocapture`) with at least one app producing sound.
    #[test]
    #[ignore]
    fn mute_round_trips_on_a_real_session() {
        let sessions =
            list_sessions().expect("list_sessions should succeed on a real Windows machine");
        let target = sessions
            .first()
            .expect("expected at least one active audio session");
        println!(
            "testing against: {} (pid {})",
            target.display_name, target.pid
        );

        set_muted(target.pid, true).expect("set_muted(true) should succeed");
        let after_mute = list_sessions().unwrap();
        let session = after_mute
            .iter()
            .find(|s| s.pid == target.pid)
            .expect("session should still be listed");
        assert!(
            session.muted,
            "session should be reported muted after set_muted(true)"
        );

        set_muted(target.pid, false).expect("set_muted(false) should succeed");
        let after_unmute = list_sessions().unwrap();
        let session = after_unmute
            .iter()
            .find(|s| s.pid == target.pid)
            .expect("session should still be listed");
        assert!(
            !session.muted,
            "session should be reported unmuted after set_muted(false)"
        );
    }
}
