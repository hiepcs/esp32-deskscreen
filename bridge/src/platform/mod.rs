//! Everything that touches the operating system, behind one set of functions
//! per platform. The rest of the crate is platform-neutral.
//!
//! Each platform module provides:
//! - paths: `support_dir`, `log_file`
//! - Now Playing: `start_now_playing`, `media_command`, `AppNames`
//! - audio: `volume`, `volume_step`, `set_mic_muted`
//! - display & session: `display_asleep`, `display_sleep`, `lock_screen`
//! - apps: `open`, `app_icon`, `frontmost_app`, `activate_app`, `notify`, `open_config_app`
//! - commands: `shell`, `shell_output`
//! - keyboard: `post_hotkey`, `accessibility_granted`, `request_accessibility`
//! - Shortcuts: `shortcuts_supported`, `shortcut_names`, `run_shortcut`
//! - call apps: `probe_mute`, `press_mute`, `probe_mute_debug`
//! - start at login: `install_service`, `uninstall_service`

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::*;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;
