//! Windows: the same API as `platform::macos`. Now Playing through media
//! sessions (GSMTC), Core Audio, SendInput, PowerShell commands, the Run key.
//! Not on Windows: Shortcuts (use a command instead), reading a call app's
//! mute state (the button sends the app's shortcut), emoji pictures.

mod apps;
mod audio;
mod input;
mod media;
mod service;
mod system;
mod updates;

use std::path::PathBuf;

use image::RgbaImage;

pub use apps::{activate_app, app_icon, frontmost_app, open, start_menu_shortcuts};
pub use audio::{set_mic_muted, volume, volume_step};
pub use input::post_hotkey;
pub use media::{AppNames, media_command, start_now_playing};
pub use service::{install_service, set_starts_at_login, starts_at_login, uninstall_service};
pub use system::{
    attach_console, display_asleep, display_sleep, lock_screen, notify, reveal, session_locked,
    shell, shell_output, uses_24_hour_clock,
};
pub use updates::{idle_seconds, install_update};

pub const SHORTCUTS_SUPPORTED: bool = false;

/// COM for this thread (once per thread; a thread that already has COM keeps it).
pub(crate) fn com_init() {
    thread_local! {
        static DONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    DONE.with(|done| {
        if !done.get() {
            use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
            // SAFETY: never uninitialised; S_FALSE / RPC_E_CHANGED_MODE are fine.
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            done.set(true);
        }
    });
}

fn app_data() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// `%APPDATA%\deskscreen`
pub fn support_dir() -> PathBuf {
    app_data().join("deskscreen")
}

/// `%APPDATA%\deskscreen\logs\deskscreen.log`
pub fn log_file() -> PathBuf {
    support_dir().join("logs").join("deskscreen.log")
}

pub fn render_emoji(_text: &str) -> Option<RgbaImage> {
    None
}

pub fn open_image(path: &std::path::Path) -> Option<RgbaImage> {
    image::open(path).ok().map(|image| image.to_rgba8())
}

pub fn open_accessibility_settings() {}

pub fn bring_to_front() {}

pub fn set_dock_visible(_visible: bool) {}

pub fn hide_app() {}

pub fn watch_reopen() {}

pub fn take_reopened() -> bool {
    false
}

/// Windows needs no permission to send keystrokes.
pub fn accessibility_granted() -> bool {
    true
}

pub fn request_accessibility() -> bool {
    true
}

pub fn shortcut_names() -> Vec<String> {
    Vec::new()
}

pub fn run_shortcut(name: &str) -> bool {
    crate::log!("Shortcuts are macOS only (\"{name}\"); use a command button instead");
    false
}

/// Reading a call app's mute state isn't available on Windows yet: the
/// button sends the app's shortcut and shows no state.
pub fn probe_mute(_process: &str) -> Option<bool> {
    None
}

pub fn press_mute(_process: &str) -> Option<bool> {
    None
}

pub fn probe_mute_debug(process: &str) -> Result<serde_json::Value, String> {
    Err(format!(
        "reading {process}'s mute state isn't available on Windows yet"
    ))
}
