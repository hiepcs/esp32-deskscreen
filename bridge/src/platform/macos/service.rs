//! Start at login: a per-user LaunchAgent running a copy of this binary.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const LABEL: &str = "dev.buihie.deskscreen.bridge";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    pub support_dir: PathBuf,
    pub executable: PathBuf,
    pub launch_agent: PathBuf,
    pub log_file: PathBuf,
}

impl Paths {
    pub fn for_home(home: &Path) -> Self {
        let support_dir = home.join("Library/Application Support/deskscreen");
        Self {
            executable: support_dir.join("deskscreen-bridge"),
            launch_agent: home.join(format!("Library/LaunchAgents/{LABEL}.plist")),
            log_file: home.join("Library/Logs/deskscreen/bridge.log"),
            support_dir,
        }
    }

    pub fn current() -> io::Result<Self> {
        let home = std::env::var_os("HOME").ok_or_else(|| io::Error::other("HOME is not set"))?;
        Ok(Self::for_home(Path::new(&home)))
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
    <string>run</string>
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
  <true/>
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

fn uid() -> io::Result<String> {
    let output = Command::new("/usr/bin/id").arg("-u").output()?;
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn bootout(paths: &Paths) -> io::Result<()> {
    let domain = format!("gui/{}", uid()?);
    // Fails harmlessly when the agent isn't loaded.
    let _ = Command::new("/bin/launchctl")
        .args(["bootout", &domain, &paths.launch_agent.to_string_lossy()])
        .output();
    Ok(())
}

pub fn install(paths: &Paths) -> io::Result<()> {
    let source = std::env::current_exe()?;
    fs::create_dir_all(&paths.support_dir)?;
    fs::create_dir_all(paths.log_file.parent().expect("log file has a parent"))?;
    fs::create_dir_all(paths.launch_agent.parent().expect("agent has a parent"))?;
    bootout(paths)?;
    if source != paths.executable {
        // Copy to a temp name then rename so a running copy is never half-written.
        let staged = paths.executable.with_extension("new");
        fs::copy(&source, &staged)?;
        fs::rename(&staged, &paths.executable)?;
    }
    fs::write(&paths.launch_agent, render_plist(paths))?;
    let status = Command::new("/bin/launchctl")
        .args([
            "bootstrap",
            &format!("gui/{}", uid()?),
            &paths.launch_agent.to_string_lossy(),
        ])
        .status()?;
    if !status.success() {
        return Err(io::Error::other(format!(
            "launchctl bootstrap failed: {status}"
        )));
    }
    Ok(())
}

pub fn uninstall(paths: &Paths) -> io::Result<()> {
    bootout(paths)?;
    for path in [&paths.launch_agent, &paths.executable] {
        match fs::remove_file(path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    let _ = fs::remove_dir(&paths.support_dir);
    Ok(())
}

/// Copies this binary to the support folder and starts it at login.
pub fn install_service() -> io::Result<PathBuf> {
    let paths = Paths::current()?;
    install(&paths)?;
    Ok(paths.log_file)
}

pub fn uninstall_service() -> io::Result<()> {
    uninstall(&Paths::current()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plist_runs_the_installed_copy_with_homebrew_on_path() {
        let paths = Paths::for_home(Path::new("/Users/me"));
        let plist = render_plist(&paths);
        assert!(plist.contains("<string>dev.buihie.deskscreen.bridge</string>"));
        assert!(plist.contains(
            "<string>/Users/me/Library/Application Support/deskscreen/deskscreen-bridge</string>\n    <string>run</string>"
        ));
        assert!(plist.contains("/opt/homebrew/bin"));
        assert!(plist.contains("<string>/Users/me/Library/Logs/deskscreen/bridge.log</string>"));
        assert!(plist.contains("<key>KeepAlive</key>\n  <true/>"));
    }
}
