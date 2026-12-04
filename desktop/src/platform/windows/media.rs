//! Now Playing through Windows' media session API (GSMTC): what's playing in
//! Spotify, a browser, Media Player… polled once a second on its own thread.

use std::collections::HashMap;
use std::thread;
use std::time::Duration;

use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::Storage::Streams::DataReader;

use crate::log;
use crate::now_playing::{Snapshot, StreamLine};
use crate::protocol::Action;

/// 100 ns ticks between 1601-01-01 and 1970-01-01.
const EPOCH_DIFFERENCE_TICKS: i64 = 116_444_736_000_000_000;

fn ticks_to_ms(ticks: i64) -> u64 {
    (ticks.max(0) / 10_000) as u64
}

/// A Windows `DateTime` (100 ns since 1601) as Unix milliseconds.
pub fn datetime_to_epoch_ms(universal_time: i64) -> Option<u64> {
    let since_epoch = universal_time - EPOCH_DIFFERENCE_TICKS;
    (since_epoch > 0).then(|| ticks_to_ms(since_epoch))
}

fn manager() -> windows::core::Result<Manager> {
    Manager::RequestAsync()?.join()
}

fn current_session() -> Option<Session> {
    manager().ok()?.GetCurrentSession().ok()
}

fn read_thumbnail(session: &Session) -> Option<Vec<u8>> {
    let properties = session.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
    let reference = properties.Thumbnail().ok()?;
    let stream = reference.OpenReadAsync().ok()?.join().ok()?;
    let size = u32::try_from(stream.Size().ok()?).ok()?;
    if size == 0 || size > 8 * 1024 * 1024 {
        return None;
    }
    let reader = DataReader::CreateDataReader(&stream).ok()?;
    reader.LoadAsync(size).ok()?.join().ok()?;
    let mut bytes = vec![0u8; size as usize];
    reader.ReadBytes(&mut bytes).ok()?;
    Some(bytes)
}

/// Everything but the artwork; `None` when nothing is playing.
fn read_snapshot(session: &Session) -> Option<Snapshot> {
    let properties = session.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
    let playback = session.GetPlaybackInfo().ok()?;
    let timeline = session.GetTimelineProperties().ok()?;
    let status = playback.PlaybackStatus().ok()?;
    let title = properties
        .Title()
        .map(|s| s.to_string())
        .unwrap_or_default();
    if title.is_empty() && status != Status::Playing {
        return None;
    }
    let start = timeline.StartTime().map_or(0, |t| t.Duration);
    let end = timeline.EndTime().map_or(0, |t| t.Duration);
    let position = timeline.Position().map_or(0, |t| t.Duration);
    let updated = timeline
        .LastUpdatedTime()
        .ok()
        .and_then(|t| datetime_to_epoch_ms(t.UniversalTime));
    let rate = playback
        .PlaybackRate()
        .ok()
        .and_then(|r| r.Value().ok())
        .unwrap_or(1.0);
    Some(Snapshot {
        title,
        artist: properties
            .Artist()
            .map(|s| s.to_string())
            .unwrap_or_default(),
        album: properties
            .AlbumTitle()
            .map(|s| s.to_string())
            .unwrap_or_default(),
        bundle_id: session
            .SourceAppUserModelId()
            .map(|s| s.to_string())
            .unwrap_or_default(),
        playing: status == Status::Playing,
        duration_ms: ticks_to_ms(end - start),
        elapsed_ms: ticks_to_ms(position - start),
        // Apps that never update the timeline report position 0: don't
        // pretend it advances.
        timestamp_epoch_ms: if end > start { updated } else { None },
        rate,
        artwork: None,
    })
}

