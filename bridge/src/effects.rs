//! Executes `controller::Effect`s on the Mac.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::config::{ActionKind, AppMute, Builtin, IconSource, Step};
use crate::protocol::Action;
use crate::{hotkey, log, macos};

pub const CONFIG_APP_BUNDLE_ID: &str = "dev.buihie.deskscreen.config";
const DEFAULT_MIC_LEVEL: u8 = 75;
const SHORTCUT_CACHE: Duration = Duration::from_secs(30);

fn quiet(command: &mut Command) -> &mut Command {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
}

fn succeeded(command: &mut Command, what: &str) -> bool {
    match quiet(command).status() {
        Ok(status) if status.success() => true,
        Ok(status) => {
            log!("{what}: exited with {status}");
            false
        }
        Err(error) => {
            log!("{what}: {error}");
            false
        }
    }
}

/// How `open` should be called for an `open` action's target.
pub fn open_arguments(target: &str) -> Vec<String> {
    let target = target.trim();
    let is_url = target.contains("://") || target.starts_with("mailto:");
    let is_path = target.starts_with('/') || target.starts_with("~/");
    if is_url {
        vec![target.to_owned()]
    } else if is_path {
        let expanded = match (target.strip_prefix("~/"), std::env::var("HOME")) {
            (Some(rest), Ok(home)) => format!("{home}/{rest}"),
            _ => target.to_owned(),
        };
        vec![expanded]
    } else {
        vec!["-a".to_owned(), target.to_owned()]
    }
}

/// What actions need from the bridge to run.
#[derive(Debug, Clone)]
pub struct Context {
    pub media_control: PathBuf,
}

/// Runs a quick action to completion. Call on a worker thread.
pub fn run_action(kind: &ActionKind, ctx: &Context) -> bool {
    match kind {
        ActionKind::Open { target } => open(target),
        ActionKind::Shortcut { name } => run_shortcut(name),
        ActionKind::Shell { command } => shell(command),
        ActionKind::Hotkey { keys, app } => press_hotkey(keys, app),
        ActionKind::Multi { steps } => run_steps(steps, ctx),
        ActionKind::Builtin { builtin } => run_builtin(*builtin, ctx),
        // Navigation and display-only buttons never reach here.
        ActionKind::Folder { .. } | ActionKind::None => true,
    }
}

fn open(target: &str) -> bool {
    succeeded(
        Command::new("/usr/bin/open").args(open_arguments(target)),
        "open",
    )
}

fn shell(command: &str) -> bool {
    succeeded(
        Command::new("/bin/zsh").args(["-lc", command]),
        "shell action",
    )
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
    if !hotkey::accessibility_granted() {
        log!("hotkey \"{keys}\": needs Accessibility permission (Deskscreen.app → Status)");
        return false;
    }
    if !app.trim().is_empty() {
        if !open(app.trim()) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(400)); // let it come to the front
    }
    let sent = hotkey::post(hotkey);
    if sent {
        log!("hotkey \"{keys}\" sent");
    }
    sent
}

/// The frontmost app's bundle id (LaunchServices; no permission needed).
pub fn frontmost_bundle() -> Option<String> {
    let front = Command::new("/usr/bin/lsappinfo")
        .arg("front")
        .output()
        .ok()?;
    let asn = String::from_utf8_lossy(&front.stdout).trim().to_owned();
    let info = Command::new("/usr/bin/lsappinfo")
        .args(["info", "-only", "bundleid", &asn])
        .output()
        .ok()?;
    // "CFBundleIdentifier"="com.tinyspeck.slackmacgap"
    let text = String::from_utf8_lossy(&info.stdout).into_owned();
    let id = text.rsplit('=').next()?.trim().trim_matches('"').to_owned();
    (!id.is_empty() && id != "[ NULL ]").then_some(id)
}

/// Toggles mute in a call app: clicks its own Mute / Unmute menu item in the
/// background if it has one (Zoom), otherwise sends its shortcut with the app
/// briefly in front. Returns (worked, new state if known).
pub fn app_mute(mute: &AppMute) -> (bool, Option<bool>) {
    if let Some(pid) = crate::ax::pid_of(&mute.process)
        && let Some(now_muted) = crate::ax::press_mute_menu(pid)
    {
        log!(
            "{}: pressed its menu item, now {}",
            mute.process,
            if now_muted { "muted" } else { "live" }
        );
        return (true, Some(now_muted));
    }
    (send_mute_shortcut(mute), None)
}

