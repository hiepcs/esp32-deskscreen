//! `config.toml`: Quick actions and focus timer settings, owned by the bridge.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::protocol::{FocusSettings, QaButton};
use crate::text::to_device_text;

pub const MAX_ACTIONS: usize = 9;
/// `icon = "app"`: show the real icon of the app an `open` button opens.
pub const APP_ICON: &str = "app";
pub const MAX_LABEL_CHARS: usize = 16;

const ICONS_TSV: &str = include_str!("../../assets/icons/icons.tsv");

/// Icon name → glyph, from `assets/icons/icons.tsv`.
pub fn icons() -> &'static HashMap<String, char> {
    static ICONS: OnceLock<HashMap<String, char>> = OnceLock::new();
    ICONS.get_or_init(|| {
        ICONS_TSV
            .lines()
            .filter_map(|line| {
                let (name, hex) = line.split_once('\t')?;
                let glyph = char::from_u32(u32::from_str_radix(hex.trim(), 16).ok()?)?;
                Some((name.to_owned(), glyph))
            })
            .collect()
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub actions: Vec<QuickAction>,
    #[serde(default)]
    pub focus: Focus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickAction {
    pub label: String,
    pub icon: String,
    #[serde(default)]
    pub color: Color,
    #[serde(flatten)]
    pub kind: ActionKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ActionKind {
    Builtin {
        builtin: Builtin,
    },
    /// Run a Shortcut by name.
    Shortcut {
        name: String,
    },
    /// `open <target>`: an app name, a path or a URL.
    Open {
        target: String,
    },
    /// `/bin/zsh -lc <command>`.
    Shell {
        command: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Builtin {
    MicMute,
    DisplaySleep,
    LockScreen,
    PlayPause,
    NextTrack,
    PreviousTrack,
    VolumeUp,
    VolumeDown,
    FocusToggle,
}

impl Builtin {
    /// Toggles show live state instead of flashing ✓ / ✗.
    pub fn is_toggle(self) -> bool {
        matches!(self, Builtin::MicMute | Builtin::PlayPause)
    }

    /// Icon shown while the toggle is active (muted / playing).
    pub fn active_icon(self) -> Option<&'static str> {
        match self {
            Builtin::MicMute => Some("mic_off"),
            Builtin::PlayPause => Some("pause"),
            _ => None,
        }
    }

    /// Background while active; `None` keeps the button's own colour.
    pub fn active_color(self) -> Option<u32> {
        match self {
            Builtin::MicMute => Some(0xE5484D),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Color {
    #[default]
    Gray,
    Blue,
    Teal,
    Green,
    Yellow,
    Orange,
    Red,
    Purple,
    Pink,
}

impl Color {
    /// Dark tones that keep white icons readable on the panel.
    pub fn rgb(self) -> u32 {
        match self {
            Color::Gray => 0x2C2F34,
            Color::Blue => 0x1F4E8C,
            Color::Teal => 0x13615F,
            Color::Green => 0x2A6B34,
            Color::Yellow => 0x7A6212,
            Color::Orange => 0x8A4A14,
            Color::Red => 0x8C2A2A,
            Color::Purple => 0x553A8C,
            Color::Pink => 0x84305E,
        }
    }
}

/// Unknown keys are ignored here so older files (which had Do Not Disturb
/// shortcut names) still load; saving drops them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Focus {
    pub focus_minutes: u16,
    pub choices: Vec<u16>,
    pub short_break_minutes: u16,
    pub long_break_minutes: u16,
    pub rounds_before_long_break: u8,
    /// Shortcut run when a focus session starts or resumes ("" = none).
    pub on_start_shortcut: String,
    /// Shortcut run when a focus session pauses, ends, or is stopped/skipped.
    pub on_end_shortcut: String,
}

impl Default for Focus {
    fn default() -> Self {
        Self {
            focus_minutes: 25,
            choices: vec![15, 25, 50],
            short_break_minutes: 5,
            long_break_minutes: 15,
            rounds_before_long_break: 4,
            on_start_shortcut: String::new(),
            on_end_shortcut: String::new(),
        }
    }
}

fn builtin(label: &str, icon: &str, builtin: Builtin) -> QuickAction {
    QuickAction {
        label: label.into(),
        icon: icon.into(),
        color: Color::Gray,
        kind: ActionKind::Builtin { builtin },
    }
}

fn open(label: &str, icon: &str, color: Color, target: &str) -> QuickAction {
    QuickAction {
        label: label.into(),
        icon: icon.into(),
        color,
        kind: ActionKind::Open {
            target: target.into(),
        },
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            actions: vec![
                builtin("Mic", "mic", Builtin::MicMute),
                builtin("Lock", "lock", Builtin::LockScreen),
                builtin("Display off", "bedtime", Builtin::DisplaySleep),
                QuickAction {
                    color: Color::Red,
                    ..builtin("Focus", "target", Builtin::FocusToggle)
                },
                builtin("Play / Pause", "play_arrow", Builtin::PlayPause),
                builtin("Next track", "skip_next", Builtin::NextTrack),
                open("Octave", APP_ICON, Color::Gray, "Octave"),
                open("Slack", APP_ICON, Color::Gray, "Slack"),
                open("Outlook", APP_ICON, Color::Gray, "Microsoft Outlook"),
            ],
            focus: Focus::default(),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Invalid(pub String);

impl std::fmt::Display for Invalid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl Config {
    pub fn validate(&self) -> Result<(), Invalid> {
        let fail = |message: String| Err(Invalid(message));
        if self.actions.len() > MAX_ACTIONS {
            return fail(format!(
                "at most {MAX_ACTIONS} actions (got {})",
                self.actions.len()
            ));
        }
        for (index, action) in self.actions.iter().enumerate() {
            let n = index + 1;
            if action.label.trim().is_empty() {
                return fail(format!("action {n}: label is empty"));
            }
            if action.label.chars().count() > MAX_LABEL_CHARS {
                return fail(format!(
                    "action {n}: label is over {MAX_LABEL_CHARS} characters"
                ));
            }
            if action.icon == APP_ICON {
                if !matches!(action.kind, ActionKind::Open { .. }) {
                    return fail(format!(
                        "action {n}: only \"open\" buttons can use the app icon"
                    ));
                }
            } else if !icons().contains_key(&action.icon) {
                return fail(format!("action {n}: unknown icon \"{}\"", action.icon));
            }
            let empty = match &action.kind {
                ActionKind::Builtin { .. } => false,
                ActionKind::Shortcut { name } => name.trim().is_empty(),
                ActionKind::Open { target } => target.trim().is_empty(),
                ActionKind::Shell { command } => command.trim().is_empty(),
            };
            if empty {
                return fail(format!("action {n}: nothing to run"));
            }
        }
        let f = &self.focus;
        let minutes_ok = |m: u16| (1..=180).contains(&m);
        if !minutes_ok(f.focus_minutes)
            || !minutes_ok(f.short_break_minutes)
            || !minutes_ok(f.long_break_minutes)
        {
            return fail("focus: lengths must be 1–180 minutes".into());
        }
        if f.choices.is_empty() || f.choices.len() > 4 || !f.choices.iter().all(|m| minutes_ok(*m))
        {
            return fail("focus: 1–4 choices of 1–180 minutes".into());
        }
        if !(1..=12).contains(&f.rounds_before_long_break) {
            return fail("focus: rounds before a long break must be 1–12".into());
        }
        Ok(())
    }

    pub fn parse(text: &str) -> Result<Self, Invalid> {
        let config: Config = toml::from_str(text).map_err(|e| Invalid(e.message().to_owned()))?;
        config.validate()?;
        Ok(config)
    }

    pub fn to_toml(&self) -> String {
        let body = toml::to_string_pretty(self).expect("config always serializes");
        format!(
            "# deskscreen configuration. Edited by Deskscreen.app; hand edits are picked up live.\n\
             # Action types: builtin (builtin = mic_mute | display_sleep | lock_screen | play_pause |\n\
             #   next_track | previous_track | volume_up | volume_down | focus_toggle),\n\
             #   shortcut (name), open (target), shell (command).\n\
             # Icons: assets/icons/icons.txt. Colors: gray blue teal green yellow orange red purple pink.\n\n{body}"
        )
    }

    /// Load, or write and return the default when the file doesn't exist.
    pub fn load_or_create(path: &Path) -> io::Result<Result<Self, Invalid>> {
        match fs::read_to_string(path) {
            Ok(text) => Ok(Self::parse(&text)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let config = Self::default();
                config.save(path)?;
                Ok(Ok(config))
            }
            Err(error) => Err(error),
        }
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let staged = path.with_extension("toml.new");
        fs::write(&staged, self.to_toml())?;
        fs::rename(staged, path)
    }

    /// Buttons that show an app icon: (index, icon id, open target, colour).
    pub fn app_icons(&self) -> Vec<(u8, u32, String, u32)> {
        self.actions
            .iter()
            .enumerate()
            .filter_map(|(index, action)| match &action.kind {
                ActionKind::Open { target } if action.icon == APP_ICON => Some((
                    index as u8,
                    icon_id(target, action.color.rgb()),
                    target.clone(),
                    action.color.rgb(),
                )),
                _ => None,
            })
            .collect()
    }

    pub fn qa_buttons(&self) -> Vec<QaButton> {
        self.actions
            .iter()
            .map(|action| QaButton {
                icon: icons()
                    .get(if action.icon == APP_ICON { "apps" } else { action.icon.as_str() })
                    .map(char::to_string)
                    .unwrap_or_default(),
                icon_id: match &action.kind {
                    ActionKind::Open { target } if action.icon == APP_ICON => {
                        icon_id(target, action.color.rgb())
                    }
                    _ => 0,
                },
                label: to_device_text(&action.label),
                color: action.color.rgb(),
                toggle: matches!(action.kind, ActionKind::Builtin { builtin } if builtin.is_toggle()),
                active_color: match action.kind {
                    ActionKind::Builtin { builtin } => builtin.active_color().unwrap_or(0),
                    _ => 0,
                },
                icon_active: match action.kind {
                    ActionKind::Builtin { builtin } => builtin
                        .active_icon()
                        .and_then(|name| icons().get(name))
                        .map(char::to_string)
                        .unwrap_or_default(),
                    _ => String::new(),
                },
            })
            .collect()
    }

    pub fn focus_settings(&self) -> FocusSettings {
        let f = &self.focus;
        FocusSettings {
            focus_min: f.focus_minutes,
            choices: f.choices.clone(),
            short_min: f.short_break_minutes,
            long_min: f.long_break_minutes,
            rounds: f.rounds_before_long_break,
        }
    }
}

/// Stable, non-zero id for an app icon on a given background.
pub fn icon_id(target: &str, color: u32) -> u32 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    target.trim().hash(&mut hasher);
    color.hash(&mut hasher);
    (hasher.finish() as u32).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_table_loads() {
        assert_eq!(icons().get("mic"), Some(&'\u{e31d}'));
        assert_eq!(icons().len(), 70);
    }

    #[test]
    fn default_config_is_valid_and_round_trips() {
        let config = Config::default();
        config.validate().unwrap();
        assert_eq!(config.actions.len(), 9);
        assert_eq!(Config::parse(&config.to_toml()), Ok(config));
    }

    #[test]
    fn parses_hand_written_toml() {
        let config = Config::parse(
            r#"
            [[actions]]
            label = "Mic"
            icon = "mic"
            type = "builtin"
            builtin = "mic_mute"

            [[actions]]
            label = "Deploy"
            icon = "rocket_launch"
            color = "orange"
            type = "shell"
            command = "make deploy"

            [focus]
            focus_minutes = 50
            "#,
        )
        .unwrap();
        assert_eq!(
            config.actions[1].kind,
            ActionKind::Shell {
                command: "make deploy".into()
            }
        );
        assert_eq!(config.actions[1].color, Color::Orange);
        assert_eq!(config.focus.focus_minutes, 50);
        assert_eq!(config.focus.short_break_minutes, 5);
    }

    #[test]
    fn rejects_bad_configs() {
        let mut config = Config::default();
        config.actions.push(config.actions[0].clone());
        assert!(config.validate().unwrap_err().0.contains("at most 9"));

        let mut config = Config::default();
        config.actions[0].icon = "nope".into();
        assert!(config.validate().unwrap_err().0.contains("unknown icon"));

        let mut config = Config::default();
        config.actions[6].kind = ActionKind::Open { target: " ".into() };
        assert!(config.validate().unwrap_err().0.contains("nothing to run"));

        let mut config = Config::default();
        config.focus.choices = vec![];
        assert!(config.validate().is_err());

        assert!(Config::parse("actions = 3").is_err());
        assert!(Config::parse("[surprise]\nx = 1").is_err());
    }

    #[test]
    fn older_files_with_dnd_shortcuts_still_load() {
        let config = Config::parse(
            "[focus]\nfocus_minutes = 30\ndnd_on_shortcut = \"x\"\ndnd_off_shortcut = \"y\"\n",
        )
        .unwrap();
        assert_eq!(config.focus.focus_minutes, 30);
        assert!(!config.to_toml().contains("dnd"));
    }

    #[test]
    fn builds_device_buttons() {
        let buttons = Config::default().qa_buttons();
        assert_eq!(buttons[0].icon, "\u{e31d}");
        assert!(buttons[0].toggle);
        assert_eq!(buttons[0].icon_active, "\u{e02b}");
        assert_eq!(buttons[2].icon_active, "");
        assert!(!buttons[2].toggle);
        assert_eq!(buttons[3].color, Color::Red.rgb());
    }

    #[test]
    fn app_icons_only_on_open_buttons() {
        let config = Config::default();
        let apps = config.app_icons();
        assert_eq!(apps.iter().map(|a| a.0).collect::<Vec<_>>(), vec![6, 7, 8]);
        let buttons = config.qa_buttons();
        assert_eq!(buttons[6].icon_id, apps[0].1);
        assert_ne!(buttons[6].icon_id, 0);
        assert_eq!(
            buttons[6].icon,
            icons()["apps"].to_string(),
            "placeholder glyph"
        );
        assert_eq!(buttons[0].icon_id, 0);

        let mut bad = Config::default();
        bad.actions[0].icon = APP_ICON.into();
        assert!(bad.validate().unwrap_err().0.contains("only \"open\""));
    }

    #[test]
    fn icon_ids_depend_on_target_and_colour() {
        assert_eq!(icon_id("Slack", 1), icon_id(" Slack ", 1));
        assert_ne!(icon_id("Slack", 1), icon_id("Slack", 2));
        assert_ne!(icon_id("Slack", 1), icon_id("Octave", 1));
    }

    #[test]
    fn load_or_create_writes_the_default() {
        let dir = std::env::temp_dir().join(format!("deskscreen-config-{}", std::process::id()));
        let path = dir.join("config.toml");
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(
            Config::load_or_create(&path).unwrap(),
            Ok(Config::default())
        );
        assert!(path.exists());
        assert_eq!(
            Config::load_or_create(&path).unwrap(),
            Ok(Config::default())
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
