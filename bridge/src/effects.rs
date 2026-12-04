//! Executes `controller::Effect`s on the Mac.

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::config::{ActionKind, Builtin};
use crate::log;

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

/// Runs a quick action to completion. Call on a worker thread.
pub fn run_action(kind: &ActionKind) -> bool {
    match kind {
        ActionKind::Open { target } => succeeded(
            Command::new("/usr/bin/open").args(open_arguments(target)),
            "open",
        ),
        ActionKind::Shortcut { name } => run_shortcut(name),
        ActionKind::Shell { command } => succeeded(
            Command::new("/bin/zsh").args(["-lc", command]),
            "shell action",
        ),
        ActionKind::Builtin {
            builtin: Builtin::DisplaySleep,
        } => succeeded(
            Command::new("/usr/bin/pmset").arg("displaysleepnow"),
            "pmset",
        ),
        ActionKind::Builtin {
            builtin: Builtin::LockScreen,
        } => lock_screen(),
        // Handled by the controller without a process.
        ActionKind::Builtin { .. } => true,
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
