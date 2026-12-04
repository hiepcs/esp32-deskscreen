//! System output volume and microphone level through `osascript`.

use std::process::Command;
use std::sync::Mutex;

use crate::volume::{VolumeReading, parse_input_level, parse_settings, stepped};

fn settings_text() -> Option<String> {
    let output = Command::new("/usr/bin/osascript")
        .args(["-e", "get volume settings"])
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

fn read() -> Option<VolumeReading> {
    parse_settings(&settings_text()?)
}

/// Output volume plus the input (microphone) level.
pub fn volume() -> Option<(VolumeReading, Option<u8>)> {
    let text = settings_text()?;
    Some((parse_settings(&text)?, parse_input_level(&text)))
}

fn set_input_level(level: u8) -> bool {
    Command::new("/usr/bin/osascript")
        .args(["-e", &format!("set volume input volume {}", level.min(100))])
        .status()
        .is_ok_and(|status| status.success())
}

pub fn volume_step(up: bool) -> Option<VolumeReading> {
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

const DEFAULT_MIC_LEVEL: u8 = 75;
static MIC_LEVEL_BEFORE_MUTE: Mutex<Option<u8>> = Mutex::new(None);

/// Mutes by setting the input level to 0, remembering the level to restore.
pub fn set_mic_muted(muted: bool) -> bool {
    let mut saved = MIC_LEVEL_BEFORE_MUTE
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    if muted {
        if let Some((_, Some(level))) = volume()
            && level > 0
        {
            *saved = Some(level);
        }
        set_input_level(0)
    } else {
        set_input_level(saved.take().unwrap_or(DEFAULT_MIC_LEVEL))
    }
}
