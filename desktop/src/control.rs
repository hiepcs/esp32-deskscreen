//! Debug control of a running bridge: `deskscreen-bridge snapshot|tap` drop a
//! request file that the bridge picks up on its next tick.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use base64::Engine;

pub const SCREEN: u32 = 480;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    Snapshot(PathBuf),
    Tap {
        x: u16,
        y: u16,
    },
    /// A 1 s press.
    Hold {
        x: u16,
        y: u16,
    },
    Swipe {
        x1: u16,
        y1: u16,
        x2: u16,
        y2: u16,
    },
    TouchLog(bool),
    /// Debug: one raw JSON line for the device.
    Raw(String),
    /// Write the bundled firmware to the screen.
    UpdateScreen,
}

pub fn encode(request: &Request) -> String {
    match request {
        Request::Snapshot(path) => format!("snap {}", path.display()),
        Request::Tap { x, y } => format!("tap {x} {y}"),
        Request::Hold { x, y } => format!("hold {x} {y}"),
        Request::TouchLog(on) => format!("touchlog {}", if *on { "on" } else { "off" }),
        Request::Swipe { x1, y1, x2, y2 } => format!("swipe {x1} {y1} {x2} {y2}"),
        Request::Raw(line) => format!("send {line}"),
        Request::UpdateScreen => "update-screen".into(),
    }
}

pub fn parse(text: &str) -> Option<Request> {
    let text = text.trim();
    if let Some(line) = text.strip_prefix("send ") {
        return Some(Request::Raw(line.to_owned()));
    }
    if let Some(path) = text.strip_prefix("snap ") {
        return Some(Request::Snapshot(PathBuf::from(path)));
    }
    match text {
        "update-screen" => return Some(Request::UpdateScreen),
        "touchlog on" => return Some(Request::TouchLog(true)),
        "touchlog off" => return Some(Request::TouchLog(false)),
        _ => {}
    }
    let (kind, rest) = text.split_once(' ')?;
    let numbers: Vec<u16> = rest
        .split_whitespace()
        .map(|part| part.parse().ok().filter(|n| u32::from(*n) < SCREEN))
        .collect::<Option<_>>()?;
    match (kind, numbers.as_slice()) {
        ("tap", &[x, y]) => Some(Request::Tap { x, y }),
        ("hold", &[x, y]) => Some(Request::Hold { x, y }),
        ("swipe", &[x1, y1, x2, y2]) => Some(Request::Swipe { x1, y1, x2, y2 }),
        _ => None,
    }
}

pub fn request_file(support_dir: &Path) -> PathBuf {
    support_dir.join("control.req")
}

pub fn submit(support_dir: &Path, request: &Request) -> io::Result<()> {
    fs::create_dir_all(support_dir)?;
    fs::write(request_file(support_dir), encode(request))
}

/// Take a pending request, if any.
pub fn take(support_dir: &Path) -> Option<Request> {
    let path = request_file(support_dir);
    let text = fs::read_to_string(&path).ok()?;
    let _ = fs::remove_file(&path);
    parse(&text)
}

/// Collects `debug.row`s into an image.
pub struct Snapshot {
    pub out: PathBuf,
    pub started: std::time::Instant,
    pub retried: bool,
    rows: Vec<Option<Vec<u8>>>,
}

impl Snapshot {
    pub fn new(out: PathBuf) -> Self {
        Self {
            out,
            started: std::time::Instant::now(),
            retried: false,
            rows: vec![None; SCREEN as usize],
        }
    }

    pub fn rows_received(&self) -> usize {
        self.rows.iter().filter(|row| row.is_some()).count()
    }

    /// Returns true once every row has arrived.
    pub fn add_row(&mut self, y: u16, base64_rgb565: &str) -> bool {
        let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(base64_rgb565) else {
            return false;
        };
        if let Some(row) = self.rows.get_mut(usize::from(y))
            && bytes.len() == SCREEN as usize * 2
        {
            *row = Some(bytes);
        }
        self.rows.iter().all(Option::is_some)
    }

    pub fn to_image(&self) -> image::RgbImage {
        image::RgbImage::from_fn(SCREEN, SCREEN, |x, y| {
            let Some(row) = &self.rows[y as usize] else {
                return image::Rgb([255, 0, 255]);
            };
            let i = x as usize * 2;
            rgb565_to_rgb(u16::from_le_bytes([row[i], row[i + 1]]))
        })
    }
}

pub fn rgb565_to_rgb(pixel: u16) -> image::Rgb<u8> {
    let r = (pixel >> 11) & 0x1F;
    let g = (pixel >> 5) & 0x3F;
    let b = pixel & 0x1F;
    image::Rgb([
        (r * 255 / 31) as u8,
        (g * 255 / 63) as u8,
        (b * 255 / 31) as u8,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_round_trip() {
        for request in [
            Request::Snapshot("/tmp/a b.png".into()),
            Request::Tap { x: 240, y: 394 },
            Request::Hold { x: 240, y: 240 },
            Request::TouchLog(true),
            Request::TouchLog(false),
            Request::Swipe {
                x1: 400,
                y1: 240,
                x2: 80,
                y2: 240,
            },
        ] {
            assert_eq!(parse(&encode(&request)), Some(request));
        }
        assert_eq!(parse("tap 480 0"), None);
        assert_eq!(parse("tap 1"), None);
        assert_eq!(parse("swipe 1 2 3"), None);
        assert_eq!(parse("rm -rf"), None);
    }

    #[test]
    fn converts_rgb565() {
        assert_eq!(rgb565_to_rgb(0xF800), image::Rgb([255, 0, 0]));
        assert_eq!(rgb565_to_rgb(0x07E0), image::Rgb([0, 255, 0]));
        assert_eq!(rgb565_to_rgb(0x001F), image::Rgb([0, 0, 255]));
        assert_eq!(rgb565_to_rgb(0xFFFF), image::Rgb([255, 255, 255]));
    }

    #[test]
    fn snapshot_completes_when_every_row_arrives() {
        let mut snapshot = Snapshot::new("/tmp/x.png".into());
        let row = base64::engine::general_purpose::STANDARD.encode([0xFF_u8; 960]);
        for y in 0..479 {
            assert!(!snapshot.add_row(y, &row));
        }
        assert!(!snapshot.add_row(0, "short"));
        assert!(snapshot.add_row(479, &row));
        assert_eq!(
            snapshot.to_image().get_pixel(10, 10),
            &image::Rgb([255, 255, 255])
        );
    }
}
