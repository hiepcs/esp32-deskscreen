//! Side effects on the Mac: Now Playing stream and commands via `media-control`,
//! display sleep, app names.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::Duration;

use crate::log;
use crate::now_playing::{StreamLine, parse_line};
use crate::protocol::Action;

const MEDIA_CONTROL_CANDIDATES: &[&str] = &[
    "/opt/homebrew/bin/media-control",
    "/usr/local/bin/media-control",
];

pub fn media_control_path() -> Option<PathBuf> {
    MEDIA_CONTROL_CANDIDATES
        .iter()
        .map(PathBuf::from)
        .find(|path| path.exists())
        .or_else(|| {
            std::env::var_os("PATH").and_then(|paths| {
                std::env::split_paths(&paths)
                    .map(|dir| dir.join("media-control"))
                    .find(|path| path.exists())
            })
        })
}

/// Run `media-control stream` forever, restarting it if it exits, and send each
/// update to `sink`. `None` = no now-playing app.
pub fn spawn_now_playing_stream<T: Send + 'static>(
    media_control: PathBuf,
    sink: Sender<T>,
    wrap: fn(StreamLine) -> Option<T>,
) {
    thread::spawn(move || {
        loop {
            match stream_once(&media_control, &sink, wrap) {
                Ok(()) => log!("media-control stream ended; restarting"),
                Err(error) => log!("media-control stream failed: {error}; restarting"),
            }
            thread::sleep(Duration::from_secs(3));
        }
    });
}

fn stream_once<T>(
    media_control: &Path,
    sink: &Sender<T>,
    wrap: fn(StreamLine) -> Option<T>,
) -> std::io::Result<()> {
    let mut child = Command::new(media_control)
        .args(["stream", "--no-diff", "--micros", "--debounce=150"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let stdout = child.stdout.take().expect("stdout is piped");
    for line in BufReader::new(stdout).lines() {
        let line = line?;
        if let Some(event) = wrap(parse_line(&line))
            && sink.send(event).is_err()
        {
            let _ = child.kill();
            break;
        }
    }
    let _ = child.wait();
    Ok(())
}

/// `true` if media-control ran it.
pub fn send_media_command(media_control: &Path, action: Action) -> bool {
    let argument = match action {
        Action::Toggle => "toggle-play-pause",
        Action::Next => "next-track",
        Action::Prev => "previous-track",
        Action::VolUp | Action::VolDown => return false,
    };
    match Command::new(media_control)
        .arg(argument)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
    {
        Ok(status) if status.success() => true,
        Ok(status) => {
            log!("media-control {argument} exited with {status}");
            false
        }
        Err(error) => {
            log!("media-control {argument} failed: {error}");
            false
        }
    }
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGMainDisplayID() -> u32;
    fn CGDisplayIsAsleep(display: u32) -> i32;
}

pub fn main_display_asleep() -> bool {
    // SAFETY: both are thread-safe CoreGraphics queries with no preconditions.
    unsafe { CGDisplayIsAsleep(CGMainDisplayID()) != 0 }
}

/// Bundle id → display name, looked up once with Spotlight.
#[derive(Default)]
pub struct AppNames {
    cache: HashMap<String, String>,
}

impl AppNames {
    pub fn name(&mut self, bundle_id: &str) -> String {
        if bundle_id.is_empty() {
            return String::new();
        }
        if let Some(name) = self.cache.get(bundle_id) {
            return name.clone();
        }
        let name = lookup_app_name(bundle_id).unwrap_or_else(|| fallback_name(bundle_id));
        self.cache.insert(bundle_id.to_owned(), name.clone());
        name
    }
}

fn lookup_app_name(bundle_id: &str) -> Option<String> {
    if !bundle_id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    {
        return None;
    }
    let output = Command::new("/usr/bin/mdfind")
        .arg(format!("kMDItemCFBundleIdentifier == '{bundle_id}'"))
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let path = text.lines().find(|line| line.ends_with(".app"))?;
    Path::new(path)
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
}

/// `com.spotify.client` → `Spotify`, `streaming.octave.mac` → `Octave`.
pub fn fallback_name(bundle_id: &str) -> String {
    const GENERIC: &[&str] = &[
        "com",
        "org",
        "net",
        "app",
        "mac",
        "macos",
        "client",
        "desktop",
        "streaming",
        "apple",
        "www",
    ];
    let word = bundle_id
        .split('.')
        .rev()
        .find(|part| !part.is_empty() && !GENERIC.contains(&part.to_ascii_lowercase().as_str()))
        .unwrap_or(bundle_id);
    let mut chars = word.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_names_are_readable() {
        assert_eq!(fallback_name("com.spotify.client"), "Spotify");
        assert_eq!(fallback_name("streaming.octave.mac"), "Octave");
        assert_eq!(fallback_name("com.apple.Music"), "Music");
    }
}
