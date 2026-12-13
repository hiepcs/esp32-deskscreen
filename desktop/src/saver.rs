//! The computer's side of the screensaver: the time of day for its clock, and
//! the photos it shows (picked from a folder, one every N seconds, only while
//! the screen shows the photo screensaver).

use std::io::Cursor;
use std::path::{Path, PathBuf};

use base64::Engine;
use chrono::{NaiveDateTime, Timelike};
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;

use crate::protocol::{ART_CHUNK_BYTES, HostMessage, IdleMode};
use crate::text::to_device_text;

pub const PHOTO_SIZE: u32 = 480;
/// The device's limit for one image (`ArtAssembler::kMaxBytes`).
pub const MAX_PHOTO_BYTES: usize = 96 * 1024;

/// The `time` message for `now` (local).
pub fn time_message(now: NaiveDateTime, h24: bool) -> HostMessage {
    let date = if h24 {
        now.format("%A, %-d %B")
    } else {
        now.format("%A, %B %-d")
    };
    HostMessage::Time {
        sec: now.num_seconds_from_midnight(),
        h24,
        date: to_device_text(&date.to_string()),
    }
}

/// Sends the time on `ready` and whenever the minute changes.
#[derive(Default)]
pub struct TimeSync {
    sent: Option<(i64, bool)>,
}

impl TimeSync {
    pub fn device_ready(&mut self) {
        self.sent = None;
    }

    pub fn tick(&mut self, now: NaiveDateTime, h24: bool) -> Option<HostMessage> {
        let minute = now.and_utc().timestamp().div_euclid(60);
        if self.sent == Some((minute, h24)) {
            return None;
        }
        self.sent = Some((minute, h24));
        Some(time_message(now, h24))
    }
}

/// When the next photo is due, and which one.
#[derive(Default)]
pub struct Photos {
    showing: bool,
    last_sent_ms: Option<u64>,
    preparing: bool,
    order: Vec<PathBuf>,
    next: usize,
    next_id: u32,
    seed: u64,
}

impl Photos {
    pub fn new(seed: u64) -> Self {
        Self {
            seed: seed | 1,
            ..Self::default()
        }
    }

    pub fn device_ready(&mut self) {
        self.showing = false;
        self.preparing = false;
    }

    /// The device's `saver` message.
    pub fn saver(&mut self, on: bool, mode: IdleMode) {
        let showing = on && mode == IdleMode::Photos;
        if showing && !self.showing {
            // A fresh photo as soon as the screensaver appears.
            self.last_sent_ms = None;
        }
        self.showing = showing;
    }

    pub fn showing(&self) -> bool {
        self.showing
    }

    /// The photo to prepare now, if one is due. `files` is the folder's
    /// current listing; it's shuffled once per round.
    pub fn due(
        &mut self,
        now_ms: u64,
        every_secs: u32,
        files: impl FnOnce() -> Vec<PathBuf>,
    ) -> Option<PathBuf> {
        if !self.showing || self.preparing {
            return None;
        }
        if self
            .last_sent_ms
            .is_some_and(|at| now_ms.saturating_sub(at) < u64::from(every_secs) * 1000)
        {
            return None;
        }
        if self.next >= self.order.len() {
            self.order = files();
            self.shuffle();
            self.next = 0;
        }
        let path = self.order.get(self.next).cloned()?;
        self.next += 1;
        self.preparing = true;
        Some(path)
    }

    /// The photo is ready (or couldn't be read: `None`). Returns its id.
    pub fn prepared(&mut self, now_ms: u64, ok: bool) -> u32 {
        self.preparing = false;
        if ok {
            self.last_sent_ms = Some(now_ms);
        }
        self.next_id = self.next_id.wrapping_add(1).max(1);
        self.next_id
    }

    fn shuffle(&mut self) {
        for i in (1..self.order.len()).rev() {
            // xorshift64
            self.seed ^= self.seed << 13;
            self.seed ^= self.seed >> 7;
            self.seed ^= self.seed << 17;
            let j = (self.seed % (i as u64 + 1)) as usize;
            self.order.swap(i, j);
        }
    }
}

pub const PHOTO_EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "png", "heic", "heif", "webp", "gif", "bmp", "tif", "tiff",
];

/// The pictures in a folder (not recursive), sorted.
pub fn list_photos(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut photos: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            !path
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with('.'))
                && path.extension().is_some_and(|ext| {
                    PHOTO_EXTENSIONS.contains(&ext.to_string_lossy().to_lowercase().as_str())
                })
        })
        .collect();
    photos.sort();
    photos
}

/// Fills 480×480 (centre crop) and encodes a baseline JPEG under the device's limit.
pub fn prepare_photo(image: &image::RgbaImage) -> Option<Vec<u8>> {
    let square = image::DynamicImage::ImageRgba8(image.clone())
        .resize_to_fill(PHOTO_SIZE, PHOTO_SIZE, FilterType::Lanczos3)
        .to_rgb8();
    for quality in [85, 75, 65, 55, 45] {
        let mut out = Cursor::new(Vec::new());
        JpegEncoder::new_with_quality(&mut out, quality)
            .encode_image(&square)
            .ok()?;
        let jpeg = out.into_inner();
        if jpeg.len() <= MAX_PHOTO_BYTES {
            return Some(jpeg);
        }
    }
    None
}

