//! Installing a downloaded update: run Deskscreen-Setup.exe quietly; it
//! closes this copy, installs over it and starts the new one in the background.

use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;

use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

const DETACHED_PROCESS: u32 = 0x0000_0008;

pub fn install_update(setup: &Path) -> Result<i32, String> {
    Command::new(setup)
        .args([
            "/VERYSILENT",
            "/SUPPRESSMSGBOXES",
            "/NORESTART",
            "/CLOSEAPPLICATIONS",
            "/launch=--background",
        ])
        .creation_flags(DETACHED_PROCESS)
        .spawn()
        .map(|_| 0)
        .map_err(|e| format!("couldn't start the installer: {e}"))
}

/// Seconds since the last keyboard / mouse input.
pub fn idle_seconds() -> u64 {
    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: plain query with a correctly sized struct.
    unsafe {
        if !GetLastInputInfo(&mut info).as_bool() {
            return 0;
        }
        u64::from(GetTickCount().wrapping_sub(info.dwTime)) / 1000
    }
}