/// Polls the current media session on a thread for good and hands `sink` a
/// line whenever something changes (`sink` returns false to stop).
pub fn start_now_playing(sink: impl Fn(StreamLine) -> bool + Send + 'static) -> Result<(), String> {
    log!("Now Playing via Windows media sessions");
    thread::spawn(move || {
        super::com_init();
        let mut last: Option<Snapshot> = None;
        let mut sent_nothing = false;
        let mut art_key = String::new();
        let mut art: Option<Vec<u8>> = None;
        let mut art_tries = 0;
        loop {
            let snapshot = current_session().and_then(|session| {
                let mut snapshot = read_snapshot(&session)?;
                let key = format!(
                    "{}\u{1}{}\u{1}{}\u{1}{}",
                    snapshot.bundle_id, snapshot.title, snapshot.artist, snapshot.album
                );
                if key != art_key {
                    art_key = key;
                    art = None;
                    art_tries = 0;
                }
                // Apps often set the artwork a moment after the title.
                if art.is_none() && art_tries < 5 {
                    art_tries += 1;
                    art = read_thumbnail(&session);
                }
                snapshot.artwork = art.clone();
                Some(snapshot)
            });
            let keep_going = match snapshot {
                Some(snapshot) => {
                    sent_nothing = false;
                    if last.as_ref() != Some(&snapshot) {
                        last = Some(snapshot.clone());
                        sink(StreamLine::Playing(Box::new(snapshot)))
                    } else {
                        true
                    }
                }
                None => {
                    last = None;
                    if sent_nothing {
                        true
                    } else {
                        sent_nothing = true;
                        sink(StreamLine::Nothing)
                    }
                }
            };
            if !keep_going {
                return;
            }
            thread::sleep(Duration::from_millis(700));
        }
    });
    Ok(())
}

/// Play/pause, next, previous for the current media session, or the media
/// keys when there's none.
pub fn media_command(action: Action) -> bool {
    super::com_init();
    let via_session = current_session().and_then(|session| {
        let operation = match action {
            Action::Toggle => session.TryTogglePlayPauseAsync(),
            Action::Next => session.TrySkipNextAsync(),
            Action::Prev => session.TrySkipPreviousAsync(),
            Action::VolUp | Action::VolDown => return None,
        };
        operation.ok()?.join().ok()
    });
    if via_session == Some(true) {
        return true;
    }
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK,
    };
    let key = match action {
        Action::Toggle => VK_MEDIA_PLAY_PAUSE,
        Action::Next => VK_MEDIA_NEXT_TRACK,
        Action::Prev => VK_MEDIA_PREV_TRACK,
        Action::VolUp | Action::VolDown => return false,
    };
    super::input::tap_key(key.0)
}

/// Media app ids (AppUserModelIds or exe names) → display names.
#[derive(Default)]
pub struct AppNames {
    cache: HashMap<String, String>,
}

impl AppNames {
    pub fn name(&mut self, id: &str) -> String {
        if let Some(name) = self.cache.get(id) {
            return name.clone();
        }
        let name = display_name(id);
        self.cache.insert(id.to_owned(), name.clone());
        name
    }
}

/// `Spotify.exe` → `Spotify`, `Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic`
/// → `Media Player`, `308046B0AF4A39CB` (Firefox) → `Firefox`.
pub fn display_name(id: &str) -> String {
    let lower = id.to_ascii_lowercase();
    let known = [
        ("spotify", "Spotify"),
        ("zunemusic", "Media Player"),
        ("zunevideo", "Movies & TV"),
        ("msedge", "Edge"),
        ("chrome", "Chrome"),
        ("firefox", "Firefox"),
        ("308046b0af4a39cb", "Firefox"),
        ("6f193ccc56814779", "Firefox"),
        ("brave", "Brave"),
        ("opera", "Opera"),
        ("vlc", "VLC"),
        ("itunes", "iTunes"),
        ("applemusic", "Apple Music"),
        ("tidal", "TIDAL"),
        ("deezer", "Deezer"),
        ("amazonmusic", "Amazon Music"),
        ("octave", "Octave"),
    ];
    if let Some((_, name)) = known.iter().find(|(key, _)| lower.contains(key)) {
        return (*name).to_owned();
    }
    let last = id.rsplit(['\\', '/', '!']).next().unwrap_or(id);
    let last = last
        .strip_suffix(".exe")
        .or_else(|| last.strip_suffix(".EXE"))
        .unwrap_or(last);
    let last = last.rsplit('.').next().unwrap_or(last);
    let mut chars = last.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_media_apps() {
        assert_eq!(display_name("Spotify.exe"), "Spotify");
        assert_eq!(
            display_name("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic"),
            "Media Player"
        );
        assert_eq!(display_name("308046B0AF4A39CB"), "Firefox");
        assert_eq!(display_name("MSEdge"), "Edge");
        assert_eq!(display_name("foobar2000.exe"), "Foobar2000");
    }

    #[test]
    fn converts_windows_times() {
        assert_eq!(
            datetime_to_epoch_ms(EPOCH_DIFFERENCE_TICKS + 10_000),
            Some(1)
        );
        assert_eq!(datetime_to_epoch_ms(0), None);
    }
}
