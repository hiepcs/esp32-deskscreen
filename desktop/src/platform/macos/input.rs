//! Keystrokes via CoreGraphics events; needs Accessibility permission.

use std::ffi::c_void;

use crate::hotkey::Hotkey;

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

/// CGEventFlags for the hotkey's modifiers.
fn flags(hotkey: &Hotkey) -> u64 {
    let m = hotkey.modifiers;
    let mut flags = 0;
    if m.cmd {
        flags |= 0x0010_0000;
    }
    if m.ctrl {
        flags |= 0x0004_0000;
    }
    if m.option {
        flags |= 0x0008_0000;
    }
    if m.shift {
        flags |= 0x0002_0000;
    }
    if m.function {
        flags |= 0x0080_0000;
    }
    flags
}

/// Presses and releases the shortcut. `false` without Accessibility permission.
pub fn post_hotkey(hotkey: &Hotkey) -> bool {
    if !accessibility_granted() {
        return false;
    }
    // SAFETY: CoreGraphics objects created here and released here; a HID-state
    // source makes modifiers reliable.
    unsafe {
        let source = CGEventSourceCreate(1); // kCGEventSourceStateHIDSystemState
        for down in [true, false] {
            let event = CGEventCreateKeyboardEvent(source, hotkey.key.mac, down);
            if event.is_null() {
                continue;
            }
            CGEventSetFlags(event, flags(hotkey));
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
    #[test]
    fn modifier_flags() {
        let h = crate::hotkey::parse("cmd+shift+a").unwrap();
        assert_eq!(super::flags(&h), 0x0012_0000);
        let h = crate::hotkey::parse("option+space").unwrap();
        assert_eq!(super::flags(&h), 0x0008_0000);
    }
}