/// Sends a call app's mute shortcut (bringing it to the front) and then
/// returns to the app that was in front before.
fn send_mute_shortcut(mute: &AppMute) -> bool {
    let previous = frontmost_bundle();
    let sent = press_hotkey(&mute.keys, &mute.app);
    if let Some(bundle) = previous {
        std::thread::sleep(Duration::from_millis(150)); // let the app take the keys
        let _ = quiet(Command::new("/usr/bin/open").args(["-b", &bundle])).status();
    }
    sent
}

/// A call app's mute state from its window, if it can be read.
pub fn probe_mute(process: &str) -> Option<bool> {
    crate::ax::pid_of(process).and_then(|pid| crate::ax::probe(pid).muted)
}

fn run_builtin(builtin: Builtin, ctx: &Context) -> bool {
    match builtin {
        Builtin::DisplaySleep => succeeded(
            Command::new("/usr/bin/pmset").arg("displaysleepnow"),
            "pmset",
        ),
        Builtin::LockScreen => lock_screen(),
        Builtin::PlayPause => macos::send_media_command(&ctx.media_control, Action::Toggle),
        Builtin::NextTrack => macos::send_media_command(&ctx.media_control, Action::Next),
        Builtin::PreviousTrack => macos::send_media_command(&ctx.media_control, Action::Prev),
        Builtin::VolumeUp => crate::volume::step(true).is_some(),
        Builtin::VolumeDown => crate::volume::step(false).is_some(),
        Builtin::MicMute => {
            let muted =
                matches!(crate::volume::read_with_input(), Some((_, Some(level))) if level == 0);
            set_mic_muted(!muted)
        }
        // Needs the device; the controller handles it (not allowed in multi-actions).
        Builtin::FocusToggle => true,
    }
}

