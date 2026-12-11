//! What the screen should be showing, and which messages get it there.
//!
//! Pure: time and side effects come in through `Clock` and `Environment`, so
//! every rule here is unit-tested without a Mac or a device.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use crate::artwork;
use crate::now_playing::Snapshot;
use crate::protocol::{HostMessage, PlaybackState, Track};
use crate::text::to_device_text;
use crate::volume::VolumeReading;

pub const IDLE_AFTER_MS: u64 = 10 * 60 * 1000;
pub const PING_AFTER_MS: u64 = 2_000;
pub const RESYNC_EVERY_MS: u64 = 15_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clock {
    /// Monotonic milliseconds, for durations.
    pub mono_ms: u64,
    /// Wall-clock milliseconds, to line up with Now Playing timestamps.
    pub epoch_ms: u64,
}

pub trait Environment {
    /// Source artwork → device JPEG. `None` if unusable.
    fn prepare_art(&mut self, source: &[u8]) -> Option<Vec<u8>>;
    /// Bundle id → user-facing app name.
    fn app_name(&mut self, bundle_id: &str) -> String;
}

#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    /// `None` = no app is the now-playing app.
    NowPlaying(Option<Box<Snapshot>>),
    Volume(VolumeReading),
    DisplayAsleep(bool),
    /// The computer's session is locked.
    Locked(bool),
    DeviceReady,
    Tick,
}

pub struct Session<E> {
    env: E,
    snapshot: Option<Snapshot>,
    not_playing_since: Option<u64>,
    art_source_hash: Option<u64>,
    art: Option<(u32, Vec<u8>)>,
    next_art_id: u32,
    volume: Option<VolumeReading>,
    display_asleep: Option<bool>,
    locked: Option<bool>,
    sent_state: Option<PlaybackState>,
    last_track_sent_at: u64,
    last_sent_at: Option<u64>,
}

impl<E: Environment> Session<E> {
    pub fn new(env: E) -> Self {
        Self {
            env,
            snapshot: None,
            not_playing_since: None,
            art_source_hash: None,
            art: None,
            next_art_id: 1,
            volume: None,
            display_asleep: None,
            locked: None,
            sent_state: None,
            last_track_sent_at: 0,
            last_sent_at: None,
        }
    }

    pub fn handle(&mut self, input: Input, clock: Clock) -> Vec<HostMessage> {
        let mut out = Vec::new();
        match input {
            Input::NowPlaying(Some(snapshot)) => self.on_snapshot(*snapshot, clock, &mut out),
            Input::NowPlaying(None) => self.on_player_gone(clock, &mut out),
            Input::Volume(reading) => {
                if self.volume != Some(reading) {
                    self.volume = Some(reading);
                    out.push(volume_message(reading));
                }
            }
            Input::DisplayAsleep(asleep) => {
                if self.display_asleep != Some(asleep) {
                    self.display_asleep = Some(asleep);
                    out.push(HostMessage::Display { asleep });
                }
            }
            Input::Locked(locked) => {
                if self.locked != Some(locked) {
                    self.locked = Some(locked);
                    out.push(HostMessage::Lock { locked });
                }
            }
            Input::DeviceReady => self.full_state(clock, &mut out),
            Input::Tick => self.on_tick(clock, &mut out),
        }
        if !out.is_empty() {
            self.last_sent_at = Some(clock.mono_ms);
        }
        out
    }

    pub fn current_track(&mut self, clock: Clock) -> Track {
        let idle = match (&self.snapshot, self.not_playing_since) {
            (None, _) => true,
            (Some(s), Some(since)) => {
                !s.playing && clock.mono_ms.saturating_sub(since) >= IDLE_AFTER_MS
            }
            (Some(_), None) => false,
        };
        let Some(snapshot) = self.snapshot.as_ref().filter(|_| !idle) else {
            return Track::idle();
        };
        let app = self.env.app_name(&snapshot.bundle_id);
        Track {
            state: if snapshot.playing {
                PlaybackState::Playing
            } else {
                PlaybackState::Paused
            },
            title: to_device_text(&snapshot.title),
            artist: to_device_text(&snapshot.artist),
            album: to_device_text(&snapshot.album),
            app: to_device_text(&app),
            dur_ms: snapshot.duration_ms,
            pos_ms: snapshot.position_at(clock.epoch_ms),
            art: self.art.as_ref().map_or(0, |(id, _)| *id),
        }
    }

