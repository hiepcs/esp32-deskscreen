//! Keystrokes with SendInput. Windows needs no permission for this (but can't
//! type into apps running as administrator).

use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_SHIFT,
};

use crate::hotkey::Hotkey;

/// Keys that need the "extended" flag (arrows, navigation block, Win…).
fn is_extended(vk: u16) -> bool {
    matches!(vk, 0x21..=0x28 | 0x2D | 0x2E | 0x5B | 0x5C | 0x5D | 0x6F | 0x90 | 0xAD..=0xB7)
}

fn key(vk: u16, up: bool) -> INPUT {
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    if is_extended(vk) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// Modifier keys to hold for a hotkey: ⌘ is the Windows key, ⌥ is Alt.
pub fn modifier_keys(hotkey: &Hotkey) -> Vec<u16> {
    let m = hotkey.modifiers;
    let mut keys = Vec::new();
    if m.ctrl {
        keys.push(VK_CONTROL.0);
    }
    if m.option {
        keys.push(VK_MENU.0);
    }
    if m.shift {
        keys.push(VK_SHIFT.0);
    }
    if m.cmd {
        keys.push(VK_LWIN.0);
    }
    keys
}

/// The full press/release sequence for a hotkey.
pub fn sequence(hotkey: &Hotkey) -> Vec<(u16, bool)> {
    let modifiers = modifier_keys(hotkey);
    let mut events: Vec<(u16, bool)> = modifiers.iter().map(|&vk| (vk, false)).collect();
    events.push((hotkey.key.windows, false));
    events.push((hotkey.key.windows, true));
    events.extend(modifiers.iter().rev().map(|&vk| (vk, true)));
    events
}

fn send(events: &[(u16, bool)]) -> bool {
    let inputs: Vec<INPUT> = events.iter().map(|&(vk, up)| key(vk, up)).collect();
    // SAFETY: a slice of fully initialised INPUT structs.
    let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    sent as usize == inputs.len()
}

pub fn post_hotkey(hotkey: &Hotkey) -> bool {
    if hotkey.key.windows == 0 {
        crate::log!("hotkey: that key has no Windows equivalent");
        return false;
    }
    send(&sequence(hotkey))
}

/// Presses and releases one key (media keys and the like).
pub fn tap_key(vk: u16) -> bool {
    send(&[(vk, false), (vk, true)])
}

/// Taps Alt: Windows lets an app that just "received input" take the focus.
pub fn tap_alt() {
    send(&[(VK_MENU.0, false), (VK_MENU.0, true)]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presses_modifiers_around_the_key() {
        let hotkey = crate::hotkey::parse("ctrl+shift+m").unwrap();
        assert_eq!(
            sequence(&hotkey),
            vec![
                (0x11, false),
                (0x10, false),
                (0x4D, false),
                (0x4D, true),
                (0x10, true),
                (0x11, true)
            ]
        );
        let hotkey = crate::hotkey::parse("option+a").unwrap();
        assert_eq!(sequence(&hotkey)[0], (0x12, false));
    }
}
