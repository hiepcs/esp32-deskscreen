//! System output volume through `osascript`.

use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VolumeReading {
    /// 0–100, `None` when the output device has no software volume.
    pub level: Option<u8>,
    pub muted: bool,
}

/// macOS volume keys move in 1/16 steps.
pub const STEP: f64 = 100.0 / 16.0;

/// Parse `get volume settings` output, e.g.
/// `output volume:44, input volume:50, alert volume:100, output muted:false`.
pub fn parse_settings(text: &str) -> Option<VolumeReading> {
    let mut level = None;
    let mut muted = None;
    let mut saw_level = false;
    for part in text.trim().split(", ") {
        let (key, value) = part.split_once(':')?;
        match key {
            "output volume" => {
                saw_level = true;
                level = value.parse::<u8>().ok().map(|v| v.min(100));
            }
            "output muted" => muted = Some(value == "true"),
            _ => {}
        }
    }
    saw_level.then_some(VolumeReading {
        level,
        muted: muted.unwrap_or(false),
    })
}

/// Next level after one step up or down, snapped to the 1/16 grid like the
/// keyboard volume keys.
pub fn stepped(level: u8, up: bool) -> u8 {
    let steps = (f64::from(level) / STEP).round();
    let next = if up { steps + 1.0 } else { steps - 1.0 };
    (next.clamp(0.0, 16.0) * STEP).round() as u8
}

pub fn read() -> Option<VolumeReading> {
    let output = Command::new("/usr/bin/osascript")
        .args(["-e", "get volume settings"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_settings(&String::from_utf8_lossy(&output.stdout))
}

pub fn step(up: bool) -> Option<VolumeReading> {
    let current = read()?;
    let level = current.level?;
    let next = stepped(level, up);
    // Raising the volume while muted should unmute, as the keyboard keys do.
    let script = if up {
        format!("set volume output volume {next} without output muted")
    } else {
        format!("set volume output volume {next}")
    };
    Command::new("/usr/bin/osascript")
        .args(["-e", &script])
        .status()
        .ok()?;
    read()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_normal_settings() {
        assert_eq!(
            parse_settings(
                "output volume:44, input volume:50, alert volume:100, output muted:false\n"
            ),
            Some(VolumeReading {
                level: Some(44),
                muted: false
            })
        );
    }

    #[test]
    fn parses_device_without_volume() {
        assert_eq!(
            parse_settings(
                "output volume:missing value, input volume:50, alert volume:100, output muted:missing value"
            ),
            Some(VolumeReading {
                level: None,
                muted: false
            })
        );
    }

    #[test]
    fn parses_muted() {
        assert_eq!(
            parse_settings(
                "output volume:20, input volume:50, alert volume:100, output muted:true"
            ),
            Some(VolumeReading {
                level: Some(20),
                muted: true
            })
        );
    }

    #[test]
    fn rejects_garbage() {
        assert_eq!(parse_settings("execution error"), None);
    }

    #[test]
    fn steps_on_the_sixteenth_grid() {
        assert_eq!(stepped(44, true), 50);
        assert_eq!(stepped(44, false), 38);
        assert_eq!(stepped(50, true), 56);
        assert_eq!(stepped(100, true), 100);
        assert_eq!(stepped(0, false), 0);
        assert_eq!(stepped(3, false), 0);
    }
}