    fn on_snapshot(&mut self, snapshot: Snapshot, clock: Clock, out: &mut Vec<HostMessage>) {
        let same_track = self.snapshot.as_ref().is_some_and(|old| {
            old.title == snapshot.title
                && old.artist == snapshot.artist
                && old.album == snapshot.album
        });
        let mut new_art = false;
        match &snapshot.artwork {
            Some(source) => {
                let hash = hash_bytes(source);
                if self.art_source_hash != Some(hash) {
                    self.art_source_hash = Some(hash);
                    self.art = self.env.prepare_art(source).map(|jpeg| {
                        let id = self.next_art_id;
                        self.next_art_id = self.next_art_id.wrapping_add(1).max(1);
                        (id, jpeg)
                    });
                    new_art = self.art.is_some();
                }
            }
            // Artwork often arrives a moment after the metadata; keep the old
            // image only while it's still the same track.
            None if !same_track => {
                self.art_source_hash = None;
                self.art = None;
            }
            None => {}
        }
        if snapshot.playing {
            self.not_playing_since = None;
        } else if self.not_playing_since.is_none() {
            self.not_playing_since = Some(clock.mono_ms);
        }
        self.snapshot = Some(snapshot);
        self.push_track(clock, out);
        if new_art {
            self.push_art(out);
        }
    }

    fn on_player_gone(&mut self, clock: Clock, out: &mut Vec<HostMessage>) {
        let Some(snapshot) = self.snapshot.as_mut() else {
            if self.sent_state != Some(PlaybackState::Idle) {
                self.push_track(clock, out);
            }
            return;
        };
        if snapshot.playing {
            snapshot.elapsed_ms = snapshot.position_at(clock.epoch_ms);
            snapshot.timestamp_epoch_ms = Some(clock.epoch_ms);
            snapshot.playing = false;
        }
        self.not_playing_since.get_or_insert(clock.mono_ms);
        self.push_track(clock, out);
    }

    fn on_tick(&mut self, clock: Clock, out: &mut Vec<HostMessage>) {
        let track = self.current_track(clock);
        let state_changed = self.sent_state != Some(track.state);
        let resync_due = track.state == PlaybackState::Playing
            && clock.mono_ms.saturating_sub(self.last_track_sent_at) >= RESYNC_EVERY_MS;
        if state_changed || resync_due {
            self.push_track(clock, out);
        } else if self
            .last_sent_at
            .is_none_or(|at| clock.mono_ms.saturating_sub(at) >= PING_AFTER_MS)
        {
            out.push(HostMessage::Ping);
        }
    }

    fn full_state(&mut self, clock: Clock, out: &mut Vec<HostMessage>) {
        if let Some(asleep) = self.display_asleep {
            out.push(HostMessage::Display { asleep });
        }
        if let Some(locked) = self.locked {
            out.push(HostMessage::Lock { locked });
        }
        if let Some(reading) = self.volume {
            out.push(volume_message(reading));
        }
        self.push_track(clock, out);
        if self.sent_state != Some(PlaybackState::Idle) {
            self.push_art(out);
        }
    }

    fn push_track(&mut self, clock: Clock, out: &mut Vec<HostMessage>) {
        let track = self.current_track(clock);
        self.sent_state = Some(track.state);
        self.last_track_sent_at = clock.mono_ms;
        out.push(HostMessage::Track(track));
    }

    fn push_art(&self, out: &mut Vec<HostMessage>) {
        if let Some((id, jpeg)) = &self.art {
            out.extend(artwork::chunks(*id, jpeg));
        }
    }
}

fn volume_message(reading: VolumeReading) -> HostMessage {
    HostMessage::Volume {
        level: reading.level,
        muted: reading.muted,
    }
}

