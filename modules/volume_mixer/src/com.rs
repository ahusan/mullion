//! The Core Audio primitives, all of them `unsafe` and all of them meant to
//! be called from the one long-lived COM thread `poller` owns - never from
//! the UI thread. See `poller`'s module docs for why.

use crate::friendly_name::FriendlyNameCache;
use crate::model::{AudioSession, MixerSnapshot};
use windows::core::Interface;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    eConsole, eRender, AudioSessionStateExpired, IAudioSessionControl2, IAudioSessionManager2,
    IMMDevice, IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator,
};
use windows::Win32::System::Com::CLSCTX_ALL;
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};

/// The default render endpoint plus the two interfaces we drive it through,
/// activated once and kept alive for the life of the poller thread rather
/// than re-activated per call. Rebuilt when the user switches default
/// output device - see `Device::is_default` and `Device::is_stale`.
pub struct Device {
    enumerator: IMMDeviceEnumerator,
    device: IMMDevice,
    id: Option<String>,
    endpoint: IAudioEndpointVolume,
    manager: IAudioSessionManager2,
    name: String,
}

/// The endpoint's stable id string, e.g. "{0.0.0.00000000}.{guid}".
unsafe fn endpoint_id(device: &IMMDevice) -> Option<String> {
    let raw = device.GetId().ok()?;
    let id = raw.to_string().ok();
    windows::Win32::System::Com::CoTaskMemFree(Some(raw.0 as *const _));
    id
}

/// "Speakers (Realtek(R) Audio)": the name Windows shows for the device.
unsafe fn device_friendly_name(device: &IMMDevice) -> Option<String> {
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::System::Com::STGM_READ;
    let store = device.OpenPropertyStore(STGM_READ).ok()?;
    let value = store.GetValue(&PKEY_Device_FriendlyName).ok()?;
    let name = value.to_string();
    (!name.is_empty()).then_some(name)
}

