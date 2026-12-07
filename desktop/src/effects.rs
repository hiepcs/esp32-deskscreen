//! Executes `controller::Effect`s, on any platform, through `crate::platform`.

use std::fs;
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::config::{ActionKind, AppMute, Builtin, IconSource, Step};
use crate::platform as os;
use crate::protocol::Action;
use crate::{hotkey, log};

/// Runs a quick action to completion. Call on a worker thread.
pub fn run_action(kind: &ActionKind) -> bool {
    match kind {
        ActionKind::Open { target } => os::open(target),
        ActionKind::Shortcut { name } => os::run_shortcut(name),
        ActionKind::Shell { command } => os::shell(command),
        ActionKind::Hotkey { keys, app } => press_hotkey(keys, app),
        ActionKind::Multi { steps } => run_steps(steps),
        ActionKind::Builtin { builtin } => run_builtin(*builtin),
        // Navigation and display-only buttons never reach here.
        ActionKind::Folder { .. } | ActionKind::None => true,
    }
}

/// Brings `app` to the front first if given, then presses the shortcut.
pub fn press_hotkey(keys: &str, app: &str) -> bool {
    let hotkey = match hotkey::parse(keys) {
        Ok(hotkey) => hotkey,
        Err(error) => {
            log!("hotkey \"{keys}\": {error}");
            return false;
        }
    };
    if !os::accessibility_granted() {
        log!("hotkey \"{keys}\": needs Accessibility permission (Deskscreen → Status)");
        ask_for_accessibility_once();
        return false;
    }
    if !app.trim().is_empty() {
        if !os::open(app.trim()) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(400)); // let it come to the front
    }
    let sent = os::post_hotkey(&hotkey);
    if sent {
        log!("hotkey \"{keys}\" sent");
    }
    sent
}

/// The first time a button needs Accessibility, macOS's prompt is shown (with
/// a button to open System Settings) instead of failing silently.
fn ask_for_accessibility_once() {
    static ASKED: std::sync::Once = std::sync::Once::new();
    ASKED.call_once(|| {
        os::request_accessibility();
        os::notify(
            "Deskscreen needs Accessibility",
            "Switch on Deskscreen in System Settings → Privacy & Security → Accessibility for hotkey and mute buttons.",
        );
    });
}

/// Toggles mute in a call app: clicks its own Mute / Unmute control in the
/// background if it has one (Zoom), otherwise sends its shortcut with the app
/// briefly in front. Returns (worked, new state if known).
pub fn app_mute(mute: &AppMute) -> (bool, Option<bool>) {
    if let Some(now_muted) = os::press_mute(&mute.process) {
        log!(
            "{}: pressed its mute control, now {}",
            mute.process,
            if now_muted { "muted" } else { "live" }
        );
        return (true, Some(now_muted));
    }
    let previous = os::frontmost_app();
    let sent = press_hotkey(&mute.keys, &mute.app);
    if let Some(app) = previous {
        std::thread::sleep(Duration::from_millis(150)); // let the app take the keys
        os::activate_app(&app);
    }
    (sent, None)
}

fn run_builtin(builtin: Builtin) -> bool {
    match builtin {
        Builtin::DisplaySleep => os::display_sleep(),
        Builtin::LockScreen => os::lock_screen(),
        Builtin::PlayPause => os::media_command(Action::Toggle),
        Builtin::NextTrack => os::media_command(Action::Next),
        Builtin::PreviousTrack => os::media_command(Action::Prev),
        Builtin::VolumeUp => os::volume_step(true).is_some(),
        Builtin::VolumeDown => os::volume_step(false).is_some(),
        Builtin::MicMute => {
            let muted = matches!(os::volume(), Some((_, Some(level))) if level == 0);
            os::set_mic_muted(!muted)
        }
        // Needs the device; the controller handles it (not allowed in multi-actions).
        Builtin::FocusToggle => true,
    }
}

