//! Parse `media-control stream --no-diff --micros` output.

use base64::Engine;
use serde::Deserialize;

#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub bundle_id: String,
    pub playing: bool,
    pub duration_ms: u64,
    /// Elapsed time measured at `timestamp_epoch_ms`.
    pub elapsed_ms: u64,
    pub timestamp_epoch_ms: Option<u64>,
    pub rate: f64,
    pub artwork: Option<Vec<u8>>,
}

impl Snapshot {
    /// Best estimate of the playback position at `now_epoch_ms`.
    pub fn position_at(&self, now_epoch_ms: u64) -> u64 {
        let mut position = self.elapsed_ms;
        if self.playing
            && let Some(at) = self.timestamp_epoch_ms
        {
            let advanced = now_epoch_ms.saturating_sub(at) as f64 * self.rate.max(0.0);
            position += advanced as u64;
        }
        if self.duration_ms > 0 {
            position = position.min(self.duration_ms);
        }
        position
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum StreamLine {
    /// Something is the now-playing app.
    Playing(Box<Snapshot>),
    /// No now-playing app.
    Nothing,
    /// Not a data line we understand.
    Ignored,
}

#[derive(Deserialize)]
struct Line {
    #[serde(rename = "type")]
    kind: String,
    payload: Option<Payload>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Payload {
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    bundle_identifier: Option<String>,
    parent_application_bundle_identifier: Option<String>,
    playing: Option<bool>,
    playback_rate: Option<f64>,
    duration_micros: Option<f64>,
    elapsed_time_micros: Option<f64>,
    timestamp_epoch_micros: Option<f64>,
    artwork_data: Option<String>,
}

pub fn parse_line(line: &str) -> StreamLine {
    let Ok(parsed) = serde_json::from_str::<Line>(line) else {
        return StreamLine::Ignored;
    };
    if parsed.kind != "data" {
        return StreamLine::Ignored;
    }
    let payload = parsed.payload.unwrap_or_default();
    let Some(title) = payload.title.filter(|title| !title.trim().is_empty()) else {
        return StreamLine::Nothing;
    };
    let micros_to_ms = |value: Option<f64>| value.map(|v| (v.max(0.0) / 1000.0) as u64);
    let rate = payload.playback_rate.unwrap_or(1.0);
    let playing = payload.playing.unwrap_or(rate > 0.0);
    StreamLine::Playing(Box::new(Snapshot {
        title,
        artist: payload.artist.unwrap_or_default(),
        album: payload.album.unwrap_or_default(),
        bundle_id: payload
            .parent_application_bundle_identifier
            .or(payload.bundle_identifier)
            .unwrap_or_default(),
        playing,
        duration_ms: micros_to_ms(payload.duration_micros).unwrap_or(0),
        elapsed_ms: micros_to_ms(payload.elapsed_time_micros).unwrap_or(0),
        timestamp_epoch_ms: micros_to_ms(payload.timestamp_epoch_micros),
        rate: if rate > 0.0 { rate } else { 1.0 },
        artwork: payload
            .artwork_data
            .and_then(|data| base64::engine::general_purpose::STANDARD.decode(data).ok()),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const OCTAVE: &str = r#"{"type":"data","diff":false,"payload":{"playbackRate":1,"playing":true,"album":"GIỮA MỘT VẠN NGƯỜI","elapsedTimeMicros":89500532,"timestampEpochMicros":1796232295000000,"processIdentifier":35023,"bundleIdentifier":"streaming.octave.mac","artworkData":"/9j/4AAQ","title":"ƯỚC ANH TAN NÁT CON TIM","artworkMimeType":"image/jpeg","durationMicros":230620000,"artist":"Phung Khanh Linh"}}"#;

    fn octave() -> Snapshot {
        match parse_line(OCTAVE) {
            StreamLine::Playing(snapshot) => *snapshot,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn parses_octave_payload() {
        let s = octave();
        assert_eq!(s.title, "ƯỚC ANH TAN NÁT CON TIM");
        assert_eq!(s.artist, "Phung Khanh Linh");
        assert_eq!(s.album, "GIỮA MỘT VẠN NGƯỜI");
        assert_eq!(s.bundle_id, "streaming.octave.mac");
        assert!(s.playing);
        assert_eq!(s.duration_ms, 230_620);
        assert_eq!(s.elapsed_ms, 89_500);
        assert_eq!(s.timestamp_epoch_ms, Some(1_796_232_295_000));
        assert_eq!(
            s.artwork.as_deref(),
            Some(&[0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10][..])
        );
    }

    #[test]
    fn empty_payload_means_nothing_playing() {
        assert_eq!(
            parse_line(r#"{"type":"data","diff":false,"payload":{}}"#),
            StreamLine::Nothing
        );
    }

    #[test]
    fn non_data_lines_are_ignored() {
        assert_eq!(parse_line("garbage"), StreamLine::Ignored);
        assert_eq!(
            parse_line(r#"{"type":"error","payload":{}}"#),
            StreamLine::Ignored
        );
    }

    #[test]
    fn position_advances_only_while_playing_and_caps_at_duration() {
        let mut s = octave();
        let at = s.timestamp_epoch_ms.unwrap();
        assert_eq!(s.position_at(at + 2_000), 91_500);
        assert_eq!(s.position_at(at + 10_000_000), 230_620);
        s.playing = false;
        assert_eq!(s.position_at(at + 2_000), 89_500);
    }
}