pub fn chunks(id: u32, jpeg: &[u8]) -> Vec<HostMessage> {
    let len = jpeg.len() as u32;
    jpeg.chunks(ART_CHUNK_BYTES)
        .enumerate()
        .map(|(index, chunk)| HostMessage::SaverPhoto {
            id,
            len,
            ofs: (index * ART_CHUNK_BYTES) as u32,
            d: base64::engine::general_purpose::STANDARD.encode(chunk),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn at(h: u32, m: u32, s: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 12, 10)
            .unwrap()
            .and_hms_opt(h, m, s)
            .unwrap()
    }

    #[test]
    fn time_messages() {
        assert_eq!(
            time_message(at(21, 5, 30), false),
            HostMessage::Time {
                sec: 21 * 3600 + 5 * 60 + 30,
                h24: false,
                date: "Thursday, December 10".into()
            }
        );
        let HostMessage::Time { date, .. } = time_message(at(9, 0, 0), true) else {
            panic!()
        };
        assert_eq!(date, "Thursday, 10 December");
    }

    #[test]
    fn time_is_sent_once_a_minute_and_after_ready() {
        let mut sync = TimeSync::default();
        assert!(sync.tick(at(9, 0, 1), true).is_some());
        assert!(sync.tick(at(9, 0, 59), true).is_none());
        assert!(sync.tick(at(9, 1, 0), true).is_some());
        assert!(sync.tick(at(9, 1, 5), false).is_some(), "format changed");
        sync.device_ready();
        assert!(sync.tick(at(9, 1, 6), false).is_some());
    }

    fn files(n: usize) -> Vec<PathBuf> {
        (0..n).map(|i| PathBuf::from(format!("{i}.jpg"))).collect()
    }

    #[test]
    fn photos_only_while_the_photo_screensaver_shows() {
        let mut photos = Photos::new(7);
        assert_eq!(photos.due(0, 60, || files(3)), None);
        photos.saver(true, IdleMode::Clock);
        assert_eq!(photos.due(0, 60, || files(3)), None);
        photos.saver(true, IdleMode::Photos);
        assert!(photos.due(0, 60, || files(3)).is_some());
        // One at a time.
        assert_eq!(photos.due(1, 60, || files(3)), None);
        let id = photos.prepared(1_000, true);
        assert_eq!(id, 1);
        assert_eq!(photos.due(60_999, 60, || files(3)), None);
        assert!(photos.due(61_000, 60, || files(3)).is_some());
        photos.prepared(61_000, true);
        photos.saver(false, IdleMode::Photos);
        assert_eq!(photos.due(200_000, 60, || files(3)), None);
        // Coming back shows a new one at once.
        photos.saver(true, IdleMode::Photos);
        assert!(photos.due(200_001, 60, || files(3)).is_some());
    }

    #[test]
    fn every_photo_once_per_round_in_shuffled_order() {
        let mut photos = Photos::new(42);
        photos.saver(true, IdleMode::Photos);
        let mut seen = Vec::new();
        for round in 0..5u64 {
            let path = photos.due(round * 100_000, 60, || files(5)).unwrap();
            photos.prepared(round * 100_000, true);
            seen.push(path);
        }
        seen.sort();
        assert_eq!(seen, files(5));
    }

    #[test]
    fn an_empty_folder_sends_nothing() {
        let mut photos = Photos::new(1);
        photos.saver(true, IdleMode::Photos);
        assert_eq!(photos.due(0, 60, Vec::new), None);
    }

    #[test]
    fn a_failed_photo_tries_the_next_one_right_away() {
        let mut photos = Photos::new(3);
        photos.saver(true, IdleMode::Photos);
        photos.due(0, 60, || files(3)).unwrap();
        photos.prepared(0, false);
        assert!(photos.due(1, 60, || files(3)).is_some());
    }

    #[test]
    fn prepares_a_square_photo_under_the_limit() {
        let image = image::RgbaImage::from_fn(1200, 800, |x, y| {
            image::Rgba([
                (x * 7 % 256) as u8,
                (y * 13 % 256) as u8,
                ((x ^ y) % 256) as u8,
                255,
            ])
        });
        let jpeg = prepare_photo(&image).unwrap();
        assert!(jpeg.len() <= MAX_PHOTO_BYTES);
        assert!(jpeg.windows(2).any(|w| w == [0xFF, 0xC0]), "baseline");
        let decoded = image::load_from_memory(&jpeg).unwrap();
        assert_eq!(
            (decoded.width(), decoded.height()),
            (PHOTO_SIZE, PHOTO_SIZE)
        );
        let messages = chunks(4, &jpeg);
        assert!(
            messages
                .iter()
                .all(|m| crate::protocol::encode_host(m).len() < crate::protocol::MAX_LINE_BYTES)
        );
    }

    #[test]
    fn lists_pictures_only() {
        let dir = std::env::temp_dir().join(format!("deskscreen-photos-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["b.JPG", "a.png", "notes.txt", ".hidden.jpg", "c.heic"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        let names: Vec<String> = list_photos(&dir)
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["a.png", "b.JPG", "c.heic"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
