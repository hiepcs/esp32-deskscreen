//! Reads a call app's mute state from its window through the Accessibility
//! API, the way a screen reader would: find a control labelled "Mute…" or
//! "Unmute…". Needs the bridge's Accessibility permission. Best effort: apps
//! that redesign their windows can break it, and then the state is unknown.

use std::ffi::c_void;
use std::time::{Duration, Instant};

use core_foundation::array::{CFArray, CFArrayRef};
use core_foundation::base::{CFType, CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::string::{CFString, CFStringRef};

type AXUIElementRef = *const c_void;

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXUIElementCreateApplication(pid: i32) -> AXUIElementRef;
    fn AXUIElementCopyAttributeValue(
        element: AXUIElementRef,
        attribute: CFStringRef,
        value: *mut CFTypeRef,
    ) -> i32;
    fn AXUIElementSetAttributeValue(
        element: AXUIElementRef,
        attribute: CFStringRef,
        value: CFTypeRef,
    ) -> i32;
    fn AXUIElementSetMessagingTimeout(element: AXUIElementRef, seconds: f32) -> i32;
    fn AXUIElementPerformAction(element: AXUIElementRef, action: CFStringRef) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRetain(object: CFTypeRef) -> CFTypeRef;
    fn CFRelease(object: CFTypeRef);
}

/// Limits so a huge window (Electron apps expose their whole page) can't stall us.
const MAX_NODES: usize = 4000;
const MAX_DEPTH: usize = 40;
const BUDGET: Duration = Duration::from_millis(400);

