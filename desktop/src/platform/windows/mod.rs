//! Windows. Stage 1 stubs with the same API as `platform::macos`, so the
//! platform-neutral code builds for Windows; filled in by the Windows port
//! (SMTC for Now Playing, Core Audio, SendInput, UI Automation, Run key).

use std::io;
use std::path::PathBuf;
use std::time::Duration;

use image::RgbaImage;

use crate::hotkey::Hotkey;
use crate::now_playing::StreamLine;
use crate::protocol::Action;
use crate::volume::VolumeReading;

pub const SHORTCUTS_SUPPORTED: bool = false;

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

pub fn start_now_playing(
    _sink: impl Fn(StreamLine) -> bool + Send + 'static,
) -> Result<(), String> {
    Err("Now Playing isn't available on Windows yet".into())
}

pub fn media_command(_action: Action) -> bool {
    false
}

/// App ids → display names.
#[derive(Default)]
pub struct AppNames;

impl AppNames {
    pub fn name(&mut self, id: &str) -> String {
        id.rsplit(['\\', '/', '!'])
            .next()
            .unwrap_or(id)
            .trim_end_matches(".exe")
            .to_owned()
    }
}

pub fn volume() -> Option<(VolumeReading, Option<u8>)> {
    None
}

pub fn volume_step(_up: bool) -> Option<VolumeReading> {
    None
}

pub fn set_mic_muted(_muted: bool) -> bool {
    false
}

pub fn display_asleep() -> bool {
    false
}

pub fn display_sleep() -> bool {
    false
}

pub fn lock_screen() -> bool {
    false
}

pub fn open(_target: &str) -> bool {
    false
}

pub fn app_icon(_target: &str) -> Option<RgbaImage> {
    None
}

pub fn render_emoji(_text: &str) -> Option<RgbaImage> {
    None
}

pub fn open_image(path: &std::path::Path) -> Option<RgbaImage> {
    image::open(path).ok().map(|image| image.to_rgba8())
}

pub fn frontmost_app() -> Option<String> {
    None
}

pub fn activate_app(_id: &str) {}

pub fn notify(_title: &str, _body: &str) {}

pub fn open_accessibility_settings() {}

pub fn reveal(_path: &std::path::Path) {}

pub fn bring_to_front() {}

pub fn set_dock_visible(_visible: bool) {}

pub fn hide_app() {}

pub fn watch_reopen() {}

pub fn take_reopened() -> bool {
    false
}

pub fn shell(_command: &str) -> bool {
    false
}

pub fn shell_output(_command: &str, _timeout: Duration) -> Option<String> {
    None
}

pub fn post_hotkey(_hotkey: &Hotkey) -> bool {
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

pub fn run_shortcut(_name: &str) -> bool {
    false
}

pub fn probe_mute(_process: &str) -> Option<bool> {
    None
}

pub fn press_mute(_process: &str) -> Option<bool> {
    None
}

pub fn probe_mute_debug(process: &str) -> Result<serde_json::Value, String> {
    Err(format!("reading {process} isn't available on Windows yet"))
}

pub fn install_service() -> io::Result<PathBuf> {
    Err(io::Error::other(
        "start at login isn't available on Windows yet",
    ))
}

pub fn uninstall_service() -> io::Result<()> {
    Ok(())
}

pub fn starts_at_login() -> bool {
    false
}

pub fn set_starts_at_login(_on: bool) -> io::Result<()> {
    Err(io::Error::other(
        "start at login isn't available on Windows yet",
    ))
}
