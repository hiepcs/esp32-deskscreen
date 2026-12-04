//! Real app icons for Quick actions buttons: rendered by macOS, composited
//! onto the button colour, sent to the device as a small baseline JPEG.

use std::io::Cursor;
use std::process::Command;

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{Rgb, RgbImage, RgbaImage};

/// Icon edge on the device, in pixels.
pub const ICON_SIZE: u32 = 64;
/// Keeps one `qa.icon` line (base64) well under the protocol's line limit.
pub const MAX_JPEG_BYTES: usize = 3600;

const RENDER_SCRIPT: &str = r#"
function run(argv) {
  ObjC.import('AppKit');
  const target = argv[0], out = argv[1], size = 128;
  const ws = $.NSWorkspace.sharedWorkspace;
  let path = target;
  if (!target.endsWith('.app')) {
    const found = ws.fullPathForApplication(target);
    if (!found || found.isNil()) return 'notfound';
    path = found.js;
  }
  if (!$.NSFileManager.defaultManager.fileExistsAtPath(path)) return 'notfound';
  const img = ws.iconForFile(path);
  const rep = $.NSBitmapImageRep.alloc.initWithBitmapDataPlanesPixelsWidePixelsHighBitsPerSampleSamplesPerPixelHasAlphaIsPlanarColorSpaceNameBytesPerRowBitsPerPixel(
    null, size, size, 8, 4, true, false, $.NSDeviceRGBColorSpace, 0, 0);
  $.NSGraphicsContext.saveGraphicsState;
  $.NSGraphicsContext.setCurrentContext($.NSGraphicsContext.graphicsContextWithBitmapImageRep(rep));
  img.drawInRectFromRectOperationFraction($.NSMakeRect(0, 0, size, size), $.NSZeroRect, $.NSCompositingOperationCopy, 1);
  $.NSGraphicsContext.restoreGraphicsState;
  const png = rep.representationUsingTypeProperties($.NSBitmapImageFileTypePNG, $());
  return png.writeToFileAtomically($(out), true) ? 'ok' : 'failed';
}
"#;

/// Asks macOS for the icon of the app an `open` target names (an app name or
/// an .app path). `None` if it isn't an app.
pub fn render(target: &str) -> Option<RgbaImage> {
    let target = target.trim();
    if target.is_empty() || target.contains("://") {
        return None;
    }
    let expanded = match (target.strip_prefix("~/"), std::env::var("HOME")) {
        (Some(rest), Ok(home)) => format!("{home}/{rest}"),
        _ => target.to_owned(),
    };
    if expanded.starts_with('/') && !expanded.ends_with(".app") {
        return None; // a folder or file, not an app
    }
    // Unique per render: several icons render at once on separate threads.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let out = std::env::temp_dir().join(format!("deskscreen-icon-{}-{n}.png", std::process::id()));
    let status = Command::new("/usr/bin/osascript")
        .args(["-l", "JavaScript", "-e", RENDER_SCRIPT, &expanded])
        .arg(&out)
        .output()
        .ok()?;
    let rendered = String::from_utf8_lossy(&status.stdout).trim() == "ok";
    let image = rendered.then(|| image::open(&out).ok()).flatten();
    let _ = std::fs::remove_file(&out);
    Some(image?.to_rgba8())
}

/// Scales `icon` to `ICON_SIZE`, puts it on `background` (0xRRGGBB) and
/// encodes a baseline JPEG small enough for one protocol line.
pub fn compose(icon: &RgbaImage, background: u32) -> Vec<u8> {
    let scaled = image::imageops::resize(icon, ICON_SIZE, ICON_SIZE, FilterType::Lanczos3);
    let bg = [
        (background >> 16) as u8,
        (background >> 8) as u8,
        background as u8,
    ];
    let flat = RgbImage::from_fn(ICON_SIZE, ICON_SIZE, |x, y| {
        let p = scaled.get_pixel(x, y).0;
        let a = u32::from(p[3]);
        let mix = |c: u8, b: u8| ((u32::from(c) * a + u32::from(b) * (255 - a)) / 255) as u8;
        Rgb([mix(p[0], bg[0]), mix(p[1], bg[1]), mix(p[2], bg[2])])
    });
    for quality in [90, 80, 70, 60, 50] {
        let mut out = Cursor::new(Vec::new());
        JpegEncoder::new_with_quality(&mut out, quality)
            .encode_image(&flat)
            .expect("encoding an in-memory image");
        let bytes = out.into_inner();
        if bytes.len() <= MAX_JPEG_BYTES {
            return bytes;
        }
    }
    let mut out = Cursor::new(Vec::new());
    JpegEncoder::new_with_quality(&mut out, 40)
        .encode_image(&flat)
        .expect("encoding");
    out.into_inner()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rounded_square() -> RgbaImage {
        // Opaque red square with transparent corners, like a macOS app icon.
        RgbaImage::from_fn(128, 128, |x, y| {
            let corner = !(16..=111).contains(&x) && !(16..=111).contains(&y);
            if corner {
                image::Rgba([0, 0, 0, 0])
            } else {
                image::Rgba([220, 30, 40, 255])
            }
        })
    }

    #[test]
    fn composes_a_small_baseline_jpeg_on_the_button_colour() {
        let jpeg = compose(&rounded_square(), 0x2C2F34);
        assert!(jpeg.len() <= MAX_JPEG_BYTES, "{} bytes", jpeg.len());
        assert!(
            jpeg.windows(2).any(|w| w == [0xFF, 0xC0]),
            "baseline (SOF0)"
        );
        let decoded = image::load_from_memory(&jpeg).unwrap().to_rgb8();
        assert_eq!(decoded.dimensions(), (ICON_SIZE, ICON_SIZE));
        let corner = decoded.get_pixel(1, 1).0;
        let centre = decoded.get_pixel(32, 32).0;
        assert!(
            corner[0].abs_diff(0x2C) < 12 && corner[2].abs_diff(0x34) < 12,
            "{corner:?}"
        );
        assert!(centre[0] > 180 && centre[1] < 70, "{centre:?}");
    }

    #[test]
    fn urls_and_folders_are_not_apps() {
        assert!(render("https://example.com").is_none());
        assert!(render("~/Downloads").is_none());
        assert!(render("").is_none());
    }

    #[test]
    fn concurrent_renders_get_their_own_icons() {
        let apps = [
            "/System/Applications/Calculator.app",
            "/System/Applications/Notes.app",
        ];
        let handles: Vec<_> = apps
            .into_iter()
            .map(|app| std::thread::spawn(move || render(app).expect("icon")))
            .collect();
        let icons: Vec<RgbaImage> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        assert_ne!(icons[0].as_raw(), icons[1].as_raw());
        for (app, icon) in apps.iter().zip(&icons) {
            assert_eq!(render(app).unwrap().as_raw(), icon.as_raw(), "{app}");
        }
    }

    #[test]
    fn renders_a_system_app() {
        let icon = render("/System/Applications/Calculator.app").expect("Calculator's icon");
        assert_eq!(icon.dimensions(), (128, 128));
        assert!(render("No Such App Anywhere").is_none());
    }
}
