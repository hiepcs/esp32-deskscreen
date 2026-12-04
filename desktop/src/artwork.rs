//! Turn source artwork into the 240×240 baseline JPEG the device decodes.

use std::io::Cursor;

use base64::Engine;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;

use crate::protocol::{ART_CHUNK_BYTES, HostMessage};

pub const ART_SIZE: u32 = 240;
const JPEG_QUALITY: u8 = 82;

/// Decode, centre-crop to a square, resize and re-encode. `None` if the source
/// isn't an image we can read.
pub fn prepare(source: &[u8]) -> Option<Vec<u8>> {
    let image = image::load_from_memory(source).ok()?;
    let square = image.resize_to_fill(ART_SIZE, ART_SIZE, FilterType::Lanczos3);
    let mut out = Cursor::new(Vec::new());
    JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY)
        .encode_image(&square.to_rgb8())
        .ok()?;
    Some(out.into_inner())
}

pub fn chunks(id: u32, jpeg: &[u8]) -> Vec<HostMessage> {
    let len = jpeg.len() as u32;
    jpeg.chunks(ART_CHUNK_BYTES)
        .enumerate()
        .map(|(index, chunk)| HostMessage::Art {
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
    use crate::protocol::{MAX_LINE_BYTES, encode_host};

    fn sample_png(width: u32, height: u32) -> Vec<u8> {
        let image = image::RgbImage::from_fn(width, height, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
        });
        let mut out = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image)
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn prepares_square_baseline_jpeg() {
        let jpeg = prepare(&sample_png(640, 480)).unwrap();
        assert_eq!(&jpeg[..2], &[0xFF, 0xD8]);
        // SOF0 marker = baseline; tjpgd cannot decode progressive (SOF2).
        assert!(jpeg.windows(2).any(|w| w == [0xFF, 0xC0]));
        assert!(!jpeg.windows(2).any(|w| w == [0xFF, 0xC2]));
        let decoded = image::load_from_memory(&jpeg).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (ART_SIZE, ART_SIZE));
    }

    #[test]
    fn rejects_non_images() {
        assert_eq!(prepare(b"not an image"), None);
    }

    #[test]
    fn chunks_cover_the_image_and_fit_the_line_limit() {
        let jpeg: Vec<u8> = (0..10_000u32).map(|i| i as u8).collect();
        let messages = chunks(7, &jpeg);
        assert_eq!(messages.len(), 4);
        let mut rebuilt = Vec::new();
        for message in &messages {
            assert!(encode_host(message).len() < MAX_LINE_BYTES);
            let HostMessage::Art { id, len, ofs, d } = message else {
                panic!()
            };
            assert_eq!((*id, *len, *ofs as usize), (7, 10_000, rebuilt.len()));
            rebuilt.extend(base64::engine::general_purpose::STANDARD.decode(d).unwrap());
        }
        assert_eq!(rebuilt, jpeg);
    }
}
