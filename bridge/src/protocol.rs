//! deskscreen serial protocol v1. See `protocol/README.md`.

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const PROTOCOL_VERSION: u64 = 1;
pub const MAX_LINE_BYTES: usize = 6144;
pub const ART_CHUNK_BYTES: usize = 3072;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlaybackState {
    Playing,
    Paused,
    Idle,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Track {
    pub state: PlaybackState,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub app: String,
    pub dur_ms: u64,
    pub pos_ms: u64,
    pub art: u32,
}

impl Track {
    pub fn idle() -> Self {
        Self {
            state: PlaybackState::Idle,
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            app: String::new(),
            dur_ms: 0,
            pos_ms: 0,
            art: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t")]
pub enum HostMessage {
    #[serde(rename = "ping")]
    Ping,
    #[serde(rename = "display")]
    Display { asleep: bool },
    #[serde(rename = "np.track")]
    Track(Track),
    #[serde(rename = "np.vol")]
    Volume { level: Option<u8>, muted: bool },
    #[serde(rename = "np.art")]
    Art {
        id: u32,
        len: u32,
        ofs: u32,
        d: String,
    },
    /// Debug: ask the device to stream its framebuffer as `debug.row`s.
    #[serde(rename = "debug.snap")]
    DebugSnap,
    /// Debug: a synthetic 120 ms touch at (x, y).
    #[serde(rename = "debug.tap")]
    DebugTap { x: u16, y: u16 },
    /// Debug: a synthetic 250 ms drag from (x1, y1) to (x2, y2).
    #[serde(rename = "debug.swipe")]
    DebugSwipe { x1: u16, y1: u16, x2: u16, y2: u16 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Toggle,
    Next,
    Prev,
    VolUp,
    VolDown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t")]
pub enum DeviceMessage {
    #[serde(rename = "ready")]
    Ready { fw: String },
    #[serde(rename = "cmd")]
    Command { action: Action },
    #[serde(rename = "log")]
    Log { msg: String },
    /// The device processed one `np.art` chunk; `ok: false` = it was rejected.
    #[serde(rename = "np.art_ack")]
    ArtAck { id: u32, ofs: u32, ok: bool },
    /// Debug: one framebuffer row, base64 of 480 little-endian RGB565 pixels.
    #[serde(rename = "debug.row")]
    DebugRow { y: u16, d: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceEvent {
    Message(DeviceMessage),
    /// Valid JSON of the right version with a type this bridge doesn't know.
    Unknown,
    Malformed,
    UnsupportedVersion(u64),
    /// Not a protocol line at all (ESP32 boot ROM / core log output).
    Noise,
}

/// Encode as one line, without the trailing newline.
pub fn encode_host(message: &HostMessage) -> String {
    let mut value = serde_json::to_value(message).expect("host messages always serialize");
    value
        .as_object_mut()
        .expect("host messages are objects")
        .insert("v".into(), Value::from(PROTOCOL_VERSION));
    value.to_string()
}

pub fn decode_device(line: &[u8]) -> DeviceEvent {
    if line.len() > MAX_LINE_BYTES {
        return DeviceEvent::Malformed;
    }
    if line.first() != Some(&b'{') {
        return DeviceEvent::Noise;
    }
    let Ok(value) = serde_json::from_slice::<Value>(line) else {
        return DeviceEvent::Malformed;
    };
    let Some(version) = value.get("v").and_then(Value::as_u64) else {
        return DeviceEvent::Malformed;
    };
    if version != PROTOCOL_VERSION {
        return DeviceEvent::UnsupportedVersion(version);
    }
    let known = matches!(
        value.get("t").and_then(Value::as_str),
        Some("ready" | "cmd" | "log" | "np.art_ack" | "debug.row")
    );
    match serde_json::from_value::<DeviceMessage>(value) {
        Ok(message) => DeviceEvent::Message(message),
        Err(_) if known => DeviceEvent::Malformed,
        Err(_) => DeviceEvent::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOST_FIXTURES: &str = include_str!("../../protocol/fixtures/host.jsonl");
    const DEVICE_FIXTURES: &str = include_str!("../../protocol/fixtures/device.jsonl");

    #[test]
    fn every_host_fixture_round_trips() {
        for line in HOST_FIXTURES.lines() {
            let expected: Value = serde_json::from_str(line).unwrap();
            let message: HostMessage =
                serde_json::from_str(line).unwrap_or_else(|error| panic!("{line}: {error}"));
            let encoded: Value = serde_json::from_str(&encode_host(&message)).unwrap();
            assert_eq!(encoded, expected, "{line}");
        }
    }

    #[test]
    fn every_device_fixture_decodes() {
        for line in DEVICE_FIXTURES.lines() {
            assert!(
                matches!(decode_device(line.as_bytes()), DeviceEvent::Message(_)),
                "{line}"
            );
        }
    }

    #[test]
    fn decodes_command() {
        assert_eq!(
            decode_device(br#"{"t":"cmd","v":1,"action":"vol_up"}"#),
            DeviceEvent::Message(DeviceMessage::Command {
                action: Action::VolUp
            })
        );
    }

    #[test]
    fn rejects_wrong_version_and_garbage() {
        assert_eq!(
            decode_device(br#"{"t":"cmd","v":2,"action":"next"}"#),
            DeviceEvent::UnsupportedVersion(2)
        );
        assert_eq!(decode_device(b"{not json"), DeviceEvent::Malformed);
        assert_eq!(decode_device(br#"{"t":"cmd"}"#), DeviceEvent::Malformed);
        assert_eq!(
            decode_device(br#"{"t":"cmd","v":1,"action":"explode"}"#),
            DeviceEvent::Malformed
        );
        let huge = format!(
            r#"{{"t":"log","v":1,"msg":"{}"}}"#,
            "x".repeat(MAX_LINE_BYTES)
        );
        assert_eq!(decode_device(huge.as_bytes()), DeviceEvent::Malformed);
    }

    #[test]
    fn boot_log_output_is_noise() {
        assert_eq!(
            decode_device(b"ESP-ROM:esp32s3-20210327"),
            DeviceEvent::Noise
        );
        assert_eq!(
            decode_device(b"[   514][E][Preferences.cpp:483] getString(): fail"),
            DeviceEvent::Noise
        );
    }

    #[test]
    fn unknown_types_are_ignored_not_errors() {
        assert_eq!(
            decode_device(br#"{"t":"weather.req","v":1}"#),
            DeviceEvent::Unknown
        );
    }

    #[test]
    fn encoded_lines_carry_version_and_no_newline() {
        let line = encode_host(&HostMessage::Ping);
        assert_eq!(line, r#"{"t":"ping","v":1}"#);
    }
}