/// What a label says about the mute state, if anything. Only microphone
/// controls count: "Mute mic", "Unmute audio", a bare "Mute" / "Unmute"
/// (optionally with a shortcut hint), never "Mute conversation" and the like.
pub fn classify(label: &str) -> Option<bool> {
    let label = label.trim().to_lowercase();
    let about_mic = |rest: &str| {
        let rest = rest.trim();
        rest.is_empty()
            || rest.starts_with('(')
            || ["mic", "microphone", "audio", "my audio", "your mic"]
                .iter()
                .any(|w| rest.starts_with(w))
    };
    for (prefix, muted) in [
        ("unmute", true),
        ("turn on mic", true),
        ("turn on your mic", true),
        ("turn on microphone", true),
        ("mute", false),
        ("turn off mic", false),
        ("turn off your mic", false),
        ("turn off microphone", false),
    ] {
        if let Some(rest) = label.strip_prefix(prefix) {
            let turn = prefix.starts_with("turn");
            return (turn || about_mic(rest)).then_some(muted);
        }
    }
    None
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Probe {
    /// `Some(true)` = muted, `Some(false)` = live, `None` = no mute control found.
    pub muted: Option<bool>,
    pub label: Option<String>,
    /// Where it was found: "menu" or "window".
    pub source: Option<&'static str>,
    pub nodes: usize,
    /// Debug: every label seen that mentions mute / mic / audio, with its role.
    pub seen: Vec<String>,
}

struct Element(AXUIElementRef);

impl Drop for Element {
    fn drop(&mut self) {
        // SAFETY: we own one reference to this element.
        unsafe { CFRelease(self.0) }
    }
}

impl Element {
    fn attribute(&self, name: &str) -> Option<CFType> {
        let key = CFString::new(name);
        let mut value: CFTypeRef = std::ptr::null();
        // SAFETY: valid element and key; on success we own `value` (Copy rule).
        let status =
            unsafe { AXUIElementCopyAttributeValue(self.0, key.as_concrete_TypeRef(), &mut value) };
        if status != 0 || value.is_null() {
            return None;
        }
        // SAFETY: `value` is a +1 CF object we now hand to CFType.
        Some(unsafe { CFType::wrap_under_create_rule(value) })
    }

    fn string(&self, name: &str) -> Option<String> {
        self.attribute(name)?
            .downcast::<CFString>()
            .map(|s| s.to_string())
    }

    fn children(&self, name: &str) -> Vec<Element> {
        let Some(value) = self.attribute(name) else {
            return Vec::new();
        };
        if !value.instance_of::<CFArray>() {
            return Vec::new();
        }
        // SAFETY: checked to be a CFArray; `value` keeps it alive meanwhile.
        let array: CFArray =
            unsafe { CFArray::wrap_under_get_rule(value.as_CFTypeRef() as CFArrayRef) };
        array
            .iter()
            .filter(|item| !item.is_null())
            .map(|item| {
                // SAFETY: each array item is an AXUIElement; retain to own it.
                Element(unsafe { CFRetain(*item) })
            })
            .collect()
    }
}

/// Looks for a mute / unmute control in process `pid`: first its menu bar,
/// which apps keep up to date even in the background (Zoom: Meeting → Mute
/// Audio / Unmute Audio), then its windows (whose toolbars may be hidden).
pub fn probe(pid: i32) -> Probe {
    probe_with(pid, false)
}

/// `collect`: keep looking after a match and record every relevant label (debug).
pub fn probe_with(pid: i32, collect: bool) -> Probe {
    if !crate::hotkey::accessibility_granted() {
        return Probe::default();
    }
    // SAFETY: creates a +1 element for the app, released by `Element`.
    let app = Element(unsafe { AXUIElementCreateApplication(pid) });
    // SAFETY: valid element; a short timeout keeps a busy app from blocking us.
    unsafe { AXUIElementSetMessagingTimeout(app.0, 0.25) };
    // Electron apps (Slack) only expose their page to Accessibility when asked.
    let key = CFString::new("AXManualAccessibility");
    // SAFETY: valid element, key and CFBoolean; failures are harmless.
    unsafe {
        AXUIElementSetAttributeValue(
            app.0,
            key.as_concrete_TypeRef(),
            CFBoolean::true_value().as_CFTypeRef(),
        )
    };

    let started = Instant::now();
    let mut probe = Probe::default();
    let menu_bar = app.attribute("AXMenuBar").map(|bar| {
        // SAFETY: AXMenuBar is an AXUIElement; retain to own it.
        Element(unsafe { CFRetain(bar.as_CFTypeRef()) })
    });
    let sources: [(&'static str, Vec<Element>); 2] = [
        ("menu", menu_bar.into_iter().collect()),
        ("window", app.children("AXWindows")),
    ];
    for (source, roots) in sources {
        let mut stack: Vec<(Element, usize)> = roots.into_iter().map(|e| (e, 0)).collect();
        while let Some((element, depth)) = stack.pop() {
            probe.nodes += 1;
            if probe.nodes > MAX_NODES || started.elapsed() > BUDGET {
                return probe;
            }
            let role = element.string("AXRole").unwrap_or_default();
            if matches!(
                role.as_str(),
                "AXButton" | "AXCheckBox" | "AXToggle" | "AXMenuButton" | "AXMenuItem"
            ) {
                for attribute in ["AXTitle", "AXDescription", "AXHelp"] {
                    let Some(label) = element.string(attribute) else {
                        continue;
                    };
                    let lower = label.to_lowercase();
                    if collect
                        && (lower.contains("mute")
                            || lower.contains("mic")
                            || lower.contains("audio"))
                    {
                        probe
                            .seen
                            .push(format!("{source} {role} {attribute}: {label}"));
                    }
                    if probe.muted.is_none()
                        && let Some(muted) = classify(&label)
                    {
                        probe.muted = Some(muted);
                        probe.label = Some(label);
                        probe.source = Some(source);
                        if !collect {
                            return probe;
                        }
                    }
                }
            }
            if depth < MAX_DEPTH {
                stack.extend(
                    element
                        .children("AXChildren")
                        .into_iter()
                        .map(|c| (c, depth + 1)),
                );
            }
        }
    }
    probe
}

fn open_app(pid: i32) -> Element {
    // SAFETY: creates a +1 element for the app, released by `Element`.
    let app = Element(unsafe { AXUIElementCreateApplication(pid) });
    // SAFETY: valid element; a short timeout keeps a busy app from blocking us.
    unsafe { AXUIElementSetMessagingTimeout(app.0, 0.25) };
    app
}

/// Finds the mute / unmute item in the app's menu bar.
fn mute_menu_item(app: &Element) -> Option<(Element, String, bool)> {
    let bar = app.attribute("AXMenuBar")?;
    // SAFETY: AXMenuBar is an AXUIElement; retain to own it.
    let bar = Element(unsafe { CFRetain(bar.as_CFTypeRef()) });
    let started = Instant::now();
    let mut nodes = 0;
    let mut stack = vec![(bar, 0)];
    while let Some((element, depth)) = stack.pop() {
        nodes += 1;
        if nodes > MAX_NODES || started.elapsed() > BUDGET {
            return None;
        }
        if element.string("AXRole").as_deref() == Some("AXMenuItem")
            && let Some(title) = element.string("AXTitle")
            && let Some(muted) = classify(&title)
        {
            return Some((element, title, muted));
        }
        if depth < MAX_DEPTH {
            stack.extend(
                element
                    .children("AXChildren")
                    .into_iter()
                    .map(|c| (c, depth + 1)),
            );
        }
    }
    None
}

/// Clicks the app's own Mute / Unmute menu item without bringing it to the
/// front. Returns the state it switched to, or `None` if there's no such item
/// (e.g. not in a meeting) or it can't be pressed.
pub fn press_mute_menu(pid: i32) -> Option<bool> {
    if !crate::hotkey::accessibility_granted() {
        return None;
    }
    let app = open_app(pid);
    let (item, title, muted) = mute_menu_item(&app)?;
    let press = CFString::new("AXPress");
    // SAFETY: valid menu item element and action name.
    let status = unsafe { AXUIElementPerformAction(item.0, press.as_concrete_TypeRef()) };
    if status != 0 {
        crate::log!("couldn't press \"{title}\" (AX error {status})");
        return None;
    }
    Some(!muted)
}

/// The pid of a running process by exact name (e.g. "Slack", "zoom.us").
pub fn pid_of(process: &str) -> Option<i32> {
    let out = std::process::Command::new("/usr/bin/pgrep")
        .args(["-xo", process])
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_mute_labels() {
        assert_eq!(classify("Unmute mic"), Some(true));
        assert_eq!(classify("Unmute (⌘+Shift+M)"), Some(true));
        assert_eq!(classify("Turn on microphone"), Some(true));
        assert_eq!(classify("Mute mic"), Some(false));
        assert_eq!(classify("Mute audio"), Some(false));
        assert_eq!(classify("Turn off microphone"), Some(false));
        assert_eq!(classify("Mute"), Some(false));
        assert_eq!(classify("Unmute"), Some(true));
        assert_eq!(classify("Mute all participants"), None);
        assert_eq!(classify("Mute notifications"), None);
        assert_eq!(
            classify("Mute conversation"),
            None,
            "Slack's mute-a-chat menu item"
        );
        assert_eq!(classify("Mute channel"), None);
        assert_eq!(classify("Unmute thread"), None);
        assert_eq!(classify("Share screen"), None);
        assert_eq!(classify("Community"), None);
    }

    #[test]
    fn probing_without_permission_or_process_is_unknown() {
        // The test runner has no Accessibility permission: always unknown, never a crash.
        assert_eq!(probe(1).muted, None);
        assert_eq!(pid_of("no-such-process-deskscreen"), None);
    }
}
