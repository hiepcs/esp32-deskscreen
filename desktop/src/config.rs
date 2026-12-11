//! `config.toml`: Quick actions and focus timer settings, owned by the bridge.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::hotkey;
use crate::protocol::{FocusSettings, QaButton};
use crate::text::to_device_text;

/// Buttons on the top grid.
pub const MAX_ACTIONS: usize = 9;
/// Buttons inside a folder (slot 1 is Back).
pub const MAX_FOLDER_ACTIONS: usize = 8;
pub const MAX_FOLDER_DEPTH: usize = 5;
pub const MAX_STEPS: usize = 20;
pub const MAX_WAIT_MS: u32 = 60_000;
pub const MAX_LABEL_CHARS: usize = 16;
/// `icon = "app"`: show the real icon of the app an `open` button opens.
pub const APP_ICON: &str = "app";
/// `icon = "image:<file>"`: a PNG in `<support dir>/images/`, made by Deskscreen.app.
pub const IMAGE_ICON_PREFIX: &str = "image:";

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

fn glyph(name: &str) -> String {
    icons().get(name).map(char::to_string).unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub actions: Vec<QuickAction>,
    #[serde(default)]
    pub focus: Focus,
    #[serde(default, skip_serializing_if = "Screensaver::is_default")]
    pub screensaver: Screensaver,
    #[serde(default, skip_serializing_if = "Updates::is_default")]
    pub updates: Updates,
}

/// New versions of Deskscreen from GitHub Releases.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Updates {
    /// Look for new versions (at launch and every 6 hours) and download them.
    pub check: bool,
    /// Install them (and update the screen) on their own while the computer
    /// is locked or idle, instead of asking.
    pub auto_install: bool,
    /// A version not to offer ("" = none).
    pub skip: String,
}

impl Default for Updates {
    fn default() -> Self {
        Self {
            check: true,
            auto_install: false,
            skip: String::new(),
        }
    }
}

impl Updates {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// The screensaver's photos (the screen's own settings choose Clock / Photos).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Screensaver {
    /// Folder of pictures; "" = the `screensaver` folder next to config.toml.
    pub photos_dir: String,
    /// Seconds each photo stays up.
    pub every_secs: u32,
}

pub const MIN_PHOTO_SECS: u32 = 10;

impl Default for Screensaver {
    fn default() -> Self {
        Self {
            photos_dir: String::new(),
            every_secs: 60,
        }
    }
}

