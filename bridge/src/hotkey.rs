//! Keyboard shortcuts for hotkey buttons: "cmd+shift+a" ↔ key code + flags,
//! posted as real key events (needs Accessibility permission).

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::OnceLock;

const KEYS_TSV: &str = include_str!("../../assets/keys.tsv");

/// Modifier names in canonical order, with their CGEventFlags masks.
pub const MODIFIERS: &[(&str, u64)] = &[
    ("cmd", 0x0010_0000),
    ("ctrl", 0x0004_0000),
    ("option", 0x0008_0000),
    ("shift", 0x0002_0000),
    ("fn", 0x0080_0000),
];

fn keys() -> &'static HashMap<String, u16> {
    static KEYS: OnceLock<HashMap<String, u16>> = OnceLock::new();
    KEYS.get_or_init(|| {
        KEYS_TSV
            .lines()
            .filter_map(|line| {
                let mut parts = line.split('\t');
                let name = parts.next()?;
                let code = u16::from_str_radix(parts.next()?.trim_start_matches("0x"), 16).ok()?;
                Some((name.to_owned(), code))
            })
            .collect()
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hotkey {
    pub key: u16,
    pub flags: u64,
}

/// "cmd+shift+a" → key code and modifier flags. Case-insensitive; `alt` and
/// `command`/`control` are accepted as aliases.
pub fn parse(text: &str) -> Result<Hotkey, String> {
    let tokens: Vec<String> = text
        .split('+')
        .map(|t| t.trim().to_ascii_lowercase())
        .filter(|t| !t.is_empty())
        .collect();
    let Some((key, modifiers)) = tokens.split_last() else {
        return Err("empty shortcut".into());
    };
    let mut flags = 0;
    for modifier in modifiers {
        let canonical = match modifier.as_str() {
            "command" | "cmd" => "cmd",
            "control" | "ctrl" => "ctrl",
            "alt" | "option" | "opt" => "option",
            "shift" => "shift",
            "fn" => "fn",
            other => return Err(format!("unknown modifier \"{other}\"")),
        };
        flags |= MODIFIERS
            .iter()
            .find(|(name, _)| *name == canonical)
            .map_or(0, |m| m.1);
    }
    let code = *keys()
        .get(key.as_str())
        .ok_or_else(|| format!("unknown key \"{key}\""))?;
    Ok(Hotkey { key: code, flags })
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceCreate(state: i32) -> *mut c_void;
    fn CGEventCreateKeyboardEvent(source: *mut c_void, key: u16, down: bool) -> *mut c_void;
    fn CGEventSetFlags(event: *mut c_void, flags: u64);
    fn CGEventPost(tap: u32, event: *mut c_void);
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(object: *const c_void);
    fn CFDictionaryCreate(
        allocator: *const c_void,
        keys: *const *const c_void,
        values: *const *const c_void,
        count: isize,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> *const c_void;
    static kCFTypeDictionaryKeyCallBacks: u8;
    static kCFTypeDictionaryValueCallBacks: u8;
    static kCFBooleanTrue: *const c_void;
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> bool;
    fn AXIsProcessTrustedWithOptions(options: *const c_void) -> bool;
    static kAXTrustedCheckOptionPrompt: *const c_void;
}

/// Whether this process may post keystrokes (System Settings → Privacy &
/// Security → Accessibility).
pub fn accessibility_granted() -> bool {
    // SAFETY: a pure query with no arguments.
    unsafe { AXIsProcessTrusted() }
}

/// Shows macOS's "would like to control this computer" prompt if needed.
pub fn request_accessibility() -> bool {
    // SAFETY: a one-entry CFDictionary of CF constants, released after use.
    unsafe {
        let keys = [kAXTrustedCheckOptionPrompt];
        let values = [kCFBooleanTrue];
        let options = CFDictionaryCreate(
            std::ptr::null(),
            keys.as_ptr(),
            values.as_ptr(),
            1,
            (&raw const kCFTypeDictionaryKeyCallBacks).cast(),
            (&raw const kCFTypeDictionaryValueCallBacks).cast(),
        );
        let trusted = AXIsProcessTrustedWithOptions(options);
        CFRelease(options);
        trusted
    }
}

/// Presses and releases the shortcut. `false` without Accessibility permission.
pub fn post(hotkey: Hotkey) -> bool {
    if !accessibility_granted() {
        return false;
    }
    // SAFETY: CoreGraphics objects created here and released here; a null
    // source is allowed but a HID-state source makes modifiers reliable.
    unsafe {
        let source = CGEventSourceCreate(1); // kCGEventSourceStateHIDSystemState
        for down in [true, false] {
            let event = CGEventCreateKeyboardEvent(source, hotkey.key, down);
            if event.is_null() {
                continue;
            }
            CGEventSetFlags(event, hotkey.flags);
            CGEventPost(0, event); // kCGHIDEventTap
            CFRelease(event);
        }
        if !source.is_null() {
            CFRelease(source);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_shortcuts() {
        assert_eq!(
            parse("cmd+shift+a"),
            Ok(Hotkey {
                key: 0x00,
                flags: 0x0012_0000
            })
        );
        assert_eq!(
            parse("Command + Option + Space"),
            Ok(Hotkey {
                key: 0x31,
                flags: 0x0018_0000
            })
        );
        assert_eq!(parse("ctrl+alt+delete").unwrap().key, 0x33);
        assert_eq!(
            parse("f5"),
            Ok(Hotkey {
                key: 0x60,
                flags: 0
            })
        );
        assert_eq!(parse("cmd+up").unwrap().key, 0x7E);
    }

    #[test]
    fn rejects_bad_shortcuts() {
        assert!(parse("").is_err());
        assert!(parse("cmd+").is_err());
        assert!(parse("hyper+a").unwrap_err().contains("modifier"));
        assert!(parse("cmd+banana").unwrap_err().contains("key"));
    }

    #[test]
    fn key_table_covers_letters_digits_and_f_keys() {
        for c in 'a'..='z' {
            assert!(keys().contains_key(&c.to_string()), "{c}");
        }
        for d in 0..=9 {
            assert!(keys().contains_key(&d.to_string()), "{d}");
        }
        for f in 1..=20 {
            assert!(keys().contains_key(&format!("f{f}")), "f{f}");
        }
    }
}
