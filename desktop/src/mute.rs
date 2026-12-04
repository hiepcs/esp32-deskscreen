//! Reading a call app's mute state from its UI labels (shared by the macOS
//! Accessibility and Windows UI Automation readers).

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
    }
}
