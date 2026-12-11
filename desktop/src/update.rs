//! Updating Deskscreen itself from GitHub Releases: check at launch and every
//! 6 hours, download the build for this computer in the background, verify it
//! against the release's SHA256SUMS, then install it when asked ("Restart
//! now") or, with "Install automatically", while the computer is locked or idle.
//!
//! Testing: `DESKSCREEN_UPDATE_FEED=/some/folder` points the updater at a
//! folder that mimics a release (`release.json` as GitHub's API returns it,
//! with local file paths as download URLs); `DESKSCREEN_UPDATE_AWAY=1` lets
//! "Install automatically" go ahead without waiting for the computer to be idle.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::config::Updates;
use crate::flash::is_older;
use crate::log;
use crate::platform as os;

pub const REPO: &str = "hiepcs/esp32-deskscreen";
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
const CHECK_EVERY: Duration = Duration::from_secs(6 * 3600);
/// "Idle" for automatic installs: no keyboard or mouse for this long.
const IDLE_FOR_INSTALL_SECS: u64 = 15 * 60;

/// The release file for this computer.
pub fn asset_name() -> &'static str {
    if cfg!(windows) {
        "Deskscreen-Setup.exe"
    } else {
        "Deskscreen-macos.zip"
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub page: String,
    /// Download URL (or local path) of this computer's build.
    pub asset: String,
    pub sums: Option<String>,
}

/// A newer release than `current` from the latest release's JSON, with this
/// computer's build in it.
pub fn newer_release(json: &serde_json::Value, current: &str, asset: &str) -> Option<Release> {
    if json.get("draft").and_then(|v| v.as_bool()) == Some(true)
        || json.get("prerelease").and_then(|v| v.as_bool()) == Some(true)
    {
        return None;
    }
    let version = json
        .get("tag_name")?
        .as_str()?
        .trim_start_matches('v')
        .to_owned();
    if !is_older(current, &version) {
        return None;
    }
    let url_of = |name: &str| {
        json.get("assets")?.as_array()?.iter().find_map(|a| {
            (a.get("name")?.as_str()? == name)
                .then(|| a.get("browser_download_url")?.as_str().map(str::to_owned))?
        })
    };
    Some(Release {
        page: json.get("html_url").and_then(|v| v.as_str()).map_or_else(
            || format!("https://github.com/{REPO}/releases/latest"),
            str::to_owned,
        ),
        asset: url_of(asset)?,
        sums: url_of("SHA256SUMS"),
        version,
    })
}

/// The checksum listed for `name` in a SHA256SUMS file (`<hex>  <name>`).
pub fn listed_sum(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let sum = parts.next()?;
        let file = parts.next()?.trim_start_matches('*');
        (file == name && sum.len() == 64).then(|| sum.to_ascii_lowercase())
    })
}

#[derive(Debug, Clone, PartialEq)]
pub enum State {
    Idle,
    Checking,
    UpToDate,
    Downloading {
        version: String,
        progress: f32,
    },
    /// Downloaded and verified; installs on "Restart now".
    Ready {
        version: String,
    },
    Installing {
        version: String,
    },
    Failed(String),
}

#[derive(Clone)]
pub struct Updater {
    state: Arc<Mutex<State>>,
    page: Arc<Mutex<Option<String>>>,
    commands: Sender<Command>,
}

enum Command {
    CheckNow,
    InstallNow,
}

