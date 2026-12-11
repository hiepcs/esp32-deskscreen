//! Commands (PowerShell), the display and session, and notifications.

use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use windows::Data::Xml::Dom::XmlDocument;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_SWITCHDESKTOP, OpenInputDesktop, SwitchDesktop,
};
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_BROADCAST, PostMessageW, SC_MONITORPOWER, SPI_GETSCREENSAVERRUNNING,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW, WM_SYSCOMMAND,
};
use windows::core::HSTRING;

use crate::log;

/// No console window flashing up for each command.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The id Windows shows notifications under.
pub const APP_ID: &str = "dev.buihie.deskscreen";

fn powershell(command: &str) -> Command {
    let mut cmd = Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        // UTF-8 output, so live values can show any text.
        &format!("[Console]::OutputEncoding = [Text.Encoding]::UTF8; {command}"),
    ])
    .creation_flags(CREATE_NO_WINDOW)
    .stdin(Stdio::null());
    cmd
}

/// Runs a PowerShell command; true on exit code 0.
pub fn shell(command: &str) -> bool {
    match powershell(command)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
    {
        Ok(status) if status.success() => true,
        Ok(status) => {
            log!("shell action exited with {status}");
            false
        }
        Err(error) => {
            log!("shell action failed: {error}");
            false
        }
    }
}

/// Runs a PowerShell command and returns its output, or `None` on timeout.
pub fn shell_output(command: &str, timeout: Duration) -> Option<String> {
    let mut child = powershell(command)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() < timeout => {
                std::thread::sleep(Duration::from_millis(50))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let mut output = String::new();
    if let Some(mut stdout) = child.stdout.take() {
        use std::io::Read;
        let _ = stdout.read_to_string(&mut output);
    }
    Some(output)
}

/// The computer is locked (its input desktop isn't ours).
pub fn session_locked() -> bool {
    // SAFETY: the desktop handle is closed below.
    unsafe {
        match OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_SWITCHDESKTOP) {
            Ok(desktop) => {
                let switched = SwitchDesktop(desktop).is_ok();
                let _ = CloseDesktop(desktop);
                !switched
            }
            Err(_) => true,
        }
    }
}

fn screensaver_running() -> bool {
    let mut running = windows::core::BOOL(0);
    // SAFETY: SPI_GETSCREENSAVERRUNNING writes one BOOL.
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETSCREENSAVERRUNNING,
            0,
            Some(&mut running as *mut _ as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    running.as_bool()
}

/// Showing the screen saver: the screen turns off with it. (Locking is
/// reported separately and locks the screen's controls.)
pub fn display_asleep() -> bool {
    screensaver_running()
}

pub fn display_sleep() -> bool {
    // SAFETY: a broadcast message; Post doesn't wait for hung windows.
    unsafe {
        PostMessageW(
            Some(HWND_BROADCAST),
            WM_SYSCOMMAND,
            WPARAM(SC_MONITORPOWER as usize),
            LPARAM(2),
        )
        .is_ok()
    }
}

pub fn lock_screen() -> bool {
    // SAFETY: no arguments.
    unsafe { LockWorkStation().is_ok() }
}

/// Registers the notification sender's name and icon (unpackaged apps need this).
fn register_app_id() {
    let key = HSTRING::from(format!(r"Software\Classes\AppUserModelId\{APP_ID}"));
    let set = |name: &str, value: &str| {
        let data: Vec<u16> = value.encode_utf16().chain([0]).collect();
        // SAFETY: the buffers outlive the call; sizes are in bytes.
        unsafe {
            let _ = RegSetKeyValueW(
                HKEY_CURRENT_USER,
                &key,
                &HSTRING::from(name),
                REG_SZ.0,
                Some(data.as_ptr().cast()),
                (data.len() * 2) as u32,
            );
        }
    };
    set("DisplayName", "Deskscreen");
    if let Ok(exe) = std::env::current_exe() {
        set(
            "IconUri",
            &exe.with_file_name("Deskscreen.ico").to_string_lossy(),
        );
    }
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn notify(title: &str, body: &str) {
    static REGISTERED: std::sync::Once = std::sync::Once::new();
    REGISTERED.call_once(register_app_id);
    let show = || -> windows::core::Result<()> {
        let xml = XmlDocument::new()?;
        xml.LoadXml(&HSTRING::from(format!(
            "<toast><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual></toast>",
            xml_escape(title),
            xml_escape(body)
        )))?;
        let toast = ToastNotification::CreateToastNotification(&xml)?;
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_ID))?.Show(&toast)
    };
    if let Err(error) = show() {
        log!("notification failed: {error}");
    }
}

/// The short time format in Settings → Time & language (`H` = 24-hour).
pub fn uses_24_hour_clock() -> bool {
    use windows::Win32::System::Registry::{RRF_RT_REG_SZ, RegGetValueW};
    let mut buffer = [0u16; 64];
    let mut size = (buffer.len() * 2) as u32;
    // SAFETY: the buffer and its size in bytes are passed together.
    let ok = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(r"Control Panel\International"),
            &HSTRING::from("sShortTime"),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
        .is_ok()
    };
    if !ok {
        return true;
    }
    let format = String::from_utf16_lossy(&buffer[..(size as usize / 2).saturating_sub(1)]);
    format.contains('H')
}

/// Shows a file in Explorer.
pub fn reveal(path: &std::path::Path) {
    let _ = Command::new("explorer.exe")
        .raw_arg(format!("/select,\"{}\"", path.display()))
        .spawn();
}

/// A console for CLI commands (the app itself has no console window).
pub fn attach_console() {
    use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    // SAFETY: fails harmlessly when there's no parent console.
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}