impl Screensaver {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The photo folder, `~/` expanded.
    pub fn folder(&self, support_dir: &Path) -> PathBuf {
        let dir = self.photos_dir.trim();
        if dir.is_empty() {
            return support_dir.join("screensaver");
        }
        match (dir.strip_prefix("~/"), std::env::var_os("HOME")) {
            (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
            _ => PathBuf::from(dir),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickAction {
    pub label: String,
    pub icon: String,
    #[serde(default)]
    pub color: Color,
    /// Show the output of a command instead of the icon, refreshed periodically.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live: Option<Live>,
    /// Mic button only: what it mutes (default: the Mac's whole microphone).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mute: Option<Mute>,
    #[serde(flatten)]
    pub kind: ActionKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Live {
    /// `/bin/zsh -lc <command>`; the first line of output is shown.
    pub command: String,
    #[serde(default = "Live::default_every")]
    pub every_secs: u32,
}

impl Live {
    pub const MIN_EVERY: u32 = 2;
    pub const MAX_EVERY: u32 = 3600;

    fn default_every() -> u32 {
        10
    }
}

/// What the Mic button mutes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "target", rename_all = "snake_case")]
pub enum Mute {
    /// The Mac's input volume (today's behaviour).
    System,
    Slack,
    Zoom,
    Teams,
    Chime,
    /// Any app: its mute shortcut, sent with the app in front.
    Custom {
        keys: String,
        app: String,
    },
}

/// How to mute in a call app: the shortcut, the app to send it to, and its
/// process name (for reading the mute state from its window).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppMute {
    pub keys: String,
    pub app: String,
    pub process: String,
}

impl Mute {
    pub fn app(&self) -> Option<AppMute> {
        let preset = |keys: &str, app: &str, process: &str| {
            Some(AppMute {
                keys: keys.into(),
                app: app.into(),
                process: process.into(),
            })
        };
        match self {
            Mute::System => None,
            // Windows: the app is found by its process name.
            Mute::Slack if cfg!(windows) => preset("ctrl+shift+space", "slack", "slack"),
            Mute::Zoom if cfg!(windows) => preset("option+a", "Zoom", "Zoom"),
            Mute::Teams if cfg!(windows) => preset("ctrl+shift+m", "ms-teams", "ms-teams"),
            Mute::Chime if cfg!(windows) => preset("ctrl+y", "Chime", "Chime"),
            Mute::Slack => preset("cmd+shift+space", "Slack", "Slack"),
            Mute::Zoom => preset("cmd+shift+a", "zoom.us", "zoom.us"),
            Mute::Teams => preset("cmd+shift+m", "Microsoft Teams", "MSTeams"),
            Mute::Chime => preset("cmd+y", "Amazon Chime", "Amazon Chime"),
            Mute::Custom { keys, app } => {
                let name = app.trim().trim_end_matches('/');
                let process = std::path::Path::new(name)
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .unwrap_or_default();
                Some(AppMute {
                    keys: keys.clone(),
                    app: name.to_owned(),
                    process,
                })
            }
        }
    }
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
    /// Press a keyboard shortcut ("cmd+shift+a"), optionally in `app`.
    Hotkey {
        keys: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        app: String,
    },
    /// Run steps in order; stop at the first failure.
    Multi {
        steps: Vec<Step>,
    },
    /// Open a grid of more buttons.
    Folder {
        #[serde(default)]
        actions: Vec<QuickAction>,
    },
    /// Nothing happens on press (e.g. a live value display).
    None,
}

/// One step of a multi-action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Step {
    Builtin {
        builtin: Builtin,
    },
    Shortcut {
        name: String,
    },
    Open {
        target: String,
    },
    Shell {
        command: String,
    },
    Hotkey {
        keys: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        app: String,
    },
    Wait {
        ms: u32,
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
        live: None,
        mute: None,
        kind: ActionKind::Builtin { builtin },
    }
}

fn open(label: &str, icon: &str, color: Color, target: &str) -> QuickAction {
    QuickAction {
        label: label.into(),
        icon: icon.into(),
        color,
        live: None,
        mute: None,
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
                if cfg!(windows) {
                    open("Spotify", APP_ICON, Color::Gray, "Spotify")
                } else {
                    open("Octave", APP_ICON, Color::Gray, "Octave")
                },
                open("Slack", APP_ICON, Color::Gray, "Slack"),
                if cfg!(windows) {
                    open("Outlook", APP_ICON, Color::Gray, "Outlook")
                } else {
                    open("Outlook", APP_ICON, Color::Gray, "Microsoft Outlook")
                },
            ],
            focus: Focus::default(),
            screensaver: Screensaver::default(),
            updates: Updates::default(),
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

/// Where a button's picture comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IconSource {
    /// The icon of the app an `open` target names.
    App(String),
    /// A PNG file name in the images folder.
    Image(String),
}

/// What sits in one slot of the grid on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot<'a> {
    Back,
    Action(&'a QuickAction),
}

fn valid_image_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

impl QuickAction {
    pub fn icon_source(&self) -> Option<IconSource> {
        if let Some(file) = self.icon.strip_prefix(IMAGE_ICON_PREFIX) {
            return Some(IconSource::Image(file.to_owned()));
        }
        match &self.kind {
            ActionKind::Open { target } if self.icon == APP_ICON => {
                Some(IconSource::App(target.clone()))
            }
            _ => None,
        }
    }

    /// Stable, non-zero id for this button's picture on its background.
    pub fn icon_id(&self) -> u32 {
        match self.icon_source() {
            Some(IconSource::App(target)) => icon_id(&target, self.color.rgb()),
            Some(IconSource::Image(file)) => {
                icon_id(&format!("{IMAGE_ICON_PREFIX}{file}"), self.color.rgb())
            }
            None => 0,
        }
    }

    fn validate(
        &self,
        name: &str,
        depth: usize,
        fail: &dyn Fn(String) -> Invalid,
    ) -> Result<(), Invalid> {
        if self.label.trim().is_empty() {
            return Err(fail(format!("{name}: label is empty")));
        }
        if self.label.chars().count() > MAX_LABEL_CHARS {
            return Err(fail(format!(
                "{name}: label is over {MAX_LABEL_CHARS} characters"
            )));
        }
        if self.icon == APP_ICON {
            if !matches!(self.kind, ActionKind::Open { .. }) {
                return Err(fail(format!(
                    "{name}: only \"open\" buttons can use the app icon"
                )));
            }
        } else if let Some(file) = self.icon.strip_prefix(IMAGE_ICON_PREFIX) {
            if !valid_image_name(file) {
                return Err(fail(format!("{name}: bad image name \"{file}\"")));
            }
        } else if !icons().contains_key(&self.icon) {
            return Err(fail(format!("{name}: unknown icon \"{}\"", self.icon)));
        }
        if let Some(mute) = &self.mute {
            if self.kind
                != (ActionKind::Builtin {
                    builtin: Builtin::MicMute,
                })
            {
                return Err(fail(format!(
                    "{name}: only the Mic button has a mute setting"
                )));
            }
            if let Mute::Custom { keys, app } = mute {
                hotkey::parse(keys).map_err(|e| fail(format!("{name}: mute shortcut: {e}")))?;
                if app.trim().is_empty() {
                    return Err(fail(format!("{name}: choose the app to mute in")));
                }
            }
        }
        if let Some(live) = &self.live {
            if live.command.trim().is_empty() {
                return Err(fail(format!("{name}: live value has no command")));
            }
            if !(Live::MIN_EVERY..=Live::MAX_EVERY).contains(&live.every_secs) {
                return Err(fail(format!(
                    "{name}: live value refresh must be {}–{} seconds",
                    Live::MIN_EVERY,
                    Live::MAX_EVERY
                )));
            }
        }
        match &self.kind {
            ActionKind::Builtin { .. } | ActionKind::None => Ok(()),
            ActionKind::Shortcut { name: shortcut } if shortcut.trim().is_empty() => {
                Err(fail(format!("{name}: nothing to run")))
            }
            ActionKind::Open { target } if target.trim().is_empty() => {
                Err(fail(format!("{name}: nothing to run")))
            }
            ActionKind::Shell { command } if command.trim().is_empty() => {
                Err(fail(format!("{name}: nothing to run")))
            }
            ActionKind::Shortcut { .. } | ActionKind::Open { .. } | ActionKind::Shell { .. } => {
                Ok(())
            }
            ActionKind::Hotkey { keys, .. } => hotkey::parse(keys)
                .map(|_| ())
                .map_err(|e| fail(format!("{name}: {e}"))),
            ActionKind::Multi { steps } => {
                if steps.is_empty() || steps.len() > MAX_STEPS {
                    return Err(fail(format!(
                        "{name}: a multi-action needs 1–{MAX_STEPS} steps"
                    )));
                }
                for (i, step) in steps.iter().enumerate() {
                    validate_step(step)
                        .map_err(|e| fail(format!("{name}, step {}: {e}", i + 1)))?;
                }
                Ok(())
            }
            ActionKind::Folder { actions } => {
                if depth >= MAX_FOLDER_DEPTH {
                    return Err(fail(format!(
                        "{name}: folders nest at most {MAX_FOLDER_DEPTH} deep"
                    )));
                }
                if actions.len() > MAX_FOLDER_ACTIONS {
                    return Err(fail(format!(
                        "{name}: a folder holds at most {MAX_FOLDER_ACTIONS} buttons (got {})",
                        actions.len()
                    )));
                }
                for (i, action) in actions.iter().enumerate() {
                    action.validate(&format!("{name} › {}", i + 1), depth + 1, fail)?;
                }
                Ok(())
            }
        }
    }
}

fn validate_step(step: &Step) -> Result<(), String> {
    match step {
        Step::Builtin {
            builtin: Builtin::FocusToggle,
        } => Err("the focus timer can't be part of a multi-action".into()),
        Step::Builtin { .. } => Ok(()),
        Step::Shortcut { name } if name.trim().is_empty() => Err("no shortcut name".into()),
        Step::Open { target } if target.trim().is_empty() => Err("nothing to open".into()),
        Step::Shell { command } if command.trim().is_empty() => Err("no command".into()),
        Step::Hotkey { keys, .. } => hotkey::parse(keys).map(|_| ()),
        Step::Wait { ms } if *ms > MAX_WAIT_MS => {
            Err(format!("waits are at most {MAX_WAIT_MS} ms"))
        }
        _ => Ok(()),
    }
}

impl Config {
    pub fn validate(&self) -> Result<(), Invalid> {
        let fail = |message: String| Invalid(message);
        if self.actions.len() > MAX_ACTIONS {
            return Err(fail(format!(
                "at most {MAX_ACTIONS} actions (got {})",
                self.actions.len()
            )));
        }
        for (index, action) in self.actions.iter().enumerate() {
            action.validate(&format!("action {}", index + 1), 0, &fail)?;
        }
        let f = &self.focus;
        let minutes_ok = |m: u16| (1..=180).contains(&m);
        if !minutes_ok(f.focus_minutes)
            || !minutes_ok(f.short_break_minutes)
            || !minutes_ok(f.long_break_minutes)
        {
            return Err(fail("focus: lengths must be 1–180 minutes".into()));
        }
        if f.choices.is_empty() || f.choices.len() > 4 || !f.choices.iter().all(|m| minutes_ok(*m))
        {
            return Err(fail("focus: 1–4 choices of 1–180 minutes".into()));
        }
        if !(MIN_PHOTO_SECS..=86_400).contains(&self.screensaver.every_secs) {
            return Err(fail(format!(
                "screensaver: photos change every {MIN_PHOTO_SECS} s to 24 h"
            )));
        }
        if !(1..=12).contains(&f.rounds_before_long_break) {
            return Err(fail(
                "focus: rounds before a long break must be 1–12".into(),
            ));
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
             #   shortcut (name), open (target), shell (command), hotkey (keys, app),\n\
             #   multi (steps), folder (actions), none.\n\
             # Optional per button: live = {{ command = \"...\", every_secs = 10 }}.\n\
             # Icons: assets/icons/icons.txt, \"app\", or \"image:<file>\" (images/ folder).\n\
             # Colors: gray blue teal green yellow orange red purple pink.\n\n{body}"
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

    /// The buttons of the folder at `path` (indices into nested `actions`),
    /// or `None` if the path no longer leads to a folder.
    pub fn folder(&self, path: &[usize]) -> Option<&[QuickAction]> {
        let mut actions: &[QuickAction] = &self.actions;
        for &index in path {
            match &actions.get(index)?.kind {
                ActionKind::Folder { actions: inner } => actions = inner,
                _ => return None,
            }
        }
        Some(actions)
    }

    /// What each slot on screen shows for the folder at `path`: inside a
    /// folder, slot 0 is Back.
    pub fn slots(&self, path: &[usize]) -> Vec<Slot<'_>> {
        let Some(actions) = self.folder(path) else {
            return Vec::new();
        };
        let back = (!path.is_empty()).then_some(Slot::Back);
        back.into_iter()
            .chain(actions.iter().map(Slot::Action))
            .collect()
    }

    pub fn qa_buttons(&self, path: &[usize]) -> Vec<QaButton> {
        self.slots(path).into_iter().map(button_for).collect()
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

fn button_for(slot: Slot<'_>) -> QaButton {
    let action = match slot {
        Slot::Back => {
            return QaButton {
                icon: glyph("arrow_back"),
                label: "Back".into(),
                color: Color::Gray.rgb(),
                back: true,
                ..QaButton::default()
            };
        }
        Slot::Action(action) => action,
    };
    let placeholder = match action.icon_source() {
        Some(IconSource::App(_)) => glyph("apps"),
        Some(IconSource::Image(_)) => String::new(),
        None => glyph(&action.icon),
    };
    let builtin = match action.kind {
        ActionKind::Builtin { builtin } => Some(builtin),
        _ => None,
    };
    QaButton {
        icon: placeholder,
        label: to_device_text(&action.label),
        color: action.color.rgb(),
        toggle: builtin.is_some_and(Builtin::is_toggle),
        icon_active: builtin
            .and_then(Builtin::active_icon)
            .map(glyph)
            .unwrap_or_default(),
        icon_id: action.icon_id(),
        active_color: builtin.and_then(Builtin::active_color).unwrap_or(0),
        live: action.live.is_some(),
        back: false,
    }
}

/// Stable, non-zero id for a picture (app target or image) on a background.
pub fn icon_id(source: &str, color: u32) -> u32 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    source.trim().hash(&mut hasher);
    color.hash(&mut hasher);
    (hasher.finish() as u32).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action(label: &str, icon: &str, kind: ActionKind) -> QuickAction {
        QuickAction {
            label: label.into(),
            icon: icon.into(),
            color: Color::Gray,
            live: None,
            mute: None,
            kind,
        }
    }

    fn folder(label: &str, actions: Vec<QuickAction>) -> QuickAction {
        action(label, "folder", ActionKind::Folder { actions })
    }

    #[test]
    fn icon_table_loads() {
        assert_eq!(icons().get("mic"), Some(&'\u{e31d}'));
        assert!(icons().contains_key("arrow_back"));
        assert_eq!(icons().len(), 75);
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
    fn new_kinds_round_trip_through_toml() {
        let mut config = Config::default();
        config.actions.truncate(5);
        config.actions.push(folder(
            "Dev",
            vec![
                action(
                    "Build",
                    "bolt",
                    ActionKind::Hotkey {
                        keys: "cmd+b".into(),
                        app: "Xcode".into(),
                    },
                ),
                folder(
                    "Git",
                    vec![action(
                        "Pull",
                        "sync",
                        ActionKind::Shell {
                            command: "git pull".into(),
                        },
                    )],
                ),
            ],
        ));
        config.actions.push(action(
            "Start day",
            "rocket_launch",
            ActionKind::Multi {
                steps: vec![
                    Step::Open {
                        target: "Slack".into(),
                    },
                    Step::Wait { ms: 500 },
                    Step::Hotkey {
                        keys: "cmd+k".into(),
                        app: String::new(),
                    },
                    Step::Builtin {
                        builtin: Builtin::PlayPause,
                    },
                ],
            },
        ));
        config.actions.push(QuickAction {
            live: Some(Live {
                command: "pmset -g batt".into(),
                every_secs: 30,
            }),
            ..action("Battery", "bolt", ActionKind::None)
        });
        config
            .actions
            .push(action("Logo", "image:logo-1.png", ActionKind::None));
        config.validate().unwrap();
        let text = config.to_toml();
        assert_eq!(Config::parse(&text), Ok(config), "{text}");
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
    fn rejects_bad_new_kinds() {
        let check = |a: QuickAction| {
            let mut config = Config::default();
            config.actions[8] = a;
            config.validate().unwrap_err().0
        };
        let nine = (0..9)
            .map(|i| action(&format!("B{i}"), "add", ActionKind::None))
            .collect();
        assert!(check(folder("Full", nine)).contains("at most 8"));
        let mut deep = action("Leaf", "add", ActionKind::None);
        for _ in 0..6 {
            deep = folder("Deep", vec![deep]);
        }
        assert!(check(deep).contains("nest"));
        assert!(
            check(action(
                "K",
                "keyboard",
                ActionKind::Hotkey {
                    keys: "cmd+banana".into(),
                    app: String::new()
                }
            ))
            .contains("unknown key")
        );
        assert!(
            check(action("M", "bolt", ActionKind::Multi { steps: vec![] })).contains("1–20 steps")
        );
        assert!(
            check(action(
                "M",
                "bolt",
                ActionKind::Multi {
                    steps: vec![Step::Builtin {
                        builtin: Builtin::FocusToggle
                    }]
                }
            ))
            .contains("step 1")
        );
        assert!(
            check(action(
                "M",
                "bolt",
                ActionKind::Multi {
                    steps: vec![Step::Wait { ms: 99_999 }]
                }
            ))
            .contains("waits")
        );
        assert!(
            check(QuickAction {
                live: Some(Live {
                    command: "date".into(),
                    every_secs: 1
                }),
                ..action("L", "add", ActionKind::None)
            })
            .contains("refresh")
        );
        assert!(
            check(action("I", "image:../etc/passwd", ActionKind::None)).contains("bad image name")
        );
        let nested_error = check(folder("F", vec![action("", "add", ActionKind::None)]));
        assert!(nested_error.contains("action 9 › 1"), "{nested_error}");
    }

    #[test]
    #[cfg(windows)]
    fn windows_mute_targets() {
        let zoom = Mute::Zoom.app().unwrap();
        assert_eq!(
            (zoom.keys.as_str(), zoom.app.as_str()),
            ("option+a", "Zoom")
        );
        assert_eq!(Mute::Teams.app().unwrap().keys, "ctrl+shift+m");
    }

    #[test]
    #[cfg(not(windows))]
    fn mute_targets() {
        assert_eq!(Mute::System.app(), None);
        let slack = Mute::Slack.app().unwrap();
        assert_eq!(
            (slack.keys.as_str(), slack.process.as_str()),
            ("cmd+shift+space", "Slack")
        );
        assert_eq!(Mute::Teams.app().unwrap().process, "MSTeams");
        let custom = Mute::Custom {
            keys: "cmd+d".into(),
            app: "/Applications/Google Chrome.app".into(),
        }
        .app()
        .unwrap();
        assert_eq!(custom.process, "Google Chrome");

        let mut config = Config::default();
        config.actions[0].mute = Some(Mute::Slack);
        config.validate().unwrap();
        assert_eq!(Config::parse(&config.to_toml()), Ok(config.clone()));
        assert!(config.to_toml().contains("target = \"slack\""));

        config.actions[1].mute = Some(Mute::Zoom);
        assert!(
            config
                .validate()
                .unwrap_err()
                .0
                .contains("only the Mic button")
        );
        config.actions[1].mute = None;
        config.actions[0].mute = Some(Mute::Custom {
            keys: "cmd+nope".into(),
            app: "X".into(),
        });
        assert!(config.validate().unwrap_err().0.contains("mute shortcut"));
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
        let buttons = Config::default().qa_buttons(&[]);
        assert_eq!(buttons[0].icon, "\u{e31d}");
        assert!(buttons[0].toggle);
        assert_eq!(buttons[0].icon_active, "\u{e02b}");
        assert_eq!(buttons[2].icon_active, "");
        assert!(!buttons[2].toggle);
        assert_eq!(buttons[3].color, Color::Red.rgb());
        assert!(!buttons.iter().any(|b| b.back || b.live));
    }

    #[test]
    fn folders_get_a_back_slot_and_stale_paths_are_empty() {
        let mut config = Config::default();
        config.actions[8] = folder(
            "Dev",
            vec![
                action("A", "add", ActionKind::None),
                folder("Inner", vec![action("B", "add", ActionKind::None)]),
            ],
        );
        let top = config.slots(&[]);
        assert_eq!(top.len(), 9);
        let dev = config.qa_buttons(&[8]);
        assert_eq!(dev.len(), 3);
        assert!(dev[0].back && dev[0].label == "Back");
        assert_eq!(dev[1].label, "A");
        assert_eq!(config.qa_buttons(&[8, 1])[1].label, "B");
        assert!(config.folder(&[0]).is_none(), "Mic isn't a folder");
        assert!(config.slots(&[8, 5]).is_empty());
    }

    #[test]
    fn app_and_image_icons() {
        let config = Config::default();
        let buttons = config.qa_buttons(&[]);
        assert_ne!(buttons[6].icon_id, 0);
        assert_eq!(
            buttons[6].icon,
            icons()["apps"].to_string(),
            "placeholder glyph"
        );
        assert_eq!(buttons[0].icon_id, 0);
        assert_eq!(
            config.actions[6].icon_source(),
            Some(IconSource::App(
                if cfg!(windows) { "Spotify" } else { "Octave" }.into()
            ))
        );

        let image = action("Logo", "image:logo.png", ActionKind::None);
        assert_eq!(
            image.icon_source(),
            Some(IconSource::Image("logo.png".into()))
        );
        assert_ne!(image.icon_id(), 0);
        assert_eq!(
            button_for(Slot::Action(&image)).icon,
            "",
            "no glyph behind an image"
        );

        let mut bad = Config::default();
        bad.actions[0].icon = APP_ICON.into();
        assert!(bad.validate().unwrap_err().0.contains("only \"open\""));
    }

    #[test]
    fn icon_ids_depend_on_source_and_colour() {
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
