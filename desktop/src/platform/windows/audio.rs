//! Speaker volume and microphone mute through Core Audio (the default devices).

use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    EDataFlow, ERole, IMMDeviceEnumerator, MMDeviceEnumerator, eCapture, eCommunications, eConsole,
    eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};

use crate::volume::{VolumeReading, stepped};

fn endpoint(flow: EDataFlow, role: ERole) -> Option<IAudioEndpointVolume> {
    super::com_init();
    // SAFETY: plain COM calls on interfaces created here.
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let device = enumerator.GetDefaultAudioEndpoint(flow, role).ok()?;
        device
            .Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None)
            .ok()
    }
}

fn speakers() -> Option<IAudioEndpointVolume> {
    endpoint(eRender, eConsole)
}

fn microphone() -> Option<IAudioEndpointVolume> {
    endpoint(eCapture, eCommunications).or_else(|| endpoint(eCapture, eConsole))
}

fn read(volume: &IAudioEndpointVolume) -> Option<VolumeReading> {
    // SAFETY: COM getters on a live interface.
    unsafe {
        let level = volume.GetMasterVolumeLevelScalar().ok()?;
        let muted = volume.GetMute().ok()?.as_bool();
        Some(VolumeReading {
            level: Some((level * 100.0).round().clamp(0.0, 100.0) as u8),
            muted,
        })
    }
}

/// Output volume plus the microphone level (0 while muted).
pub fn volume() -> Option<(VolumeReading, Option<u8>)> {
    let output = read(&speakers()?)?;
    let mic = microphone().and_then(|mic| read(&mic)).map(|r| {
        if r.muted {
            0
        } else {
            r.level.unwrap_or(0).max(1)
        }
    });
    Some((output, mic))
}

pub fn volume_step(up: bool) -> Option<VolumeReading> {
    let speakers = speakers()?;
    let current = read(&speakers)?;
    let next = stepped(current.level?, up);
    // SAFETY: COM setters on a live interface.
    unsafe {
        speakers
            .SetMasterVolumeLevelScalar(f32::from(next) / 100.0, std::ptr::null())
            .ok()?;
        // Raising the volume while muted unmutes, as the keyboard keys do.
        if up && current.muted {
            speakers.SetMute(false, std::ptr::null()).ok()?;
        }
    }
    read(&speakers)
}

/// Mutes or unmutes the default microphone.
pub fn set_mic_muted(muted: bool) -> bool {
    let Some(mic) = microphone() else {
        return false;
    };
    // SAFETY: COM setter on a live interface.
    unsafe { mic.SetMute(muted, std::ptr::null()).is_ok() }
}
