//! Keyboard shortcuts for hotkey buttons: "cmd+shift+a" ↔ a key and modifiers.
//! Posting them is per platform (`platform::post_hotkey`).
//!
//! Modifier names are the same on both systems: `cmd` is ⌘ on a Mac and the
//! Windows key on Windows; `option` is ⌥ / Alt.

use std::collections::HashMap;
use std::sync::OnceLock;

const KEYS_TSV: &str = include_str!("../../assets/keys.tsv");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyCodes {
    pub mac: u16,
    pub windows: u16,
}

fn keys() -> &'static HashMap<String, KeyCodes> {
    static KEYS: OnceLock<HashMap<String, KeyCodes>> = OnceLock::new();
    KEYS.get_or_init(|| {
        KEYS_TSV
            .lines()
            .filter_map(|line| {
                let parts: Vec<&str> = line.split('\t').collect();
                let code =
                    |i: usize| u16::from_str_radix(parts.get(i)?.trim_start_matches("0x"), 16).ok();
                Some((
                    parts.first()?.to_string(),
                    KeyCodes {
                        mac: code(1)?,
                        windows: code(3)?,
                    },
                ))
            })
            .collect()
    })
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub cmd: bool,
    pub ctrl: bool,
    pub option: bool,
    pub shift: bool,
    pub function: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hotkey {
    pub key: KeyCodes,
    pub modifiers: Modifiers,
}

/// "cmd+shift+a" → key and modifiers. Case-insensitive; `alt`/`win`/`super`,
/// `command`/`control` are accepted as aliases.
pub fn parse(text: &str) -> Result<Hotkey, String> {
    let tokens: Vec<String> = text
        .split('+')
        .map(|t| t.trim().to_ascii_lowercase())
        .filter(|t| !t.is_empty())
        .collect();
    let Some((key, names)) = tokens.split_last() else {
        return Err("empty shortcut".into());
    };
    let mut modifiers = Modifiers::default();
    for name in names {
        match name.as_str() {
            "command" | "cmd" | "win" | "super" | "meta" => modifiers.cmd = true,
            "control" | "ctrl" => modifiers.ctrl = true,
            "alt" | "option" | "opt" => modifiers.option = true,
            "shift" => modifiers.shift = true,
            "fn" => modifiers.function = true,
            other => return Err(format!("unknown modifier \"{other}\"")),
        }
    }
    let key = *keys()
        .get(key.as_str())
        .ok_or_else(|| format!("unknown key \"{key}\""))?;
    Ok(Hotkey { key, modifiers })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_shortcuts() {
        let h = parse("cmd+shift+a").unwrap();
        assert_eq!(
            h.key,
            KeyCodes {
                mac: 0x00,
                windows: 0x41
            }
        );
        assert!(h.modifiers.cmd && h.modifiers.shift && !h.modifiers.ctrl);
        let h = parse("Control + Alt + Delete").unwrap();
        assert_eq!(h.key.windows, 0x08);
        assert!(h.modifiers.ctrl && h.modifiers.option);
        assert_eq!(
            parse("f5").unwrap().key,
            KeyCodes {
                mac: 0x60,
                windows: 0x74
            }
        );
        assert_eq!(parse("win+up").unwrap().key.mac, 0x7E);
    }

    #[test]
    fn rejects_bad_shortcuts() {
        assert!(parse("").is_err());
        assert!(parse("cmd+").is_err());
        assert!(parse("hyper+a").unwrap_err().contains("modifier"));
        assert!(parse("cmd+banana").unwrap_err().contains("key"));
    }

    #[test]
    fn key_table_covers_letters_digits_and_f_keys_on_both_systems() {
        for name in ('a'..='z')
            .map(String::from)
            .chain((0..=9).map(|d| d.to_string()))
            .chain((1..=20).map(|f| format!("f{f}")))
        {
            let codes = keys().get(&name).unwrap_or_else(|| panic!("{name}"));
            assert_ne!(codes.windows, 0, "{name}");
        }
    }
}
