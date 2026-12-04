//! Opening things, running commands, display and session, Shortcuts,
//! notifications, switching apps.

use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::log;

pub const CONFIG_APP_BUNDLE_ID: &str = "dev.buihie.deskscreen.config";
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

/// How `open` is called for a target: a URL, a path, or an app name.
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

pub fn open(target: &str) -> bool {
    succeeded(
        Command::new("/usr/bin/open").args(open_arguments(target)),
        "open",
    )
}

/// `/bin/zsh -lc <command>`; true on exit code 0.
pub fn shell(command: &str) -> bool {
    succeeded(
        Command::new("/bin/zsh").args(["-lc", command]),
        "shell action",
    )
}

/// Runs a command and returns its output, or `None` on timeout / failure to start.
pub fn shell_output(command: &str, timeout: Duration) -> Option<String> {
    let mut child = Command::new("/bin/zsh")
        .args(["-lc", command])
        .stdin(Stdio::null())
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

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGMainDisplayID() -> u32;
    fn CGDisplayIsAsleep(display: u32) -> i32;
}

pub fn display_asleep() -> bool {
    // SAFETY: both are thread-safe CoreGraphics queries with no preconditions.
    unsafe { CGDisplayIsAsleep(CGMainDisplayID()) != 0 }
}

pub fn display_sleep() -> bool {
    succeeded(
        Command::new("/usr/bin/pmset").arg("displaysleepnow"),
        "pmset",
    )
}

pub fn lock_screen() -> bool {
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

fn shortcut_list(fresh: bool) -> Vec<String> {
    let mut cache = SHORTCUTS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let stale = fresh
        || cache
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
        .map(|list| list.names.clone())
        .unwrap_or_default()
}

/// The user's Shortcuts, freshly listed and sorted.
pub fn shortcut_names() -> Vec<String> {
    let mut names = shortcut_list(true);
    names.sort_by_key(|name| name.to_lowercase());
    names
}

pub fn run_shortcut(name: &str) -> bool {
    if !shortcut_list(false).iter().any(|n| n == name) {
        log!("shortcut \"{name}\" doesn't exist; skipped");
        return false;
    }
    succeeded(
        Command::new("/usr/bin/shortcuts").args(["run", name]),
        "shortcut",
    )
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

/// The frontmost app's bundle id (LaunchServices; no permission needed).
pub fn frontmost_app() -> Option<String> {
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

/// Brings back an app returned by `frontmost_app`.
pub fn activate_app(id: &str) {
    let _ = quiet(Command::new("/usr/bin/open").args(["-b", id])).status();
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
    fn shell_output_and_timeout() {
        assert_eq!(
            shell_output("echo hi", Duration::from_secs(5)).as_deref(),
            Some("hi\n")
        );
        let started = Instant::now();
        assert_eq!(shell_output("sleep 30", Duration::from_millis(300)), None);
        assert!(started.elapsed() < Duration::from_secs(3));
    }
}
