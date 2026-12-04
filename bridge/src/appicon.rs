//! Button pictures (app icons, custom images): composited onto the button
//! colour and encoded as the small baseline JPEG the device decodes.

use std::io::Cursor;

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{Rgb, RgbImage, RgbaImage};

/// Icon edge on the device, in pixels.
pub const ICON_SIZE: u32 = 64;
/// Keeps one `qa.icon` line (base64) well under the protocol's line limit.
pub const MAX_JPEG_BYTES: usize = 3600;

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
}
