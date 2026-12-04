//! Now Playing and media keys via Homebrew's `media-control` (macOS 15.4+
//! no longer lets ordinary apps use MediaRemote directly); app names.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::thread;
use std::time::Duration;

use crate::log;
use crate::now_playing::{StreamLine, parse_line};
use crate::protocol::Action;

const MEDIA_CONTROL_CANDIDATES: &[&str] = &[
    "/opt/homebrew/bin/media-control",
    "/usr/local/bin/media-control",
];

fn find_media_control() -> Option<PathBuf> {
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

fn media_control() -> Option<&'static Path> {
    static PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
    PATH.get_or_init(find_media_control).as_deref()
}

/// Runs `media-control stream` on a thread for good, restarting it if it exits,
/// and hands each update to `sink` (which returns false to stop).
pub fn start_now_playing(sink: impl Fn(StreamLine) -> bool + Send + 'static) -> Result<(), String> {
    let media_control = media_control()
        .ok_or("media-control not found; install it with `brew install media-control`")?
        .to_path_buf();
    log!("Now Playing via {}", media_control.display());
    thread::spawn(move || {
        loop {
            match stream_once(&media_control, &sink) {
                Ok(true) => return,
                Ok(false) => log!("media-control stream ended; restarting"),
                Err(error) => log!("media-control stream failed: {error}; restarting"),
            }
            thread::sleep(Duration::from_secs(3));
        }
    });
    Ok(())
}

/// `Ok(true)` when the sink asked to stop.
fn stream_once(media_control: &Path, sink: &impl Fn(StreamLine) -> bool) -> std::io::Result<bool> {
    let mut child = Command::new(media_control)
        .args(["stream", "--no-diff", "--micros", "--debounce=150"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let stdout = child.stdout.take().expect("stdout is piped");
    for line in BufReader::new(stdout).lines() {
        if !sink(parse_line(&line?)) {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(true);
        }
    }
    let _ = child.wait();
    Ok(false)
}

/// Play/pause, next, previous for whatever is playing. Volume goes through
/// `volume_step`. `true` if media-control ran it.
pub fn media_command(action: Action) -> bool {
    let argument = match action {
        Action::Toggle => "toggle-play-pause",
        Action::Next => "next-track",
        Action::Prev => "previous-track",
        Action::VolUp | Action::VolDown => return false,
    };
    let Some(media_control) = media_control() else {
        return false;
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
