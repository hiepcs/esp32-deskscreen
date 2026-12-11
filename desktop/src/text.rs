//! Reduce arbitrary text to the characters the device font contains.
//!
//! The ranges here must match `firmware/fonts/generate.sh`.

use unicode_normalization::UnicodeNormalization;

pub const MAX_CHARS: usize = 120;

const FONT_RANGES: &[(u32, u32)] = &[
    (0x20, 0x7E),     // Basic Latin
    (0xA0, 0xFF),     // Latin-1 Supplement
    (0x100, 0x17F),   // Latin Extended-A (Đ đ, Ă ă, …)
    (0x1A0, 0x1B0),   // Ơ ơ … Ư ư
    (0x1EA0, 0x1EF9), // Vietnamese precomposed letters
    (0x2013, 0x2014), // – —
    (0x2018, 0x2019), // ‘ ’
    (0x201C, 0x201D), // “ ”
    (0x2022, 0x2022), // •
    (0x2026, 0x2026), // …
];

pub fn in_font(c: char) -> bool {
    let code = c as u32;
    FONT_RANGES
        .iter()
        .any(|&(low, high)| (low..=high).contains(&code))
}

/// NFC-normalise, keep characters the font has, strip diacritics from ones it
/// doesn't, replace any other run with a single `?`, collapse whitespace and
/// cap the length.
pub fn to_device_text(input: &str) -> String {
    let mut out = String::new();
    let mut last_was_unknown = false;
    for c in input.nfc() {
        let c = if c.is_whitespace() || c.is_control() {
            ' '
        } else {
            c
        };
        if c == ' ' && (out.is_empty() || out.ends_with(' ')) {
            continue;
        }
        if in_font(c) {
            out.push(c);
            last_was_unknown = false;
            continue;
        }
        let base: String = c.to_string().nfd().filter(|d| in_font(*d)).collect();
        if !base.is_empty() {
            out.push_str(&base);
            last_was_unknown = false;
        } else if !last_was_unknown {
            out.push('?');
            last_was_unknown = true;
        }
    }
    let trimmed = out.trim_end();
    if trimmed.chars().count() <= MAX_CHARS {
        return trimmed.to_owned();
    }
    let mut capped: String = trimmed.chars().take(MAX_CHARS - 1).collect();
    capped.push('…');
    capped
}

/// Regions that usually show a 12-hour clock (`en_US`, `en-AU`…).
pub fn region_uses_12_hour_clock(locale: &str) -> bool {
    const REGIONS: &[&str] = &[
        "US", "CA", "AU", "NZ", "PH", "IN", "PK", "BD", "EG", "SA", "CO", "MX", "SV", "HN", "NI",
        "MY",
    ];
    let region = locale
        .split(['_', '-', '@', '.'])
        .nth(1)
        .unwrap_or_default();
    REGIONS.contains(&region)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_vietnamese() {
        assert_eq!(to_device_text("ANH LÀ THẰNG TỒI"), "ANH LÀ THẰNG TỒI");
        assert_eq!(
            to_device_text("GIỮA MỘT VẠN NGƯỜI (MỞ RỘNG)"),
            "GIỮA MỘT VẠN NGƯỜI (MỞ RỘNG)"
        );
        assert_eq!(to_device_text("Đen Vâu – Đi Về Nhà"), "Đen Vâu – Đi Về Nhà");
    }

    #[test]
    fn composes_decomposed_input() {
        // "Ư" + combining acute, as some sources send it.
        assert_eq!(to_device_text("U\u{031B}\u{0301}C"), "ỨC");
    }

    #[test]
    fn strips_marks_the_font_lacks() {
        // Latin Extended-B / Additional letters outside the subset fall back to the base letter.
        assert_eq!(to_device_text("Ǎ ḃ"), "A b");
    }

    #[test]
    fn replaces_unsupported_runs_with_one_question_mark() {
        assert_eq!(to_device_text("夜に駆ける - YOASOBI"), "? - YOASOBI");
        assert_eq!(to_device_text("Hi 🎵🎵 there"), "Hi ? there");
    }

    #[test]
    fn collapses_whitespace_and_controls() {
        assert_eq!(to_device_text("  a\t\n b  "), "a b");
    }

    #[test]
    fn caps_length() {
        let long = "a".repeat(500);
        let out = to_device_text(&long);
        assert_eq!(out.chars().count(), MAX_CHARS);
        assert!(out.ends_with('…'));
    }
}