fn hash_bytes(bytes: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeEnv;

    impl Environment for FakeEnv {
        fn prepare_art(&mut self, source: &[u8]) -> Option<Vec<u8>> {
            (source != b"bad").then(|| [b"jpeg:".as_slice(), source].concat())
        }
        fn app_name(&mut self, bundle_id: &str) -> String {
            match bundle_id {
                "streaming.octave.mac" => "Octave".into(),
                other => other.into(),
            }
        }
    }

    const T0: Clock = Clock {
        mono_ms: 1_000,
        epoch_ms: 1_800_000_000_000,
    };

    fn at(clock: Clock, plus_ms: u64) -> Clock {
        Clock {
            mono_ms: clock.mono_ms + plus_ms,
            epoch_ms: clock.epoch_ms + plus_ms,
        }
    }

    fn snap(title: &str, playing: bool, art: Option<&[u8]>) -> Input {
        Input::NowPlaying(Some(Box::new(Snapshot {
            title: title.into(),
            artist: "Phung Khanh Linh".into(),
            album: "Album".into(),
            bundle_id: "streaming.octave.mac".into(),
            playing,
            duration_ms: 200_000,
            elapsed_ms: 10_000,
            timestamp_epoch_ms: Some(T0.epoch_ms),
            rate: 1.0,
            artwork: art.map(<[u8]>::to_vec),
        })))
    }

    fn tracks(messages: &[HostMessage]) -> Vec<&Track> {
        messages
            .iter()
            .filter_map(|m| match m {
                HostMessage::Track(t) => Some(t),
                _ => None,
            })
            .collect()
    }

    fn art_ids(messages: &[HostMessage]) -> Vec<u32> {
        messages
            .iter()
            .filter_map(|m| match m {
                HostMessage::Art { id, .. } => Some(*id),
                _ => None,
            })
            .collect()
    }

    fn session() -> Session<FakeEnv> {
        Session::new(FakeEnv)
    }

    #[test]
    fn lock_state_is_sent_on_change_and_after_ready() {
        let mut s = session();
        assert_eq!(
            s.handle(Input::Locked(true), T0)[0],
            HostMessage::Lock { locked: true }
        );
        assert!(s.handle(Input::Locked(true), T0).is_empty());
        let out = s.handle(Input::DeviceReady, T0);
        assert!(out.contains(&HostMessage::Lock { locked: true }));
    }

    #[test]
    fn playing_snapshot_becomes_a_track() {
        let mut s = session();
        let out = s.handle(snap("ANH LÀ THẰNG TỒI", true, None), at(T0, 3_000));
        assert_eq!(
            out,
            vec![HostMessage::Track(Track {
                state: PlaybackState::Playing,
                title: "ANH LÀ THẰNG TỒI".into(),
                artist: "Phung Khanh Linh".into(),
                album: "Album".into(),
                app: "Octave".into(),
                dur_ms: 200_000,
                pos_ms: 13_000,
                art: 0,
            })]
        );
    }

    #[test]
    fn new_artwork_is_sent_once_after_the_track() {
        let mut s = session();
        let out = s.handle(snap("A", true, Some(b"img1")), T0);
        assert!(matches!(out[0], HostMessage::Track(Track { art: 1, .. })));
        assert_eq!(art_ids(&out), vec![1]);

        let out = s.handle(snap("A", false, Some(b"img1")), T0);
        assert_eq!(tracks(&out)[0].art, 1);
        assert!(art_ids(&out).is_empty());

        let out = s.handle(snap("B", true, Some(b"img2")), T0);
        assert_eq!(tracks(&out)[0].art, 2);
        assert_eq!(art_ids(&out), vec![2]);
    }

    #[test]
    fn missing_artwork_keeps_image_for_same_track_only() {
        let mut s = session();
        s.handle(snap("A", true, Some(b"img1")), T0);
        assert_eq!(tracks(&s.handle(snap("A", true, None), T0))[0].art, 1);
        assert_eq!(tracks(&s.handle(snap("B", true, None), T0))[0].art, 0);
    }

    #[test]
    fn unusable_artwork_means_no_art() {
        let mut s = session();
        let out = s.handle(snap("A", true, Some(b"bad")), T0);
        assert_eq!(tracks(&out)[0].art, 0);
        assert!(art_ids(&out).is_empty());
    }

    #[test]
    fn paused_becomes_idle_after_ten_minutes() {
        let mut s = session();
        s.handle(snap("A", false, Some(b"img")), T0);
        let out = s.handle(Input::Tick, at(T0, IDLE_AFTER_MS - 1));
        assert!(tracks(&out).is_empty());
        let out = s.handle(Input::Tick, at(T0, IDLE_AFTER_MS));
        assert_eq!(tracks(&out), vec![&Track::idle()]);
        // Only once.
        let out = s.handle(Input::Tick, at(T0, IDLE_AFTER_MS + 500));
        assert!(tracks(&out).is_empty());
    }

    #[test]
    fn resuming_from_idle_shows_the_track_again() {
        let mut s = session();
        s.handle(snap("A", false, Some(b"img")), T0);
        s.handle(Input::Tick, at(T0, IDLE_AFTER_MS));
        let out = s.handle(snap("A", true, Some(b"img")), at(T0, IDLE_AFTER_MS + 1));
        assert_eq!(tracks(&out)[0].state, PlaybackState::Playing);
        assert_eq!(tracks(&out)[0].art, 1);
    }

    #[test]
    fn player_going_away_keeps_last_track_paused_at_its_position() {
        let mut s = session();
        s.handle(snap("A", true, None), T0);
        let out = s.handle(Input::NowPlaying(None), at(T0, 5_000));
        let track = tracks(&out)[0];
        assert_eq!(track.state, PlaybackState::Paused);
        assert_eq!(track.title, "A");
        assert_eq!(track.pos_ms, 15_000);
        // Position no longer advances.
        assert_eq!(s.current_track(at(T0, 60_000)).pos_ms, 15_000);
        let out = s.handle(Input::Tick, at(T0, 5_000 + IDLE_AFTER_MS));
        assert_eq!(tracks(&out)[0].state, PlaybackState::Idle);
    }

    #[test]
    fn nothing_ever_played_is_idle() {
        let mut s = session();
        let out = s.handle(Input::DeviceReady, T0);
        assert_eq!(out, vec![HostMessage::Track(Track::idle())]);
        let out = s.handle(Input::NowPlaying(None), T0);
        assert!(out.is_empty());
    }

    #[test]
    fn device_ready_resends_everything() {
        let mut s = session();
        s.handle(Input::DisplayAsleep(false), T0);
        s.handle(
            Input::Volume(VolumeReading {
                level: Some(44),
                muted: false,
            }),
            T0,
        );
        s.handle(snap("A", true, Some(b"img")), T0);
        let out = s.handle(Input::DeviceReady, T0);
        assert_eq!(out[0], HostMessage::Display { asleep: false });
        assert_eq!(
            out[1],
            HostMessage::Volume {
                level: Some(44),
                muted: false
            }
        );
        assert!(matches!(out[2], HostMessage::Track(Track { art: 1, .. })));
        assert_eq!(art_ids(&out), vec![1]);
    }

    #[test]
    fn volume_and_display_are_sent_only_on_change() {
        let mut s = session();
        let v = VolumeReading {
            level: Some(44),
            muted: false,
        };
        assert_eq!(s.handle(Input::Volume(v), T0).len(), 1);
        assert!(s.handle(Input::Volume(v), T0).is_empty());
        let none = VolumeReading {
            level: None,
            muted: false,
        };
        assert_eq!(
            s.handle(Input::Volume(none), T0),
            vec![HostMessage::Volume {
                level: None,
                muted: false
            }]
        );
        assert_eq!(s.handle(Input::DisplayAsleep(true), T0).len(), 1);
        assert!(s.handle(Input::DisplayAsleep(true), T0).is_empty());
    }

    #[test]
    fn pings_after_two_seconds_of_silence() {
        let mut s = session();
        s.handle(Input::DeviceReady, T0);
        assert!(s.handle(Input::Tick, at(T0, 1_999)).is_empty());
        assert_eq!(
            s.handle(Input::Tick, at(T0, 2_000)),
            vec![HostMessage::Ping]
        );
        assert!(s.handle(Input::Tick, at(T0, 3_000)).is_empty());
    }

    #[test]
    fn resyncs_position_while_playing() {
        let mut s = session();
        s.handle(snap("A", true, None), T0);
        let out = s.handle(Input::Tick, at(T0, RESYNC_EVERY_MS));
        assert_eq!(tracks(&out)[0].pos_ms, 10_000 + RESYNC_EVERY_MS);
    }

    #[test]
    fn no_resync_while_paused() {
        let mut s = session();
        s.handle(snap("A", false, None), T0);
        let out = s.handle(Input::Tick, at(T0, RESYNC_EVERY_MS));
        assert_eq!(out, vec![HostMessage::Ping]);
    }
}
