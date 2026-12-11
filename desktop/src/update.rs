//! "A new Deskscreen is available": checks GitHub Releases at launch and once
//! a day. Nothing is downloaded or installed automatically.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::flash::is_older;
use crate::log;

pub const REPO: &str = "hiepcs/esp32-deskscreen";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Available {
    pub version: String,
    /// The release page.
    pub url: String,
}

pub type Shared = Arc<Mutex<Option<Available>>>;

/// From the latest release's JSON: a newer version than `current`, if any.
pub fn newer_release(json: &serde_json::Value, current: &str) -> Option<Available> {
    if json.get("draft").and_then(|v| v.as_bool()) == Some(true)
        || json.get("prerelease").and_then(|v| v.as_bool()) == Some(true)
    {
        return None;
    }
    let tag = json.get("tag_name")?.as_str()?;
    let version = tag.trim_start_matches('v');
    is_older(current, version).then(|| Available {
        version: version.to_owned(),
        url: json.get("html_url").and_then(|v| v.as_str()).map_or_else(
            || format!("https://github.com/{REPO}/releases/latest"),
            str::to_owned,
        ),
    })
}

fn check() -> Option<Available> {
    // The system's TLS (Security.framework / SChannel): no extra C to build.
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .build();
    let agent = ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_global(Some(Duration::from_secs(15)))
        .build()
        .new_agent();
    let mut response = agent
        .get(&format!(
            "https://api.github.com/repos/{REPO}/releases/latest"
        ))
        .header("Accept", "application/vnd.github+json")
        .header(
            "User-Agent",
            concat!("deskscreen/", env!("CARGO_PKG_VERSION")),
        )
        .call()
        .ok()?;
    let json: serde_json::Value = response.body_mut().read_json().ok()?;
    newer_release(&json, env!("CARGO_PKG_VERSION"))
}

/// Checks in the background, 30 s after launch and then daily.
pub fn start() -> Shared {
    let shared: Shared = Arc::new(Mutex::new(None));
    let slot = shared.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(30));
        loop {
            if let Some(available) = check() {
                log!("Deskscreen {} is available", available.version);
                *slot.lock().unwrap_or_else(|p| p.into_inner()) = Some(available);
            }
            std::thread::sleep(Duration::from_secs(24 * 3600));
        }
    });
    shared
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_newer_published_releases() {
        let release = json!({"tag_name": "v0.4.0", "html_url": "https://example/r", "draft": false, "prerelease": false});
        assert_eq!(
            newer_release(&release, "0.3.0"),
            Some(Available {
                version: "0.4.0".into(),
                url: "https://example/r".into()
            })
        );
        assert_eq!(newer_release(&release, "0.4.0"), None);
        assert_eq!(
            newer_release(&json!({"tag_name": "v9.0.0", "prerelease": true}), "0.3.0"),
            None
        );
        assert_eq!(
            newer_release(&json!({"message": "Not Found"}), "0.3.0"),
            None
        );
    }
}
