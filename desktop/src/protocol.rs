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
    /// Whether the computer is locked (the screen locks its controls too).
    #[serde(rename = "lock")]
    Lock { locked: bool },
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
    /// Debug: a synthetic touch at (x, y), 120 ms unless `ms` is given.
    #[serde(rename = "debug.tap")]
    DebugTap {
        x: u16,
        y: u16,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ms: Option<u16>,
    },
    /// Debug: a synthetic 250 ms drag from (x1, y1) to (x2, y2).
    #[serde(rename = "debug.swipe")]
    DebugSwipe { x1: u16, y1: u16, x2: u16, y2: u16 },
    /// Debug: log a summary of every real press (`log` lines).
    #[serde(rename = "debug.touchlog")]
    DebugTouchLog { on: bool },
    /// The Quick actions grid, in order (at most 9).
    #[serde(rename = "qa.layout")]
    /// `id` changes with every layout; presses and per-slot updates carry it
    /// so nothing meant for an older grid lands on the new one.
    QaLayout { id: u32, buttons: Vec<QaButton> },
    /// Live state of a toggle button (e.g. mic muted).
    #[serde(rename = "qa.state")]
    QaState {
        layout: u32,
        index: u8,
        active: bool,
    },
    /// A live value button's current text.
    #[serde(rename = "qa.value")]
    QaValue {
        layout: u32,
        index: u8,
        text: String,
    },
    /// A button's app icon: base64 baseline JPEG, `appicon::ICON_SIZE` square.
    /// Shown only while the button's `icon_id` in the layout matches `id`.
    #[serde(rename = "qa.icon")]
    QaIcon { index: u8, id: u32, d: String },
    /// Outcome of a non-toggle button press, flashed as ✓ / ✗.
    #[serde(rename = "qa.result")]
    QaResult { layout: u32, index: u8, ok: bool },
    #[serde(rename = "focus.config")]
    FocusConfig(FocusSettings),
    /// Completed focus sessions today (Mac local date).
    #[serde(rename = "focus.stats")]
    FocusStats { today: u32 },
    #[serde(rename = "focus.cmd")]
    FocusCommand { action: FocusAction },
    /// Change some device settings; the device answers with `settings`.
    #[serde(rename = "settings.set")]
    SettingsSet(SettingsPatch),
    /// The computer's local time: seconds after midnight, 24-hour clock or
    /// not, and the date to show. Sent on `ready` and every minute.
    #[serde(rename = "time")]
    Time { sec: u32, h24: bool, date: String },
    /// One chunk of a 480×480 baseline JPEG for the screensaver (like `np.art`).
    #[serde(rename = "saver.photo")]
    SaverPhoto {
        id: u32,
        len: u32,
        ofs: u32,
        d: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct QaButton {
    /// One Material Symbols glyph (UTF-8), from `assets/icons/icons.tsv`.
    pub icon: String,
    pub label: String,
    /// 0xRRGGBB background.
    pub color: u32,
    /// Shows `qa.state` instead of flashing a result.
    pub toggle: bool,
    /// Glyph shown while a toggle is active; empty = keep `icon`.
    #[serde(default)]
    pub icon_active: String,
    /// Background while a toggle is active (0xRRGGBB); 0 = keep `color`.
    #[serde(default)]
    pub active_color: u32,
    /// Shows `qa.value` text where the icon goes.
    #[serde(default)]
    pub live: bool,
    /// The folder's Back button (holding it goes to the top grid).
    #[serde(default)]
    pub back: bool,
    /// Non-zero: show the app icon sent as `qa.icon` with this id instead of
    /// `icon` (which stays as the placeholder until it arrives).
    #[serde(default)]
    pub icon_id: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FocusSettings {
    pub focus_min: u16,
    /// Focus lengths offered as chips on the Focus page.
    pub choices: Vec<u16>,
    pub short_min: u16,
    pub long_min: u16,
    /// Focus sessions before a long break.
    pub rounds: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FocusAction {
    /// Start if idle, otherwise pause / resume.
    Toggle,
    Stop,
}

fn yes() -> bool {
    true
}

/// What the screen shows when idle (firmware 0.3+).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum IdleMode {
    #[default]
    Clock,
    Photos,
    Off,
}

fn hundred() -> u8 {
    100
}
fn twenty() -> u8 {
    20
}
fn ten_pm() -> u16 {
    22 * 60
}
fn seven_am() -> u16 {
    7 * 60
}

/// Settings stored on the device (its Settings page). Fields newer than the
/// device's firmware take their defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceSettings {
    pub flip: bool,
    /// Page navigation besides flicking: tab bar, tappable dots, hold for picker.
    /// Default on for firmware that predates them.
    #[serde(default = "yes")]
    pub nav_tabs: bool,
    #[serde(default = "yes")]
    pub nav_dots: bool,
    #[serde(default = "yes")]
    pub nav_hold: bool,
    pub off_sleep: bool,
    pub off_offline: bool,
    /// Before 0.3: idle turned the screen off (no screensaver).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub off_idle: Option<bool>,
    /// 0.3+: the screensaver.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle: Option<IdleMode>,
    /// Minutes before the screensaver turns off (0 = never).
    #[serde(default)]
    pub saver_off: u16,
    /// Brightness 10–100 %, and a night level between two times (minutes after midnight).
    #[serde(default = "hundred")]
    pub bright: u8,
    #[serde(default = "yes")]
    pub night: bool,
    #[serde(default = "twenty")]
    pub night_bright: u8,
    #[serde(default = "ten_pm")]
    pub night_from: u16,
    #[serde(default = "seven_am")]
    pub night_to: u16,
    /// Lock the screen's controls while the computer is locked (0.3.1+).
    #[serde(default = "yes")]
    pub lock: bool,
}

impl DeviceSettings {
    /// Whether the firmware has the screensaver and brightness (0.3+).
    pub fn has_screensaver(&self) -> bool {
        self.idle.is_some()
    }

    pub fn idle_mode(&self) -> IdleMode {
        match (self.idle, self.off_idle) {
            (Some(mode), _) => mode,
            (None, Some(false)) => IdleMode::Clock,
            (None, _) => IdleMode::Off,
        }
    }
}

impl Default for DeviceSettings {
    fn default() -> Self {
        Self {
            flip: false,
            nav_tabs: true,
            nav_dots: true,
            nav_hold: true,
            off_sleep: true,
            off_offline: true,
            off_idle: None,
            idle: Some(IdleMode::Clock),
            saver_off: 60,
            bright: 100,
            night: true,
            night_bright: 20,
            night_from: ten_pm(),
            night_to: seven_am(),
            lock: true,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flip: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nav_tabs: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nav_dots: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nav_hold: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub off_idle: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub off_sleep: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub off_offline: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle: Option<IdleMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saver_off: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bright: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub night: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub night_bright: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub night_from: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub night_to: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FocusEventKind {
    FocusStart,
    /// A focus session ran to the end (not skipped or stopped).
    FocusEnd,
    BreakStart,
    BreakEnd,
    /// Stopped by the user, or a focus session was skipped.
    Stopped,
    /// A focus session was paused / resumed (not reported for breaks).
    Paused,
    Resumed,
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
    #[serde(rename = "qa.press")]
    QaPress {
        index: u8,
        /// The `qa.layout` id the press was made on (0 = unknown).
        #[serde(default)]
        layout: u32,
    },
    /// Go to the top grid (Back held, or the Quick actions page left).
    #[serde(rename = "qa.home")]
    QaHome,
    /// The device processed one `qa.icon`; `ok: false` = it couldn't use it.
    #[serde(rename = "qa.icon_ack")]
    QaIconAck { index: u8, id: u32, ok: bool },
    /// `next_min`: length of the phase that follows (0 when none).
    #[serde(rename = "focus.event")]
    FocusEvent {
        event: FocusEventKind,
        round: u8,
        next_min: u16,
    },
    /// Current device settings; sent after `ready` and on every change.
    #[serde(rename = "settings")]
    Settings(DeviceSettings),
    /// The Settings page's "Open Deskscreen" row.
    #[serde(rename = "app.open")]
    AppOpen,
    /// The screensaver appeared or went away.
    #[serde(rename = "saver")]
    Saver { on: bool, mode: IdleMode },
    /// The device processed one `saver.photo` chunk.
    #[serde(rename = "saver.photo_ack")]
    SaverPhotoAck { id: u32, ofs: u32, ok: bool },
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
        Some(
            "ready"
                | "cmd"
                | "log"
                | "np.art_ack"
                | "debug.row"
                | "qa.press"
                | "qa.icon_ack"
                | "qa.home"
                | "focus.event"
                | "settings"
                | "app.open"
                | "saver"
                | "saver.photo_ack"
        )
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
    fn settings_from_older_firmware_default_navigation_on() {
        let event = decode_device(
            br#"{"t":"settings","v":1,"flip":false,"off_idle":true,"off_sleep":true,"off_offline":true}"#,
        );
        let DeviceEvent::Message(DeviceMessage::Settings(settings)) = event else {
            panic!("{event:?}")
        };
        assert!(settings.nav_tabs && settings.nav_dots && settings.nav_hold);
        // Before the screensaver: idle meant off, at full brightness.
        assert!(!settings.has_screensaver());
        assert_eq!(settings.idle_mode(), IdleMode::Off);
        assert_eq!(settings.bright, 100);
    }

    #[test]
    fn screensaver_settings() {
        let event = decode_device(
            br#"{"t":"settings","v":1,"flip":false,"off_sleep":true,"off_offline":true,"idle":"photos","bright":70,"saver_off":0}"#,
        );
        let DeviceEvent::Message(DeviceMessage::Settings(settings)) = event else {
            panic!("{event:?}")
        };
        assert!(settings.has_screensaver());
        assert_eq!(settings.idle_mode(), IdleMode::Photos);
        assert_eq!(
            (settings.bright, settings.saver_off, settings.night_from),
            (70, 0, 1320)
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
