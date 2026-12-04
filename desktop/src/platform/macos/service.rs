//! Start at login: a per-user LaunchAgent that opens Deskscreen in the
//! background (tray only). Quitting from the menu bar keeps it quit until the
//! next login; a crash restarts it.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const LABEL: &str = "dev.buihie.deskscreen";
/// The agent of the old separate bridge (before the single app).
const OLD_LABEL: &str = "dev.buihie.deskscreen.bridge";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    pub support_dir: PathBuf,
    /// The program the agent starts (inside Deskscreen.app).
    pub executable: PathBuf,
    pub launch_agent: PathBuf,
    pub log_file: PathBuf,
}

impl Paths {
    pub fn for_home(home: &Path, executable: PathBuf) -> Self {
        Self {
            support_dir: home.join("Library/Application Support/deskscreen"),
            executable,
            launch_agent: home.join(format!("Library/LaunchAgents/{LABEL}.plist")),
            log_file: home.join("Library/Logs/deskscreen/deskscreen.log"),
        }
    }

    pub fn current() -> io::Result<Self> {
        let home = std::env::var_os("HOME").ok_or_else(|| io::Error::other("HOME is not set"))?;
        Ok(Self::for_home(Path::new(&home), std::env::current_exe()?))
    }
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub fn render_plist(paths: &Paths) -> String {
    let exe = xml_escape(&paths.executable.to_string_lossy());
    let dir = xml_escape(&paths.support_dir.to_string_lossy());
    let log = xml_escape(&paths.log_file.to_string_lossy());
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{LABEL}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{exe}</string>
    <string>--background</string>
  </array>
  <key>WorkingDirectory</key>
  <string>{dir}</string>
  <key>EnvironmentVariables</key>
  <dict>
    <key>PATH</key>
    <string>/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin</string>
  </dict>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <dict>
    <key>SuccessfulExit</key>
    <false/>
  </dict>
  <key>LimitLoadToSessionType</key>
  <string>Aqua</string>
  <key>ThrottleInterval</key>
  <integer>10</integer>
  <key>ProcessType</key>
  <string>Interactive</string>
  <key>StandardOutPath</key>
  <string>{log}</string>
  <key>StandardErrorPath</key>
  <string>{log}</string>
</dict>
</plist>
"#
    )
}

fn domain() -> io::Result<String> {
    let output = Command::new("/usr/bin/id").arg("-u").output()?;
    Ok(format!(
        "gui/{}",
        String::from_utf8_lossy(&output.stdout).trim()
    ))
}

fn bootout(plist: &Path) -> io::Result<()> {
    // Fails harmlessly when the agent isn't loaded.
    let _ = Command::new("/bin/launchctl")
        .args(["bootout", &domain()?, &plist.to_string_lossy()])
        .output();
    Ok(())
}

/// Removes the old separate bridge: its agent and its copied binary.
fn remove_old_bridge(paths: &Paths) -> io::Result<()> {
    let old = paths
        .launch_agent
        .with_file_name(format!("{OLD_LABEL}.plist"));
    if old.exists() {
        bootout(&old)?;
        fs::remove_file(&old)?;
    }
    for name in ["deskscreen-bridge", "bridge.sock"] {
        let _ = fs::remove_file(paths.support_dir.join(name));
    }
    Ok(())
}

/// Writes the agent. `start`: also start it now (it stays running).
pub fn install(paths: &Paths, start: bool) -> io::Result<()> {
    fs::create_dir_all(&paths.support_dir)?;
    fs::create_dir_all(paths.log_file.parent().expect("log file has a parent"))?;
    fs::create_dir_all(paths.launch_agent.parent().expect("agent has a parent"))?;
    remove_old_bridge(paths)?;
    if start {
        bootout(&paths.launch_agent)?;
    }
    // (Without `start`, unloading would quit us if we're the agent's process.)
    fs::write(&paths.launch_agent, render_plist(paths))?;
    if start {
        let status = Command::new("/bin/launchctl")
            .args([
                "bootstrap",
                &domain()?,
                &paths.launch_agent.to_string_lossy(),
            ])
            .status()?;
        if !status.success() {
            return Err(io::Error::other(format!(
                "launchctl bootstrap failed: {status}"
            )));
        }
    }
    Ok(())
}

pub fn uninstall(paths: &Paths) -> io::Result<()> {
    remove_old_bridge(paths)?;
    bootout(&paths.launch_agent)?;
    match fs::remove_file(&paths.launch_agent) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Starts Deskscreen at login (in the background) and starts it now.
pub fn install_service() -> io::Result<PathBuf> {
    let paths = Paths::current()?;
    install(&paths, true)?;
    Ok(paths.log_file)
}

pub fn uninstall_service() -> io::Result<()> {
    uninstall(&Paths::current()?)
}

/// Whether Deskscreen starts at login (from this copy of the app).
pub fn starts_at_login() -> bool {
    Paths::current().is_ok_and(|paths| {
        fs::read_to_string(&paths.launch_agent).is_ok_and(|plist| plist == render_plist(&paths))
    })
}

/// Turns start-at-login on or off without starting a second copy now.
pub fn set_starts_at_login(on: bool) -> io::Result<()> {
    let paths = Paths::current()?;
    if on {
        // Loading the agent now would start a second copy; it takes effect at login.
        install(&paths, false)
    } else {
        // Unloading would quit us (we may be the agent's process): just remove it.
        match fs::remove_file(&paths.launch_agent) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plist_opens_the_app_in_the_background_with_homebrew_on_path() {
        let exe = PathBuf::from("/Users/me/Applications/Deskscreen.app/Contents/MacOS/Deskscreen");
        let paths = Paths::for_home(Path::new("/Users/me"), exe);
        let plist = render_plist(&paths);
        assert!(plist.contains("<string>dev.buihie.deskscreen</string>"));
        assert!(plist.contains(
            "<string>/Users/me/Applications/Deskscreen.app/Contents/MacOS/Deskscreen</string>\n    <string>--background</string>"
        ));
        assert!(plist.contains("/opt/homebrew/bin"));
        assert!(
            plist.contains("<string>/Users/me/Library/Logs/deskscreen/deskscreen.log</string>")
        );
        // Quit from the menu bar stays quit; a crash restarts.
        assert!(plist.contains("<key>SuccessfulExit</key>\n    <false/>"));
    }
}