/// Runs multi-action steps in order; stops at the first one that fails.
pub fn run_steps(steps: &[Step]) -> bool {
    for (index, step) in steps.iter().enumerate() {
        let ok = match step {
            Step::Builtin { builtin } => run_builtin(*builtin),
            Step::Shortcut { name } => os::run_shortcut(name),
            Step::Open { target } => os::open(target),
            Step::Shell { command } => os::shell(command),
            Step::Hotkey { keys, app } => press_hotkey(keys, app),
            Step::Wait { ms } => {
                std::thread::sleep(Duration::from_millis(u64::from(*ms)));
                true
            }
        };
        if !ok {
            log!("multi-action stopped at step {}", index + 1);
            return false;
        }
    }
    true
}

pub const LIVE_TIMEOUT: Duration = Duration::from_secs(5);

/// Runs a live value command (5 s limit) and returns its first non-empty line.
pub fn run_live(command: &str) -> String {
    match os::shell_output(command, LIVE_TIMEOUT) {
        Some(output) => first_line(&output),
        None => "timeout".into(),
    }
}

pub fn first_line(output: &str) -> String {
    output
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("—")
        .to_owned()
}

/// Loads a picture for a button: an app's icon, or a PNG from `images_dir`.
pub fn load_icon(source: &IconSource, images_dir: &Path) -> Option<image::RgbaImage> {
    match source {
        IconSource::App(target) => os::app_icon(target),
        IconSource::Image(file) => {
            let path = images_dir.join(file);
            match image::open(&path) {
                Ok(image) => Some(image.to_rgba8()),
                Err(error) => {
                    log!("image {}: {error}", path.display());
                    None
                }
            }
        }
    }
}

/// Local date, `YYYY-MM-DD`.
pub fn local_date() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stats {
    pub date: String,
    pub focus_sessions: u32,
}

pub fn load_stats(path: &Path) -> Option<Stats> {
    serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}

pub fn save_stats(path: &Path, stats: &Stats) {
    let json = serde_json::to_string(stats).expect("stats serialize");
    if let Err(error) = fs::write(path, json) {
        log!("could not save {}: {error}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_values_take_the_first_non_empty_line() {
        assert_eq!(first_line("\n  42%  \nmore"), "42%");
        assert_eq!(first_line(""), "—");
    }

    #[cfg(unix)]
    #[test]
    fn live_commands_run_and_time_out() {
        assert_eq!(run_live("echo; echo hello; echo world"), "hello");
        assert_eq!(run_live("exit 3"), "—");
    }

    #[cfg(unix)]
    #[test]
    fn multi_actions_stop_at_the_first_failure() {
        let marker = std::env::temp_dir().join(format!("deskscreen-multi-{}", std::process::id()));
        let _ = fs::remove_file(&marker);
        let steps = vec![
            Step::Wait { ms: 5 },
            Step::Shell {
                command: "false".into(),
            },
            Step::Shell {
                command: format!("touch {}", marker.display()),
            },
        ];
        assert!(!run_steps(&steps));
        assert!(!marker.exists(), "steps after a failure don't run");
        assert!(run_steps(&[Step::Shell {
            command: format!("touch {}", marker.display())
        }]));
        assert!(marker.exists());
        fs::remove_file(marker).unwrap();
    }

    #[test]
    fn local_date_is_iso() {
        let date = local_date();
        assert_eq!(date.len(), 10);
        assert_eq!(&date[4..5], "-");
    }

    #[test]
    fn image_icons_load_from_the_images_folder() {
        let dir = std::env::temp_dir().join(format!("deskscreen-images-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        image::RgbaImage::from_pixel(128, 128, image::Rgba([1, 2, 3, 255]))
            .save(dir.join("a.png"))
            .unwrap();
        let icon = load_icon(&IconSource::Image("a.png".into()), &dir).unwrap();
        assert_eq!(icon.dimensions(), (128, 128));
        assert!(load_icon(&IconSource::Image("missing.png".into()), &dir).is_none());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn stats_round_trip() {
        let path =
            std::env::temp_dir().join(format!("deskscreen-stats-{}.json", std::process::id()));
        let stats = Stats {
            date: "2026-12-03".into(),
            focus_sessions: 3,
        };
        save_stats(&path, &stats);
        assert_eq!(load_stats(&path), Some(stats));
        fs::remove_file(path).unwrap();
    }
}