impl Device {
    /// Activates the current default render endpoint. Called once at poller
    /// startup and again whenever the default device changes underneath us.
    pub unsafe fn open() -> windows::core::Result<Self> {
        let enumerator: IMMDeviceEnumerator =
            windows::Win32::System::Com::CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let endpoint: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None)?;
        let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
        // A device change reopens the Device, so reading the name once here
        // keeps it current without a property-store read on every poll.
        let name = device_friendly_name(&device).unwrap_or_default();
        let id = endpoint_id(&device);
        Ok(Self {
            enumerator,
            device,
            id,
            endpoint,
            manager,
            name,
        })
    }

    /// False once the user picks a different default output. The old
    /// endpoint keeps answering, so `is_stale` alone never notices.
    pub unsafe fn is_default(&self) -> bool {
        match self.enumerator.GetDefaultAudioEndpoint(eRender, eConsole) {
            Ok(current) => self.id.is_some() && endpoint_id(&current) == self.id,
            // No default output right now; `is_stale` handles the unplug.
            Err(_) => true,
        }
    }

    /// True once the cached endpoint stops answering - which is what
    /// happens when its device is unplugged or the user picks a different
    /// default output. The poller reacts by reopening.
    pub unsafe fn is_stale(&self) -> bool {
        self.endpoint.GetMute().is_err() || self.device.GetState().is_err()
    }

    pub unsafe fn snapshot(
        &self,
        names: &mut FriendlyNameCache,
    ) -> windows::core::Result<MixerSnapshot> {
        Ok(MixerSnapshot {
            master_volume: self.endpoint.GetMasterVolumeLevelScalar()?,
            master_muted: self.endpoint.GetMute()?.as_bool(),
            sessions: self.sessions(names)?,
            device_name: self.name.clone(),
        })
    }

    pub unsafe fn sessions(
        &self,
        names: &mut FriendlyNameCache,
    ) -> windows::core::Result<Vec<AudioSession>> {
        let sessions = self.manager.GetSessionEnumerator()?;
        let count = sessions.GetCount()?;

        let mut result = Vec::new();
        for i in 0..count {
            let control = sessions.GetSession(i)?;
            if control.GetState()? == AudioSessionStateExpired {
                continue;
            }

            let control2: IAudioSessionControl2 = control.cast()?;
            let pid = control2.GetProcessId()?;
            // The system's own mixer channel (pid 0) isn't a per-app session.
            if pid == 0 {
                continue;
            }

            let volume_control: ISimpleAudioVolume = control.cast()?;
            let volume = volume_control.GetMasterVolume()?;
            let muted = volume_control.GetMute()?.as_bool();

            let path = process_image_path(pid);
            let process_name = process_file_name(pid, path.as_deref());
            // Reading an exe's version resource is far too expensive to
            // repeat for every session on every poll - the cache keys it by
            // image path, so it happens once per distinct executable.
            let friendly_name = path.as_deref().and_then(|p| names.get(p));

            result.push(AudioSession::new(
                pid,
                process_name,
                friendly_name,
                volume,
                muted,
                path,
            ));
        }
        Ok(crate::model::group_by_process(result))
    }

    pub unsafe fn set_master_volume(&self, level: f32) -> windows::core::Result<()> {
        self.endpoint
            .SetMasterVolumeLevelScalar(level, std::ptr::null())
    }

    pub unsafe fn set_master_muted(&self, muted: bool) -> windows::core::Result<()> {
        self.endpoint.SetMute(muted, std::ptr::null())
    }

    pub unsafe fn set_session_volume(&self, pid: u32, level: f32) -> windows::core::Result<()> {
        self.with_session_volume(pid, |v| v.SetMasterVolume(level, std::ptr::null()))
    }

    pub unsafe fn set_session_muted(&self, pid: u32, muted: bool) -> windows::core::Result<()> {
        self.with_session_volume(pid, |v| v.SetMute(muted, std::ptr::null()))
    }

    /// Applies `apply` to every session of the executable `pid` belongs
    /// to, matching `sessions()`'s grouping - a row stands for the whole app,
    /// so moving its slider must move all of the app's sessions.
    unsafe fn with_session_volume<F>(&self, pid: u32, apply: F) -> windows::core::Result<()>
    where
        F: Fn(&ISimpleAudioVolume) -> windows::core::Result<()>,
    {
        let target = process_file_name(pid, process_image_path(pid).as_deref());
        let sessions = self.manager.GetSessionEnumerator()?;
        let count = sessions.GetCount()?;
        let mut applied = false;

        for i in 0..count {
            let control = sessions.GetSession(i)?;
            let control2: IAudioSessionControl2 = control.cast()?;
            let session_pid = control2.GetProcessId()?;
            if session_pid == 0 {
                continue;
            }
            let same_app = session_pid == pid
                || process_file_name(session_pid, process_image_path(session_pid).as_deref())
                    == target;
            if same_app {
                let volume_control: ISimpleAudioVolume = control.cast()?;
                apply(&volume_control)?;
                applied = true;
            }
        }
        if applied {
            return Ok(());
        }
        Err(windows::core::Error::from_hresult(
            windows::core::HRESULT::from_win32(windows::Win32::Foundation::ERROR_NOT_FOUND.0),
        ))
    }
}

/// Full path to a process's executable, e.g.
/// `C:\Program Files\Google\Chrome\Application\chrome.exe` - used both to
/// derive the plain file name (`process_name`, for "hide this app") and as
/// the friendly-name cache key.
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
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

    /// The poller reopens when this turns false, which is what keeps the
    /// device label and master slider on the output the user switched to.
    #[test]
    fn a_freshly_opened_device_is_still_the_default() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let Ok(device) = Device::open() else {
                // No audio output on this machine: nothing to check.
                CoUninitialize();
                return;
            };
            assert!(device.is_default());
            drop(device);
            CoUninitialize();
        }
    }
}