impl Updater {
    pub fn state(&self) -> State {
        self.state.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// The release page of the update on offer.
    pub fn page(&self) -> Option<String> {
        self.page.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub fn check_now(&self) {
        let _ = self.commands.send(Command::CheckNow);
    }

    pub fn install_now(&self) {
        let _ = self.commands.send(Command::InstallNow);
    }
}

fn agent() -> ureq::Agent {
    // The system's TLS (Security.framework / SChannel): no extra C to build.
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_connect(Some(Duration::from_secs(15)))
        .build()
        .new_agent()
}

fn feed_dir() -> Option<PathBuf> {
    std::env::var_os("DESKSCREEN_UPDATE_FEED").map(PathBuf::from)
}

fn latest_json() -> Result<serde_json::Value, String> {
    if let Some(dir) = feed_dir() {
        let text = std::fs::read_to_string(dir.join("release.json")).map_err(|e| e.to_string())?;
        return serde_json::from_str(&text).map_err(|e| e.to_string());
    }
    let mut response = agent()
        .get(&format!(
            "https://api.github.com/repos/{REPO}/releases/latest"
        ))
        .header("Accept", "application/vnd.github+json")
        .header(
            "User-Agent",
            concat!("deskscreen/", env!("CARGO_PKG_VERSION")),
        )
        .call()
        .map_err(|e| e.to_string())?;
    response.body_mut().read_json().map_err(|e| e.to_string())
}

/// Copies `url` (https or a local path) to `out`, reporting 0–1 progress.
fn download(url: &str, out: &Path, progress: &dyn Fn(f32)) -> Result<(), String> {
    let mut file = std::fs::File::create(out).map_err(|e| e.to_string())?;
    let (mut reader, total): (Box<dyn Read>, Option<u64>) = if url.starts_with("https://") {
        let response = agent()
            .get(url)
            .header(
                "User-Agent",
                concat!("deskscreen/", env!("CARGO_PKG_VERSION")),
            )
            .call()
            .map_err(|e| e.to_string())?;
        let total = response
            .headers()
            .get("content-length")
            .and_then(|v| v.to_str().ok()?.parse().ok());
        (Box::new(response.into_body().into_reader()), total)
    } else {
        let source = std::fs::File::open(url).map_err(|e| format!("{url}: {e}"))?;
        let total = source.metadata().ok().map(|m| m.len());
        (Box::new(source), total)
    };
    let mut buffer = vec![0u8; 64 * 1024];
    let mut done = 0u64;
    loop {
        let n = reader.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        file.write_all(&buffer[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        if let Some(total) = total.filter(|t| *t > 0) {
            progress((done as f32 / total as f32).min(1.0));
        }
    }
    Ok(())
}

fn read_text(url: &str) -> Result<String, String> {
    if !url.starts_with("https://") {
        return std::fs::read_to_string(url).map_err(|e| e.to_string());
    }
    agent()
        .get(url)
        .header(
            "User-Agent",
            concat!("deskscreen/", env!("CARGO_PKG_VERSION")),
        )
        .call()
        .map_err(|e| e.to_string())?
        .body_mut()
        .read_to_string()
        .map_err(|e| e.to_string())
}

pub fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

fn staging_dir() -> PathBuf {
    os::support_dir().join("updates")
}

struct Worker {
    state: Arc<Mutex<State>>,
    page: Arc<Mutex<Option<String>>>,
    settings: Box<dyn Fn() -> Updates + Send>,
    /// Downloaded and verified: (version, file).
    ready: Option<(String, PathBuf)>,
}

impl Worker {
    fn set(&self, state: State) {
        *self.state.lock().unwrap_or_else(|p| p.into_inner()) = state;
    }

    fn check(&mut self) {
        let settings = (self.settings)();
        self.set(State::Checking);
        let release = match latest_json() {
            Ok(json) => newer_release(&json, CURRENT, asset_name()),
            Err(error) => {
                log!("update check failed: {error}");
                self.set(State::Failed(format!("couldn't check: {error}")));
                return;
            }
        };
        let Some(release) = release.filter(|r| r.version != settings.skip) else {
            *self.page.lock().unwrap_or_else(|p| p.into_inner()) = None;
            self.set(State::UpToDate);
            return;
        };
        *self.page.lock().unwrap_or_else(|p| p.into_inner()) = Some(release.page.clone());
        if self
            .ready
            .as_ref()
            .is_some_and(|(v, _)| *v == release.version)
        {
            self.set(State::Ready {
                version: release.version,
            });
            return;
        }
        log!("Deskscreen {} is available; downloading", release.version);
        match self.fetch(&release) {
            Ok(file) => {
                log!("Deskscreen {} downloaded and verified", release.version);
                self.ready = Some((release.version.clone(), file));
                self.set(State::Ready {
                    version: release.version,
                });
            }
            Err(error) => {
                log!("update download failed: {error}");
                self.set(State::Failed(error));
            }
        }
    }

    fn fetch(&self, release: &Release) -> Result<PathBuf, String> {
        let dir = staging_dir();
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let file = dir.join(asset_name());
        let state = self.state.clone();
        let version = release.version.clone();
        self.set(State::Downloading {
            version: version.clone(),
            progress: 0.0,
        });
        download(&release.asset, &file, &move |progress| {
            *state.lock().unwrap_or_else(|p| p.into_inner()) = State::Downloading {
                version: version.clone(),
                progress,
            };
        })?;
        let sums = release
            .sums
            .as_deref()
            .ok_or("the release has no SHA256SUMS, so the download can't be checked")?;
        let expected = listed_sum(&read_text(sums)?, asset_name())
            .ok_or_else(|| format!("SHA256SUMS doesn't list {}", asset_name()))?;
        let actual = sha256_file(&file)?;
        if actual != expected {
            let _ = std::fs::remove_file(&file);
            return Err("the download doesn't match its checksum".into());
        }
        Ok(file)
    }

    fn install(&mut self) {
        let Some((version, file)) = self.ready.clone() else {
            return;
        };
        self.set(State::Installing {
            version: version.clone(),
        });
        log!("installing Deskscreen {version}");
        match os::install_update(&file) {
            // The new version starts once this one leaves.
            Ok(code) => std::process::exit(code),
            Err(error) => {
                log!("update install failed: {error}");
                self.ready = None;
                self.set(State::Failed(format!("couldn't install: {error}")));
            }
        }
    }

    /// Automatic installs wait until nobody is using the computer.
    fn away() -> bool {
        // Testing: DESKSCREEN_UPDATE_AWAY=1 pretends nobody is at the computer.
        std::env::var_os("DESKSCREEN_UPDATE_AWAY").is_some()
            || os::session_locked()
            || os::idle_seconds() >= IDLE_FOR_INSTALL_SECS
    }

    fn run(mut self, commands: Receiver<Command>) {
        let mut last_check: Option<Instant> = None;
        // Let the app settle (and the window appear) first.
        let mut wait = Duration::from_secs(20);
        loop {
            match commands.recv_timeout(wait) {
                Ok(Command::CheckNow) => {
                    self.check();
                    last_check = Some(Instant::now());
                }
                Ok(Command::InstallNow) => self.install(),
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            wait = Duration::from_secs(60);
            let settings = (self.settings)();
            if settings.check && last_check.is_none_or(|at| at.elapsed() >= CHECK_EVERY) {
                self.check();
                last_check = Some(Instant::now());
            }
            if settings.auto_install && self.ready.is_some() && Self::away() {
                self.install();
            }
        }
    }
}

/// Starts the updater. `settings` reads the current `[updates]` config.
pub fn start(settings: impl Fn() -> Updates + Send + 'static) -> Updater {
    let (commands, inbox) = mpsc::channel();
    let updater = Updater {
        state: Arc::new(Mutex::new(State::Idle)),
        page: Arc::new(Mutex::new(None)),
        commands,
    };
    let worker = Worker {
        state: updater.state.clone(),
        page: updater.page.clone(),
        settings: Box::new(settings),
        ready: None,
    };
    std::thread::spawn(move || worker.run(inbox));
    updater
}

/// Set by an update that the window should show once the new version starts.
pub fn show_window_marker() -> PathBuf {
    os::support_dir().join(".show-after-update")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn release(tag: &str) -> serde_json::Value {
        json!({
            "tag_name": tag, "html_url": "https://example/r", "draft": false, "prerelease": false,
            "assets": [
                {"name": "Deskscreen-macos.zip", "browser_download_url": "https://example/mac.zip"},
                {"name": "Deskscreen-Setup.exe", "browser_download_url": "https://example/setup.exe"},
                {"name": "SHA256SUMS", "browser_download_url": "https://example/sums"}
            ]
        })
    }

    #[test]
    fn only_newer_published_releases_with_this_computers_build() {
        let r = newer_release(&release("v0.4.0"), "0.3.1", "Deskscreen-macos.zip").unwrap();
        assert_eq!(r.version, "0.4.0");
        assert_eq!(r.asset, "https://example/mac.zip");
        assert_eq!(r.sums.as_deref(), Some("https://example/sums"));
        assert_eq!(
            newer_release(&release("v0.4.0"), "0.4.0", "Deskscreen-macos.zip"),
            None
        );
        assert_eq!(
            newer_release(&release("v0.4.0"), "0.3.1", "Other.zip"),
            None
        );
        let mut pre = release("v9.0.0");
        pre["prerelease"] = json!(true);
        assert_eq!(newer_release(&pre, "0.3.1", "Deskscreen-macos.zip"), None);
        assert_eq!(
            newer_release(&json!({"message": "Not Found"}), "0.3.1", "x"),
            None
        );
    }

    #[test]
    fn reads_checksums() {
        let sums = format!(
            "{}  Deskscreen-macos.zip\n{} *Deskscreen-Setup.exe\n",
            "a".repeat(64),
            "B".repeat(64)
        );
        assert_eq!(
            listed_sum(&sums, "Deskscreen-macos.zip"),
            Some("a".repeat(64))
        );
        assert_eq!(
            listed_sum(&sums, "Deskscreen-Setup.exe"),
            Some("b".repeat(64))
        );
        assert_eq!(listed_sum(&sums, "install.sh"), None);
    }

    #[test]
    fn hashes_files() {
        let path = std::env::temp_dir().join(format!("deskscreen-sha-{}", std::process::id()));
        std::fs::write(&path, b"abc").unwrap();
        assert_eq!(
            sha256_file(&path).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        std::fs::remove_file(&path).unwrap();
    }
}
