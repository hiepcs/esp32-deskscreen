//! macOS: media-control for Now Playing, AppleScript for audio and
//! notifications, CoreGraphics for keys, the Accessibility API for call apps,
//! a LaunchAgent for start-at-login.

mod audio;
mod ax;
mod icons;
mod input;
mod media;
mod service;
mod system;
mod updates;

use std::path::PathBuf;

pub use audio::{set_mic_muted, volume, volume_step};
pub use ax::{press_mute, probe_mute, probe_mute_debug};
pub use icons::{app_icon, open_image, render_emoji};
pub use input::{accessibility_granted, post_hotkey, request_accessibility};
pub use media::{AppNames, media_command, start_now_playing};
pub use service::{
    LABEL, Paths, install_service, set_starts_at_login, starts_at_login, uninstall_service,
};
pub use system::{
    activate_app, bring_to_front, display_asleep, display_sleep, frontmost_app, hide_app,
    lock_screen, notify, open, open_accessibility_settings, reveal, run_shortcut, session_locked,
    set_dock_visible, shell, shell_output, shortcut_names, take_reopened, uses_24_hour_clock,
    watch_reopen,
};
pub use updates::{idle_seconds, install_update};

pub const SHORTCUTS_SUPPORTED: bool = true;

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

/// `~/Library/Application Support/deskscreen`
pub fn support_dir() -> PathBuf {
    home().join("Library/Application Support/deskscreen")
}

/// `~/Library/Logs/deskscreen/deskscreen.log`
pub fn log_file() -> PathBuf {
    home().join("Library/Logs/deskscreen/deskscreen.log")
}