/// Runs multi-action steps in order; stops at the first one that fails.
pub fn run_steps(steps: &[Step], ctx: &Context) -> bool {
    for (index, step) in steps.iter().enumerate() {
        let ok = match step {
            Step::Builtin { builtin } => run_builtin(*builtin, ctx),
            Step::Shortcut { name } => run_shortcut(name),
            Step::Open { target } => open(target),
            Step::Shell { command } => shell(command),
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

/// Runs a live value command (5 s limit) and returns its first non-empty line.
pub fn run_live(command: &str) -> String {
    let child = Command::new("/bin/zsh")
        .args(["-lc", command])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else {
        return "!".into();
    };
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() < LIVE_TIMEOUT => {
                std::thread::sleep(Duration::from_millis(50))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return "timeout".into();
            }
        }
    }
    let mut output = String::new();
    if let Some(mut stdout) = child.stdout.take() {
        use std::io::Read;
        let _ = stdout.read_to_string(&mut output);
    }
    first_line(&output)
}

pub const LIVE_TIMEOUT: Duration = Duration::from_secs(5);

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
        IconSource::App(target) => crate::appicon::render(target),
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

fn lock_screen() -> bool {
    // SACLockScreenImmediate is what the menu bar's "Lock Screen" calls.
    const SCRIPT: &str = "ObjC.import('Foundation');\
        $.NSBundle.bundleWithPath('/System/Library/PrivateFrameworks/login.framework').load;\
        ObjC.bindFunction('SACLockScreenImmediate', ['int', []]);\
        $.SACLockScreenImmediate();";
    succeeded(
        Command::new("/usr/bin/osascript").args(["-l", "JavaScript", "-e", SCRIPT]),
        "lock screen",
    )
}

struct ShortcutList {
    names: Vec<String>,
    read_at: Instant,
}

static SHORTCUTS: Mutex<Option<ShortcutList>> = Mutex::new(None);

pub fn shortcut_exists(name: &str) -> bool {
    let mut cache = SHORTCUTS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let stale = cache
        .as_ref()
        .is_none_or(|list| list.read_at.elapsed() >= SHORTCUT_CACHE);
    if stale {
        let names = Command::new("/usr/bin/shortcuts")
            .arg("list")
            .output()
            .map(|out| {
                String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        *cache = Some(ShortcutList {
            names,
            read_at: Instant::now(),
        });
    }
    cache
        .as_ref()
        .is_some_and(|list| list.names.iter().any(|n| n == name))
}

/// The user's Shortcuts, freshly listed.
pub fn shortcut_names() -> Vec<String> {
    let mut cache = SHORTCUTS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    *cache = None;
    drop(cache);
    shortcut_exists("");
    let cache = SHORTCUTS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let mut names = cache
        .as_ref()
        .map(|list| list.names.clone())
        .unwrap_or_default();
    names.sort_by_key(|name| name.to_lowercase());
    names
}

pub fn run_shortcut(name: &str) -> bool {
    if !shortcut_exists(name) {
        log!("shortcut \"{name}\" doesn't exist; skipped");
        return false;
    }
    succeeded(
        Command::new("/usr/bin/shortcuts").args(["run", name]),
        "shortcut",
    )
}

static MIC_LEVEL_BEFORE_MUTE: Mutex<Option<u8>> = Mutex::new(None);

pub fn set_mic_muted(muted: bool) -> bool {
    let mut saved = MIC_LEVEL_BEFORE_MUTE
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    if muted {
        if let Some((_, Some(level))) = crate::volume::read_with_input()
            && level > 0
        {
            *saved = Some(level);
        }
        crate::volume::set_input_level(0)
    } else {
        crate::volume::set_input_level(saved.take().unwrap_or(DEFAULT_MIC_LEVEL))
    }
}

fn applescript_string(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

pub fn notify(title: &str, body: &str) {
    let script = format!(
        "display notification {} with title {}",
        applescript_string(body),
        applescript_string(title)
    );
    let _ = quiet(Command::new("/usr/bin/osascript").args(["-e", &script])).status();
    let _ = quiet(Command::new("/usr/bin/afplay").arg("/System/Library/Sounds/Glass.aiff")).spawn();
}

pub fn open_config_app() {
    succeeded(
        Command::new("/usr/bin/open").args(["-b", CONFIG_APP_BUNDLE_ID]),
        "open config app",
    );
}

/// Mac local date, `YYYY-MM-DD`.
pub fn local_date() -> Option<String> {
    let out = Command::new("/bin/date").arg("+%F").output().ok()?;
    let date = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (date.len() == 10).then_some(date)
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
    fn open_targets() {
        assert_eq!(open_arguments("Slack"), vec!["-a", "Slack"]);
        assert_eq!(
            open_arguments("Microsoft Outlook"),
            vec!["-a", "Microsoft Outlook"]
        );
        assert_eq!(
            open_arguments("https://example.com"),
            vec!["https://example.com"]
        );
        assert_eq!(open_arguments("/Applications"), vec!["/Applications"]);
        let home = std::env::var("HOME").unwrap();
        assert_eq!(
            open_arguments("~/Downloads"),
            vec![format!("{home}/Downloads")]
        );
    }

    #[test]
    fn live_values_take_the_first_non_empty_line() {
        assert_eq!(first_line("\n  42%  \nmore"), "42%");
        assert_eq!(first_line(""), "—");
        assert_eq!(run_live("echo; echo hello; echo world"), "hello");
        assert_eq!(run_live("exit 3"), "—");
    }

    #[test]
    fn live_values_time_out() {
        let started = Instant::now();
        assert_eq!(run_live("sleep 30"), "timeout");
        assert!(started.elapsed() < LIVE_TIMEOUT + Duration::from_secs(2));
    }

    #[test]
    fn multi_actions_stop_at_the_first_failure() {
        let ctx = Context {
            media_control: PathBuf::from("/nonexistent"),
        };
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
        assert!(!run_steps(&steps, &ctx));
        assert!(!marker.exists(), "steps after a failure don't run");
        let steps = vec![Step::Shell {
            command: format!("touch {}", marker.display()),
        }];
        assert!(run_steps(&steps, &ctx));
        assert!(marker.exists());
        fs::remove_file(marker).unwrap();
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
    fn applescript_strings_are_escaped() {
        assert_eq!(
            applescript_string(r#"say "hi" \ bye"#),
            r#""say \"hi\" \\ bye""#
        );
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
