//! The configuration window and the tray / menu-bar icon (Slint). The engine
//! runs on its own thread; the window edits a working copy of the config and
//! hands every change to the engine, which validates, saves and applies it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use slint::{
    ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel,
};

use crate::config::{self, ActionKind, Builtin, Color, Config, Live, Mute, QuickAction, Step};
use crate::engine::Engine;
use crate::platform as os;
use crate::protocol::{IdleMode, SettingsPatch};
use crate::{hotkey, log};

slint::include_modules!();

/// Local port that marks "Deskscreen is running"; a second launch asks the
/// first to show its window and exits.
const INSTANCE_PORT: u16 = 47391;

const BUILTINS: [(Builtin, &str); 9] = [
    (Builtin::MicMute, "Mic mute (shows state)"),
    (Builtin::DisplaySleep, "Display sleep"),
    (Builtin::LockScreen, "Lock screen"),
    (Builtin::PlayPause, "Play / pause (shows state)"),
    (Builtin::NextTrack, "Next track"),
    (Builtin::PreviousTrack, "Previous track"),
    (Builtin::VolumeUp, "Volume up"),
    (Builtin::VolumeDown, "Volume down"),
    (Builtin::FocusToggle, "Start / pause focus timer"),
];

/// "Turn off after" choices for the screensaver (minutes; 0 = never).
const SAVER_OFF: [(u32, &str); 6] = [
    (15, "15 minutes"),
    (30, "30 minutes"),
    (60, "1 hour"),
    (120, "2 hours"),
    (240, "4 hours"),
    (0, "Never"),
];

/// How long each screensaver photo stays up (seconds).
const PHOTO_EVERY: [(u32, &str); 6] = [
    (10, "10 seconds"),
    (30, "30 seconds"),
    (60, "1 minute"),
    (300, "5 minutes"),
    (900, "15 minutes"),
    (3600, "1 hour"),
];

/// The choice closest to `value` (an exact match wins; 0 only matches 0).
fn nearest(choices: &[(u32, &str)], value: u32) -> usize {
    choices
        .iter()
        .enumerate()
        .min_by_key(|(_, (v, _))| {
            if (*v == 0) != (value == 0) {
                u32::MAX
            } else {
                v.abs_diff(value)
            }
        })
        .map_or(0, |(i, _)| i)
}

fn half_hours() -> Vec<SharedString> {
    (0..48)
        .map(|i| format!("{:02}:{:02}", i / 2, i % 2 * 30).into())
        .collect()
}

const COLORS: [Color; 9] = [
    Color::Gray,
    Color::Blue,
    Color::Teal,
    Color::Green,
    Color::Yellow,
    Color::Orange,
    Color::Red,
    Color::Purple,
    Color::Pink,
];

fn live_presets() -> [&'static str; 5] {
    if cfg!(windows) {
        [
            "\"$((Get-CimInstance Win32_Battery).EstimatedChargeRemaining)%\"",
            "\"{0}%\" -f [int](Get-CimInstance Win32_Processor | Measure-Object LoadPercentage -Average).Average",
            "\"{0:N0} GB\" -f ((Get-PSDrive C).Free / 1GB)",
            "Get-Date -Format HH:mm",
            "(Get-NetIPAddress -AddressFamily IPv4 | Where-Object InterfaceAlias -notlike '*Loopback*' | Select-Object -First 1).IPAddress",
        ]
    } else {
        [
            "pmset -g batt | grep -Eo '[0-9]+%' | head -1",
            "ps -A -o %cpu | awk '{s+=$1} END {printf \"%d%%\", s/'$(sysctl -n hw.ncpu)'}'",
            "df -h / | awk 'NR==2 {print $4}'",
            "date +%H:%M",
            "ipconfig getifaddr en0 || ipconfig getifaddr en1",
        ]
    }
}

fn mute_titles() -> Vec<&'static str> {
    if cfg!(windows) {
        vec![
            "The computer's whole microphone",
            "Slack huddle (Ctrl+Shift+Space)",
            "Zoom (Alt+A)",
            "Microsoft Teams (Ctrl+Shift+M)",
            "Amazon Chime (Ctrl+Y)",
            "Another app (custom shortcut)",
        ]
    } else {
        vec![
            "The Mac's whole microphone",
            "Slack huddle (⇧⌘Space)",
            "Zoom (⇧⌘A)",
            "Microsoft Teams (⇧⌘M)",
            "Amazon Chime (⌘Y)",
            "Another app (custom shortcut)",
        ]
    }
}

fn kind_index(kind: &ActionKind) -> i32 {
    match kind {
        ActionKind::Builtin { .. } => 0,
        ActionKind::Shortcut { .. } => 1,
        ActionKind::Open { .. } => 2,
        ActionKind::Shell { .. } => 3,
        ActionKind::Hotkey { .. } => 4,
        ActionKind::Multi { .. } => 5,
        ActionKind::Folder { .. } => 6,
        ActionKind::None => 7,
    }
}

fn empty_kind(index: i32) -> ActionKind {
    match index {
        0 => ActionKind::Builtin {
            builtin: Builtin::PlayPause,
        },
        1 => ActionKind::Shortcut {
            name: String::new(),
        },
        2 => ActionKind::Open {
            target: String::new(),
        },
        3 => ActionKind::Shell {
            command: String::new(),
        },
        4 => ActionKind::Hotkey {
            keys: String::new(),
            app: String::new(),
        },
        5 => ActionKind::Multi {
            steps: vec![Step::Open {
                target: String::new(),
            }],
        },
        6 => ActionKind::Folder {
            actions: Vec::new(),
        },
        _ => ActionKind::None,
    }
}

fn step_index(step: &Step) -> i32 {
    match step {
        Step::Builtin { .. } => 0,
        Step::Shortcut { .. } => 1,
        Step::Open { .. } => 2,
        Step::Shell { .. } => 3,
        Step::Hotkey { .. } => 4,
        Step::Wait { .. } => 5,
    }
}

fn empty_step(index: i32) -> Step {
    match index {
        0 => Step::Builtin {
            builtin: Builtin::PlayPause,
        },
        1 => Step::Shortcut {
            name: String::new(),
        },
        2 => Step::Open {
            target: String::new(),
        },
        3 => Step::Shell {
            command: String::new(),
        },
        4 => Step::Hotkey {
            keys: String::new(),
            app: String::new(),
        },
        _ => Step::Wait { ms: 500 },
    }
}

fn mute_index(mute: Option<&Mute>) -> i32 {
    match mute {
        None | Some(Mute::System) => 0,
        Some(Mute::Slack) => 1,
        Some(Mute::Zoom) => 2,
        Some(Mute::Teams) => 3,
        Some(Mute::Chime) => 4,
        Some(Mute::Custom { .. }) => 5,
    }
}

fn mute_for(index: i32) -> Option<Mute> {
    match index {
        1 => Some(Mute::Slack),
        2 => Some(Mute::Zoom),
        3 => Some(Mute::Teams),
        4 => Some(Mute::Chime),
        5 => Some(Mute::Custom {
            keys: String::new(),
            app: String::new(),
        }),
        _ => None,
    }
}

/// "cmd+shift+a" → "⌘⇧A" on a Mac, "Ctrl+Shift+A" elsewhere.
pub fn display_keys(keys: &str) -> String {
    if keys.trim().is_empty() {
        return String::new();
    }
    let tokens: Vec<&str> = keys.split('+').map(str::trim).collect();
    let Some((key, mods)) = tokens.split_last() else {
        return String::new();
    };
    let key = key_symbol(key);
    if cfg!(target_os = "macos") {
        let mut out = String::new();
        for m in ["ctrl", "option", "shift", "cmd"] {
            if mods.iter().any(|x| canonical_modifier(x) == m) {
                out.push_str(match m {
                    "ctrl" => "⌃",
                    "option" => "⌥",
                    "shift" => "⇧",
                    _ => "⌘",
                });
            }
        }
        out + &key
    } else {
        let mut parts: Vec<String> = Vec::new();
        for (m, name) in [
            ("ctrl", "Ctrl"),
            ("option", "Alt"),
            ("shift", "Shift"),
            ("cmd", "Win"),
        ] {
            if mods.iter().any(|x| canonical_modifier(x) == m) {
                parts.push(name.into());
            }
        }
        parts.push(key);
        parts.join("+")
    }
}

fn canonical_modifier(name: &str) -> &'static str {
    match name.to_ascii_lowercase().as_str() {
        "command" | "cmd" | "win" | "super" | "meta" => "cmd",
        "control" | "ctrl" => "ctrl",
        "alt" | "option" | "opt" => "option",
        "shift" => "shift",
        _ => "fn",
    }
}

fn key_symbol(name: &str) -> String {
    const KEYS_TSV: &str = include_str!("../../assets/keys.tsv");
    KEYS_TSV
        .lines()
        .find_map(|line| {
            let parts: Vec<&str> = line.split('\t').collect();
            (parts.first() == Some(&name.to_ascii_lowercase().as_str()))
                .then(|| parts.get(2).map(|s| s.to_string()))
        })
        .flatten()
        .unwrap_or_else(|| name.to_uppercase())
}

/// A Slint key event → our key name ("a", "f5", "space", "left"…).
pub fn key_name(text: &str) -> Option<String> {
    let mut chars = text.chars();
    let c = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    let name = match c {
        '\u{8}' => "delete",
        '\t' | '\u{19}' => "tab",
        '\n' | '\r' => "return",
        '\u{1b}' => "escape",
        '\u{7f}' => "forwarddelete",
        ' ' => "space",
        '\u{F700}' => "up",
        '\u{F701}' => "down",
        '\u{F702}' => "left",
        '\u{F703}' => "right",
        '\u{F729}' => "home",
        '\u{F72B}' => "end",
        '\u{F72C}' => "pageup",
        '\u{F72D}' => "pagedown",
        '\u{F704}'..='\u{F717}' => return Some(format!("f{}", c as u32 - 0xF704 + 1)),
        '-' | '_' => "minus",
        '=' | '+' => "equal",
        '[' | '{' => "leftbracket",
        ']' | '}' => "rightbracket",
        ';' | ':' => "semicolon",
        '\'' | '"' => "quote",
        ',' | '<' => "comma",
        '.' | '>' => "period",
        '/' | '?' => "slash",
        '\\' | '|' => "backslash",
        '`' | '~' => "grave",
        '!' => "1",
        '@' => "2",
        '#' => "3",
        '$' => "4",
        '%' => "5",
        '^' => "6",
        '&' => "7",
        '*' => "8",
        '(' => "9",
        ')' => "0",
        c if c.is_ascii_alphanumeric() => return Some(c.to_ascii_lowercase().to_string()),
        _ => return None,
    };
    Some(name.to_owned())
}

/// Builds "cmd+shift+a" from a key event. Slint reports ⌘ as `control` on a
/// Mac (and Ctrl as `meta`); elsewhere `meta` is the Windows key.
pub fn shortcut_from_event(
    text: &str,
    control: bool,
    alt: bool,
    shift: bool,
    meta: bool,
) -> Option<String> {
    let key = key_name(text)?;
    let (cmd, ctrl) = if cfg!(target_os = "macos") {
        (control, meta)
    } else {
        (meta, control)
    };
    let mut parts = Vec::new();
    if cmd {
        parts.push("cmd");
    }
    if ctrl {
        parts.push("ctrl");
    }
    if alt {
        parts.push("option");
    }
    if shift {
        parts.push("shift");
    }
    let mut out = parts.join("+");
    if !out.is_empty() {
        out.push('+');
    }
    out.push_str(&key);
    hotkey::parse(&out).ok().map(|_| out)
}

fn app_display_name(target: &str) -> String {
    let t = target.trim().trim_end_matches(['/', '\\']);
    Path::new(t)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| t.to_owned())
}

fn pick_app() -> Option<PathBuf> {
    let dialog = rfd::FileDialog::new().set_title("Choose the app this button opens");
    let dialog = if cfg!(target_os = "macos") {
        dialog
            .set_directory("/Applications")
            .add_filter("Applications", &["app"])
    } else {
        let dialog = dialog.add_filter("Programs and shortcuts", &["exe", "lnk"]);
        match std::env::var_os("ProgramData") {
            Some(data) => dialog
                .set_directory(PathBuf::from(data).join(r"Microsoft\Windows\Start Menu\Programs")),
            None => dialog,
        }
    };
    dialog.pick_file()
}

/// Center-crops to a square, scales to 128 px and stores it in `images/`.
fn store_picture(image: &image::RgbaImage) -> Option<String> {
    let side = image.width().min(image.height());
    let square = image::imageops::crop_imm(
        image,
        (image.width() - side) / 2,
        (image.height() - side) / 2,
        side,
        side,
    )
    .to_image();
    let scaled = image::imageops::resize(&square, 128, 128, image::imageops::FilterType::Lanczos3);
    let dir = os::support_dir().join("images");
    std::fs::create_dir_all(&dir).ok()?;
    let name = format!("img-{:08x}.png", rand_u32());
    scaled.save(dir.join(&name)).ok()?;
    Some(format!("{}{name}", config::IMAGE_ICON_PREFIX))
}

fn rand_u32() -> u32 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos()),
    );
    h.finish() as u32
}

struct State {
    engine: Engine,
    updater: crate::update::Updater,
    /// "Later" on the update banner (until the next start).
    update_later: bool,
    config: Config,
    /// The last config the engine accepted.
    saved: Option<Config>,
    path: Vec<usize>,
    selected: Option<usize>,
    message: String,
    icon_search: String,
    pictures: HashMap<String, Option<Image>>,
    shortcuts: Vec<String>,
    /// The screensaver photos shown in the window, and their thumbnails
    /// (None while loading).
    photo_list: Vec<PathBuf>,
    thumbs: HashMap<PathBuf, Option<Image>>,
}

impl State {
    fn actions(&self) -> &[QuickAction] {
        self.config.folder(&self.path).unwrap_or(&[])
    }

    fn actions_mut(&mut self) -> Option<&mut Vec<QuickAction>> {
        let mut list = &mut self.config.actions;
        for &index in &self.path {
            match &mut list.get_mut(index)?.kind {
                ActionKind::Folder { actions } => list = actions,
                _ => return None,
            }
        }
        Some(list)
    }

    fn selected_mut(&mut self) -> Option<&mut QuickAction> {
        let index = self.selected?;
        self.actions_mut()?.get_mut(index)
    }

    fn capacity(&self) -> usize {
        if self.path.is_empty() {
            config::MAX_ACTIONS
        } else {
            config::MAX_FOLDER_ACTIONS
        }
    }

    fn apply(&mut self) {
        match self.engine.set_config(self.config.clone()) {
            Ok(()) => {
                self.saved = Some(self.config.clone());
                self.message.clear();
            }
            Err(message) => self.message = message,
        }
    }

    /// The picture for a button, if it has one ready (app icons load in the background).
    fn picture(&mut self, action: &QuickAction, weak: &slint::Weak<MainWindow>) -> Option<Image> {
        let key = match action.icon_source()? {
            config::IconSource::App(target) => format!("app:{target}"),
            config::IconSource::Image(file) => format!("image:{file}"),
        };
        if let Some(image) = self.pictures.get(&key) {
            return image.clone();
        }
        self.pictures.insert(key.clone(), None);
        let source = action.icon_source()?;
        let weak = weak.clone();
        std::thread::spawn(move || {
            let image = crate::effects::load_icon(&source, &os::support_dir().join("images"));
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(window) = weak.upgrade() {
                    let pixels = image.map(|i| (i.width(), i.height(), i.into_raw()));
                    STATE.with(|state| {
                        if let Some(state) = state.borrow().as_ref() {
                            let image = pixels.map(|(w, h, raw)| {
                                Image::from_rgba8(
                                    SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&raw, w, h),
                                )
                            });
                            state.borrow_mut().pictures.insert(key, image);
                        }
                    });
                    refresh(&window);
                }
            });
        });
        None
    }
}

thread_local! {
    static STATE: RefCell<Option<Rc<RefCell<State>>>> = const { RefCell::new(None) };
}

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|cell| {
        let rc = cell.borrow().as_ref().expect("gui state").clone();
        let mut state = rc.borrow_mut();
        f(&mut state)
    })
}

fn color_of(color: Color) -> slint::Color {
    let rgb = color.rgb();
    slint::Color::from_rgb_u8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

fn glyph(name: &str) -> String {
    config::icons()
        .get(name)
        .map(char::to_string)
        .unwrap_or_default()
}

/// Rebuilds everything the window shows from the state.
fn refresh(window: &MainWindow) {
    let weak = window.as_weak();
    with_state(|state| {
        let actions: Vec<QuickAction> = state.actions().to_vec();
        let in_folder = !state.path.is_empty();
        let mut tiles = Vec::new();
        if in_folder {
            tiles.push(Tile {
                label: "Back".into(),
                glyph: glyph("arrow_back").into(),
                back: true,
                ..Tile::default()
            });
        }
        for (i, action) in actions.iter().enumerate() {
            let picture = state.picture(action, &weak);
            let badge = match &action.kind {
                ActionKind::Folder { actions } => actions.len().to_string(),
                ActionKind::Multi { steps } => format!("{}×", steps.len()),
                ActionKind::Hotkey { .. } => "⌘".into(),
                _ => String::new(),
            };
            tiles.push(Tile {
                label: action.label.clone().into(),
                glyph: glyph(if action.icon == config::APP_ICON {
                    "apps"
                } else {
                    &action.icon
                })
                .into(),
                has_image: picture.is_some(),
                image: picture.unwrap_or_default(),
                live: action.live.is_some(),
                color: color_of(action.color),
                badge: badge.into(),
                selected: state.selected == Some(i),
                ..Tile::default()
            });
        }
        if actions.len() < state.capacity() {
            tiles.push(Tile {
                add: true,
                ..Tile::default()
            });
        }
        while tiles.len() < 9 {
            tiles.push(Tile {
                empty: true,
                ..Tile::default()
            });
        }
        window.set_tiles(ModelRc::new(VecModel::from(tiles)));
        let crumbs: Vec<SharedString> = folder_names(&state.config, &state.path)
            .into_iter()
            .map(Into::into)
            .collect();
        window.set_breadcrumb(ModelRc::new(VecModel::from(crumbs)));

        let editor = match state
            .selected
            .and_then(|i| actions.get(i).cloned().map(|a| (i, a)))
        {
            Some((index, action)) => editor_for(state, &action, index, actions.len(), &weak),
            None => Editor::default(),
        };
        window.set_editor(editor);
        window.set_message(state.message.clone().into());

        let icons: Vec<IconChoice> = {
            let mut names: Vec<(&String, &char)> = config::icons().iter().collect();
            names.sort_by_key(|(n, _)| (*n).clone());
            names
                .into_iter()
                .filter(|(n, _)| {
                    state.icon_search.is_empty() || n.contains(&state.icon_search.to_lowercase())
                })
                .map(|(n, g)| IconChoice {
                    name: n.clone().into(),
                    glyph: g.to_string().into(),
                })
                .collect()
        };
        window.set_icon_choices(ModelRc::new(VecModel::from(icons)));

        let f = &state.config.focus;
        window.set_focus_minutes(f.focus_minutes.into());
        window.set_focus_choices(
            f.choices
                .iter()
                .map(u16::to_string)
                .collect::<Vec<_>>()
                .join(", ")
                .into(),
        );
        window.set_short_break(f.short_break_minutes.into());
        window.set_long_break(f.long_break_minutes.into());
        window.set_rounds(f.rounds_before_long_break.into());
        let mut names: Vec<SharedString> = vec!["None".into()];
        names.extend(
            state
                .shortcuts
                .iter()
                .map(|s| SharedString::from(s.as_str())),
        );
        let index_of = |name: &str| -> i32 {
            if name.is_empty() {
                0
            } else {
                state
                    .shortcuts
                    .iter()
                    .position(|s| s == name)
                    .map_or(0, |p| p as i32 + 1)
            }
        };
        window.set_on_start_index(index_of(&f.on_start_shortcut));
        window.set_on_end_index(index_of(&f.on_end_shortcut));
        window.set_shortcut_names(ModelRc::new(VecModel::from(names)));
    });
}

fn folder_names(config: &Config, path: &[usize]) -> Vec<String> {
    (0..path.len())
        .filter_map(|depth| {
            config
                .folder(&path[..depth])?
                .get(path[depth])
                .map(|a| a.label.clone())
        })
        .collect()
}

fn editor_for(
    state: &mut State,
    action: &QuickAction,
    index: usize,
    count: usize,
    weak: &slint::Weak<MainWindow>,
) -> Editor {
    let picture = state.picture(action, weak);
    let builtin = match action.kind {
        ActionKind::Builtin { builtin } => Some(builtin),
        _ => None,
    };
    let (text, keys, app) = match &action.kind {
        ActionKind::Shortcut { name } => (name.clone(), String::new(), String::new()),
        ActionKind::Open { target } => (target.clone(), String::new(), target.clone()),
        ActionKind::Shell { command } => (command.clone(), String::new(), String::new()),
        ActionKind::Hotkey { keys, app } => (String::new(), keys.clone(), app.clone()),
        _ => (String::new(), String::new(), String::new()),
    };
    let app_image = match &action.kind {
        ActionKind::Open { target } if is_app(target) => {
            let probe = QuickAction {
                icon: config::APP_ICON.into(),
                ..action.clone()
            };
            state.picture(&probe, weak)
        }
        _ => None,
    };
    let (mute_keys, mute_app) = match &action.mute {
        Some(Mute::Custom { keys, app }) => (keys.clone(), app.clone()),
        _ => (String::new(), String::new()),
    };
    let steps: Vec<StepRow> = match &action.kind {
        ActionKind::Multi { steps } => steps
            .iter()
            .map(|step| {
                let (text, keys, app, builtin, ms) = match step {
                    Step::Builtin { builtin } => {
                        (String::new(), String::new(), String::new(), *builtin, 0)
                    }
                    Step::Shortcut { name } => (
                        name.clone(),
                        String::new(),
                        String::new(),
                        Builtin::PlayPause,
                        0,
                    ),
                    Step::Open { target } => (
                        target.clone(),
                        String::new(),
                        String::new(),
                        Builtin::PlayPause,
                        0,
                    ),
                    Step::Shell { command } => (
                        command.clone(),
                        String::new(),
                        String::new(),
                        Builtin::PlayPause,
                        0,
                    ),
                    Step::Hotkey { keys, app } => (
                        String::new(),
                        keys.clone(),
                        app.clone(),
                        Builtin::PlayPause,
                        0,
                    ),
                    Step::Wait { ms } => (
                        String::new(),
                        String::new(),
                        String::new(),
                        Builtin::PlayPause,
                        *ms,
                    ),
                };
                StepRow {
                    kind: step_index(step),
                    builtin: step_builtins()
                        .iter()
                        .position(|b| *b == builtin)
                        .unwrap_or(0) as i32,
                    text: text.into(),
                    keys_display: display_keys(&keys).into(),
                    app_name: if app.is_empty() {
                        SharedString::new()
                    } else {
                        app_display_name(&app).into()
                    },
                    ms: ms as i32,
                }
            })
            .collect(),
        _ => Vec::new(),
    };
    Editor {
        valid: true,
        label: action.label.clone().into(),
        icon_name: action.icon.clone().into(),
        glyph: glyph(if action.icon == config::APP_ICON {
            "apps"
        } else {
            &action.icon
        })
        .into(),
        has_image: picture.is_some(),
        image: picture.unwrap_or_default(),
        is_app_icon: action.icon == config::APP_ICON,
        color: COLORS.iter().position(|c| *c == action.color).unwrap_or(0) as i32,
        kind: kind_index(&action.kind),
        builtin: builtin
            .and_then(|b| BUILTINS.iter().position(|(x, _)| *x == b))
            .unwrap_or(0) as i32,
        text: text.into(),
        keys_display: display_keys(&keys).into(),
        app_name: if app.is_empty() {
            SharedString::new()
        } else {
            app_display_name(&app).into()
        },
        has_app_image: app_image.is_some(),
        app_image: app_image.unwrap_or_default(),
        can_app_icon: matches!(&action.kind, ActionKind::Open { target } if is_app(target)),
        folder_count: match &action.kind {
            ActionKind::Folder { actions } => actions.len() as i32,
            _ => 0,
        },
        live_on: action.live.is_some(),
        live_command: action
            .live
            .as_ref()
            .map(|l| l.command.clone())
            .unwrap_or_default()
            .into(),
        live_every: action.live.as_ref().map_or(10, |l| l.every_secs as i32),
        is_mic: builtin == Some(Builtin::MicMute),
        mute: mute_index(action.mute.as_ref()),
        mute_keys_display: display_keys(&mute_keys).into(),
        mute_app_name: if mute_app.is_empty() {
            SharedString::new()
        } else {
            app_display_name(&mute_app).into()
        },
        steps: ModelRc::new(VecModel::from(steps)),
        can_move_back: index > 0,
        can_move_forward: index + 1 < count,
    }
}

fn step_builtins() -> Vec<Builtin> {
    BUILTINS
        .iter()
        .map(|(b, _)| *b)
        .filter(|b| *b != Builtin::FocusToggle)
        .collect()
}

fn is_app(target: &str) -> bool {
    let t = target.trim();
    !t.is_empty()
        && !t.contains("://")
        && (t.ends_with(".app")
            || t.ends_with(".exe")
            || t.ends_with(".lnk")
            || !t.contains(['/', '\\']))
}

/// Thumbnail edge in pixels (cells are 96 px; 2× for high-DPI screens).
const THUMB_SIZE: u32 = 192;

/// Fills the window's photo grid from `state.photo_list`, starting thumbnail
/// loads for the photos that have none yet.
fn set_photo_model(window: &MainWindow, state: &mut State) {
    let mut thumbs = Vec::with_capacity(state.photo_list.len());
    for path in &state.photo_list {
        let image = match state.thumbs.get(path) {
            Some(image) => image.clone(),
            None => {
                state.thumbs.insert(path.clone(), None);
                load_thumb(window, path.clone());
                None
            }
        };
        thumbs.push(PhotoThumb {
            name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
                .into(),
            loaded: image.is_some(),
            image: image.unwrap_or_default(),
        });
    }
    window.set_photos(ModelRc::new(VecModel::from(thumbs)));
}

fn load_thumb(window: &MainWindow, path: PathBuf) {
    let weak = window.as_weak();
    std::thread::spawn(move || {
        let thumb = os::open_image(&path).map(|image| {
            image::DynamicImage::ImageRgba8(image)
                .resize_to_fill(THUMB_SIZE, THUMB_SIZE, image::imageops::FilterType::Triangle)
                .to_rgba8()
        });
        let pixels = thumb.map(|t| (t.width(), t.height(), t.into_raw()));
        let _ = slint::invoke_from_event_loop(move || {
            let Some(window) = weak.upgrade() else { return };
            let image = pixels.map(|(w, h, raw)| {
                Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&raw, w, h))
            });
            with_state(|state| {
                // A photo that can't be read shows as an empty cell.
                state.thumbs.insert(path, Some(image.unwrap_or_default()));
                set_photo_model(&window, state);
            });
        });
    });
}

/// Copies `source` into `folder` under a name that isn't taken yet.
fn copy_photo_into(folder: &Path, source: &Path) -> std::io::Result<PathBuf> {
    let stem = source
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "photo".into());
    let ext = source
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let mut target = folder.join(format!("{stem}.{ext}"));
    let mut n = 2;
    while target.exists() {
        target = folder.join(format!("{stem} {n}.{ext}"));
        n += 1;
    }
    std::fs::copy(source, &target)?;
    Ok(target)
}

fn refresh_status(window: &MainWindow) {
    let adopt = with_state(|state| {
        let status = state.engine.status();
        window.set_screen_connected(status.connected);
        window.set_port(status.port.clone().unwrap_or_default().into());
        window.set_firmware(status.firmware.clone().unwrap_or_default().into());
        window.set_config_path(status.config_path.display().to_string().into());
        window.set_config_error(status.config_error.clone().unwrap_or_default().into());
        window.set_sessions_today(status.sessions_today as i32);
        window.set_accessibility(os::accessibility_granted());
        window.set_start_at_login(os::starts_at_login());
        let firmware = status.firmware.clone().unwrap_or_default();
        window.set_bundled_firmware(
            if crate::flash::bundled() {
                crate::flash::BUNDLED_VERSION
            } else {
                ""
            }
            .into(),
        );
        window.set_update_available(status.connected && crate::flash::update_available(&firmware));
        let (flashing, progress, text) = match &status.flash {
            None => (false, 0.0, String::new()),
            Some(crate::flash::Progress::Connecting) => {
                (true, 0.0, "Connecting to the screen…".into())
            }
            Some(crate::flash::Progress::Writing(p)) => (
                true,
                *p,
                format!("Updating the screen… {}%", (p * 100.0).round()),
            ),
            Some(crate::flash::Progress::Restarting) => {
                (true, 1.0, "Restarting the screen…".into())
            }
            Some(crate::flash::Progress::Done) => (
                false,
                1.0,
                format!("Screen updated to {}.", crate::flash::BUNDLED_VERSION),
            ),
            Some(crate::flash::Progress::Failed(e)) => {
                (false, 0.0, format!("Screen update failed: {e}"))
            }
        };
        let updates = &status.config.updates;
        window.set_update_check(updates.check);
        window.set_update_auto(updates.auto_install);
        use crate::update::State as U;
        let update = state.updater.state();
        let (ready, update_text) = match &update {
            U::Idle => (String::new(), String::new()),
            U::Checking => (String::new(), "Checking…".into()),
            U::UpToDate => (
                String::new(),
                format!("Deskscreen {} is up to date.", crate::update::CURRENT),
            ),
            U::Downloading { version, progress } => (
                String::new(),
                format!("Downloading {version}… {}%", (progress * 100.0).round()),
            ),
            U::Ready { version } => (
                version.clone(),
                format!("{version} is downloaded and checked."),
            ),
            U::Installing { version } => (String::new(), format!("Installing {version}…")),
            U::Failed(error) => (String::new(), error.clone()),
        };
        window.set_update_ready(
            if state.update_later && !ready.is_empty() {
                String::new()
            } else {
                ready
            }
            .into(),
        );
        window.set_update_text(update_text.into());
        window.set_flashing(flashing);
        window.set_flash_progress(progress);
        window.set_flash_text(text.into());
        let s = status.settings.unwrap_or_default();
        window.set_flip(s.flip);
        window.set_nav_tabs(s.nav_tabs);
        window.set_nav_dots(s.nav_dots);
        window.set_nav_hold(s.nav_hold);
        window.set_off_sleep(s.off_sleep);
        window.set_off_offline(s.off_offline);
        window.set_has_screensaver(status.settings.is_none_or(|s| s.has_screensaver()));
        window.set_bright(i32::from(s.bright));
        window.set_night(s.night);
        window.set_lock_with_computer(s.lock);
        window.set_night_bright(i32::from(s.night_bright));
        window.set_night_from(i32::from(s.night_from / 30));
        window.set_night_to(i32::from(s.night_to / 30));
        window.set_idle_index(match s.idle_mode() {
            IdleMode::Clock => 0,
            IdleMode::Photos => 1,
            IdleMode::Off => 2,
        });
        window.set_saver_off_index(nearest(&SAVER_OFF, u32::from(s.saver_off)) as i32);
        let screensaver = &status.config.screensaver;
        let folder = screensaver.folder(&os::support_dir());
        window.set_photos_folder(folder.display().to_string().into());
        let photos = crate::saver::list_photos(&folder);
        window.set_photo_count(photos.len() as i32);
        window.set_photos_managed(folder == os::support_dir().join("screensaver"));
        if photos != state.photo_list {
            state.photo_list = photos;
            set_photo_model(window, state);
        }
        window.set_photo_every_index(nearest(&PHOTO_EVERY, screensaver.every_secs) as i32);
        // Pick up a config edited elsewhere (by hand), unless we're mid-edit.
        let loaded = !status.config_path.as_os_str().is_empty();
        if loaded && state.message.is_empty() && state.saved.as_ref() != Some(&status.config) {
            state.config = status.config.clone();
            state.saved = Some(status.config);
            if state.config.folder(&state.path).is_none() {
                state.path.clear();
                state.selected = None;
            }
            return true;
        }
        false
    });
    if adopt {
        refresh(window);
    }
}

/// Applies an edit to the selected button and refreshes.
fn edit(window: &MainWindow, change: impl FnOnce(&mut QuickAction)) {
    with_state(|state| {
        if let Some(action) = state.selected_mut() {
            change(action);
            state.apply();
        }
    });
    refresh(window);
}

fn wire(window: &MainWindow) {
    let w = window.as_weak();
    window.on_set_page(move |page| {
        if let Some(window) = w.upgrade() {
            window.set_page(page);
        }
    });

    let w = window.as_weak();
    window.on_tile_clicked(move |tile| {
        let Some(window) = w.upgrade() else { return };
        let add = with_state(|state| {
            let offset = usize::from(!state.path.is_empty());
            let tile = tile as usize;
            if offset == 1 && tile == 0 {
                state.path.pop();
                state.selected = None;
                return false;
            }
            let index = tile - offset;
            if index < state.actions().len() {
                state.selected = Some(index);
                false
            } else {
                index == state.actions().len()
            }
        });
        if add {
            add_button(&window);
        }
        refresh(&window);
    });

    let w = window.as_weak();
    window.on_tile_double_clicked(move |tile| {
        let Some(window) = w.upgrade() else { return };
        with_state(|state| {
            let offset = usize::from(!state.path.is_empty());
            if let Some(index) = (tile as usize).checked_sub(offset)
                && matches!(
                    state.actions().get(index).map(|a| &a.kind),
                    Some(ActionKind::Folder { .. })
                )
            {
                state.path.push(index);
                state.selected = None;
            }
        });
        refresh(&window);
    });

    let w = window.as_weak();
    window.on_go_to_depth(move |depth| {
        let Some(window) = w.upgrade() else { return };
        with_state(|state| {
            state.path.truncate(depth as usize);
            state.selected = None;
        });
        refresh(&window);
    });

    let w = window.as_weak();
    window.on_edit_string(move |field, value| {
        let Some(window) = w.upgrade() else { return };
        let value = value.to_string();
        edit(&window, |action| match field.as_str() {
            "label" => action.label = value.chars().take(config::MAX_LABEL_CHARS).collect(),
            "text" => match &mut action.kind {
                ActionKind::Shortcut { name } => *name = value,
                ActionKind::Open { target } => *target = value,
                ActionKind::Shell { command } => *command = value,
                _ => {}
            },
            "hotkey-app" => {
                if let ActionKind::Hotkey { app, .. } = &mut action.kind {
                    *app = value;
                }
            }
            "live-command" => {
                if let Some(live) = &mut action.live {
                    live.command = value;
                }
            }
            _ => {}
        });
    });

    let w = window.as_weak();
    window.on_edit_int(move |field, value| {
        let Some(window) = w.upgrade() else { return };
        edit(&window, |action| match field.as_str() {
            "color" => action.color = COLORS[(value as usize).min(COLORS.len() - 1)],
            "kind" => {
                if value != kind_index(&action.kind) {
                    action.kind = empty_kind(value);
                    action.mute = None;
                    if action.icon == config::APP_ICON {
                        action.icon = if value == 6 {
                            "folder".into()
                        } else {
                            "apps".into()
                        };
                    }
                }
            }
            "builtin" => {
                let builtin = BUILTINS[(value as usize).min(BUILTINS.len() - 1)].0;
                action.kind = ActionKind::Builtin { builtin };
                if builtin != Builtin::MicMute {
                    action.mute = None;
                }
            }
            "mute" => action.mute = mute_for(value),
            "live-every" => {
                if let Some(live) = &mut action.live {
                    live.every_secs = value.clamp(2, 3600) as u32;
                }
            }
            "live-preset" => {
                let command = live_presets()[(value as usize).min(4)].to_owned();
                match &mut action.live {
                    Some(live) => live.command = command,
                    None => {
                        action.live = Some(Live {
                            command,
                            every_secs: 10,
                        })
                    }
                }
            }
            _ => {}
        });
    });

    let w = window.as_weak();
    window.on_edit_bool(move |field, value| {
        let Some(window) = w.upgrade() else { return };
        if field == "open-folder" {
            with_state(|state| {
                if let Some(index) = state.selected {
                    state.path.push(index);
                    state.selected = None;
                }
            });
            refresh(&window);
            return;
        }
        edit(&window, |action| {
            if field == "live" {
                action.live = value.then(|| Live {
                    command: live_presets()[3].into(),
                    every_secs: 10,
                });
            }
        });
    });

    let w = window.as_weak();
    window.on_choose_app(move |field| {
        let Some(window) = w.upgrade() else { return };
        let Some(app) = pick_app() else { return };
        let path = app.display().to_string();
        edit(&window, |action| match field.as_str() {
            "target" => {
                let previous = match &action.kind {
                    ActionKind::Open { target } => app_display_name(target),
                    _ => String::new(),
                };
                if action.label.is_empty() || action.label == "New" || action.label == previous {
                    action.label = app_display_name(&path)
                        .chars()
                        .take(config::MAX_LABEL_CHARS)
                        .collect();
                }
                if action.icon == "apps" {
                    action.icon = config::APP_ICON.into();
                }
                action.kind = ActionKind::Open { target: path };
            }
            "hotkey-app" => {
                if let ActionKind::Hotkey { app, .. } = &mut action.kind {
                    *app = path;
                }
            }
            "mute-app" => {
                if let Some(Mute::Custom { app, .. }) = &mut action.mute {
                    *app = path;
                }
            }
            _ => {}
        });
    });

    let w = window.as_weak();
    window.on_record_key(move |field, text, control, alt, shift, meta| {
        let Some(window) = w.upgrade() else { return };
        let Some(keys) = shortcut_from_event(&text, control, alt, shift, meta) else {
            return;
        };
        edit(&window, |action| match field.as_str() {
            "keys" => {
                if let ActionKind::Hotkey { keys: k, .. } = &mut action.kind {
                    *k = keys;
                }
            }
            "mute-keys" => {
                if let Some(Mute::Custom { keys: k, .. }) = &mut action.mute {
                    *k = keys;
                }
            }
            _ => {}
        });
    });

    let w = window.as_weak();
    window.on_search_icons(move |text| {
        let Some(window) = w.upgrade() else { return };
        with_state(|state| state.icon_search = text.to_string());
        refresh(&window);
    });

    let w = window.as_weak();
    window.on_choose_glyph(move |name| {
        let Some(window) = w.upgrade() else { return };
        edit(&window, |action| action.icon = name.to_string());
    });

    let w = window.as_weak();
    window.on_use_app_icon(move || {
        let Some(window) = w.upgrade() else { return };
        edit(&window, |action| action.icon = config::APP_ICON.into());
    });

    let w = window.as_weak();
    window.on_choose_image(move || {
        let Some(window) = w.upgrade() else { return };
        let Some(path) = rfd::FileDialog::new()
            .set_title("Choose a picture for this button")
            .pick_file()
        else {
            return;
        };
        match os::open_image(&path).and_then(|image| store_picture(&image)) {
            Some(icon) => edit(&window, |action| action.icon = icon),
            None => {
                with_state(|state| state.message = format!("Couldn't open {}", path.display()));
                refresh(&window);
            }
        }
    });

    let w = window.as_weak();
    window.on_use_emoji(move |text| {
        let Some(window) = w.upgrade() else { return };
        match os::render_emoji(&text).and_then(|image| store_picture(&image)) {
            Some(icon) => edit(&window, |action| action.icon = icon),
            None => {
                with_state(|state| {
                    state.message = "Emoji pictures aren't available on this computer yet".into()
                });
                refresh(&window);
            }
        }
    });

    let w = window.as_weak();
    window.on_move_button(move |delta| {
        let Some(window) = w.upgrade() else { return };
        with_state(|state| {
            let Some(index) = state.selected else { return };
            let target = index as i32 + delta;
            let Some(list) = state.actions_mut() else {
                return;
            };
            if target < 0 || target as usize >= list.len() {
                return;
            }
            list.swap(index, target as usize);
            state.selected = Some(target as usize);
            state.apply();
        });
        refresh(&window);
    });

    let w = window.as_weak();
    window.on_remove_button(move || {
        let Some(window) = w.upgrade() else { return };
        with_state(|state| {
            let Some(index) = state.selected else { return };
            if let Some(list) = state.actions_mut() {
                list.remove(index);
            }
            state.selected = None;
            state.apply();
        });
        refresh(&window);
    });

    let w = window.as_weak();
    window.on_step_string(move |index, field, value| {
        let Some(window) = w.upgrade() else { return };
        edit(&window, |action| {
            if let ActionKind::Multi { steps } = &mut action.kind
                && let Some(step) = steps.get_mut(index as usize)
                && field == "text"
            {
                let value = value.to_string();
                match step {
                    Step::Shortcut { name } => *name = value,
                    Step::Open { target } => *target = value,
                    Step::Shell { command } => *command = value,
                    _ => {}
                }
            }
        });
    });

    let w = window.as_weak();
    window.on_step_int(move |index, field, value| {
        let Some(window) = w.upgrade() else { return };
        edit(&window, |action| {
            let ActionKind::Multi { steps } = &mut action.kind else {
                return;
            };
            let Some(step) = steps.get_mut(index as usize) else {
                return;
            };
            match field.as_str() {
                "kind" if value != step_index(step) => *step = empty_step(value),
                "builtin" => {
                    let list = step_builtins();
                    *step = Step::Builtin {
                        builtin: list[(value as usize).min(list.len() - 1)],
                    };
                }
                "ms" => {
                    *step = Step::Wait {
                        ms: value.clamp(0, config::MAX_WAIT_MS as i32) as u32,
                    }
                }
                _ => {}
            }
        });
    });

    let w = window.as_weak();
    window.on_step_add(move |kind| {
        let Some(window) = w.upgrade() else { return };
        edit(&window, |action| {
            if let ActionKind::Multi { steps } = &mut action.kind
                && steps.len() < config::MAX_STEPS
            {
                steps.push(empty_step(kind));
            }
        });
    });

    let w = window.as_weak();
    window.on_step_remove(move |index| {
        let Some(window) = w.upgrade() else { return };
        edit(&window, |action| {
            if let ActionKind::Multi { steps } = &mut action.kind
                && steps.len() > 1
                && (index as usize) < steps.len()
            {
                steps.remove(index as usize);
            }
        });
    });

    let w = window.as_weak();
    window.on_step_move(move |index, delta| {
        let Some(window) = w.upgrade() else { return };
        edit(&window, |action| {
            if let ActionKind::Multi { steps } = &mut action.kind {
                let target = index + delta;
                if index >= 0 && target >= 0 && (target as usize) < steps.len() {
                    steps.swap(index as usize, target as usize);
                }
            }
        });
    });

    let w = window.as_weak();
    window.on_step_choose_app(move |index, field| {
        let Some(window) = w.upgrade() else { return };
        let Some(app) = pick_app() else { return };
        let path = app.display().to_string();
        edit(&window, |action| {
            if let ActionKind::Multi { steps } = &mut action.kind
                && let Some(step) = steps.get_mut(index as usize)
            {
                match (step, field.as_str()) {
                    (Step::Open { target }, "target") => *target = path,
                    (Step::Hotkey { app, .. }, "app") => *app = path,
                    _ => {}
                }
            }
        });
    });

    let w = window.as_weak();
    window.on_step_record_key(move |index, text, control, alt, shift, meta| {
        let Some(window) = w.upgrade() else { return };
        let Some(keys) = shortcut_from_event(&text, control, alt, shift, meta) else {
            return;
        };
        edit(&window, |action| {
            if let ActionKind::Multi { steps } = &mut action.kind
                && let Some(Step::Hotkey { keys: k, .. }) = steps.get_mut(index as usize)
            {
                *k = keys;
            }
        });
    });

    let w = window.as_weak();
    window.on_focus_int(move |field, value| {
        let Some(window) = w.upgrade() else { return };
        with_state(|state| {
            let f = &mut state.config.focus;
            let minutes = value.clamp(1, 180) as u16;
            match field.as_str() {
                "focus" => f.focus_minutes = minutes,
                "short" => f.short_break_minutes = minutes,
                "long" => f.long_break_minutes = minutes,
                "rounds" => f.rounds_before_long_break = value.clamp(1, 12) as u8,
                _ => {}
            }
            state.apply();
        });
        refresh(&window);
    });

    let w = window.as_weak();
    window.on_focus_string(move |field, value| {
        let Some(window) = w.upgrade() else { return };
        with_state(|state| {
            let value = value.to_string();
            let shortcut = if value == "None" {
                String::new()
            } else {
                value.clone()
            };
            let f = &mut state.config.focus;
            match field.as_str() {
                "choices" => {
                    let choices: Vec<u16> = value
                        .split([',', ' '])
                        .filter_map(|v| v.trim().parse().ok())
                        .filter(|m| (1..=180).contains(m))
                        .take(4)
                        .collect();
                    if choices.is_empty() {
                        return;
                    }
                    f.choices = choices;
                }
                "on-start" => f.on_start_shortcut = shortcut,
                "on-end" => f.on_end_shortcut = shortcut,
                _ => {}
            }
            state.apply();
        });
        refresh(&window);
    });

    let w = window.as_weak();
    window.on_refresh_shortcuts(move || {
        let Some(window) = w.upgrade() else { return };
        with_state(|state| state.shortcuts = os::shortcut_names());
        refresh(&window);
    });

    let w = window.as_weak();
    window.on_set_setting(move |key, value| {
        let mut patch = SettingsPatch::default();
        match key.as_str() {
            "flip" => patch.flip = Some(value),
            "nav_tabs" => patch.nav_tabs = Some(value),
            "nav_dots" => patch.nav_dots = Some(value),
            "nav_hold" => patch.nav_hold = Some(value),
            "off_idle" => patch.off_idle = Some(value),
            "off_sleep" => patch.off_sleep = Some(value),
            "off_offline" => patch.off_offline = Some(value),
            "night" => patch.night = Some(value),
            "lock" => patch.lock = Some(value),
            _ => return,
        }
        with_state(|state| state.engine.set_settings(patch));
        if let Some(window) = w.upgrade() {
            refresh_status(&window);
        }
    });

    let w = window.as_weak();
    window.on_set_setting_int(move |key, value| {
        let mut patch = SettingsPatch::default();
        let percent = |low: i32| Some(value.clamp(low, 100) as u8);
        match key.as_str() {
            "bright" => patch.bright = percent(10),
            "night_bright" => patch.night_bright = percent(5),
            "night_from" => patch.night_from = Some(value.clamp(0, 1439) as u16),
            "night_to" => patch.night_to = Some(value.clamp(0, 1439) as u16),
            "idle" => {
                patch.idle = Some(match value {
                    1 => IdleMode::Photos,
                    2 => IdleMode::Off,
                    _ => IdleMode::Clock,
                })
            }
            "saver_off_index" => {
                patch.saver_off = SAVER_OFF
                    .get(value as usize)
                    .map(|(minutes, _)| *minutes as u16)
            }
            _ => return,
        }
        with_state(|state| state.engine.set_settings(patch));
        if let Some(window) = w.upgrade() {
            refresh_status(&window);
        }
    });

    let w = window.as_weak();
    window.on_choose_photos_folder(move || {
        let Some(window) = w.upgrade() else { return };
        let current = with_state(|state| state.config.screensaver.folder(&os::support_dir()));
        let _ = std::fs::create_dir_all(&current);
        let Some(dir) = rfd::FileDialog::new()
            .set_title("Choose the folder of screensaver photos")
            .set_directory(&current)
            .pick_folder()
        else {
            return;
        };
        with_state(|state| {
            state.config.screensaver.photos_dir = dir.display().to_string();
            state.apply();
        });
        refresh(&window);
        refresh_status(&window);
    });

    let w = window.as_weak();
    window.on_add_photos(move || {
        let Some(window) = w.upgrade() else { return };
        let folder = with_state(|state| state.config.screensaver.folder(&os::support_dir()));
        let Some(files) = rfd::FileDialog::new()
            .set_title("Add screensaver photos")
            .add_filter("Pictures", crate::saver::PHOTO_EXTENSIONS)
            .pick_files()
        else {
            return;
        };
        if let Err(error) = std::fs::create_dir_all(&folder) {
            log!("screensaver: couldn't create {}: {error}", folder.display());
            return;
        }
        for file in files {
            match copy_photo_into(&folder, &file) {
                Ok(target) => log!("screensaver: added {}", target.display()),
                Err(error) => log!("screensaver: couldn't add {}: {error}", file.display()),
            }
        }
        refresh_status(&window);
    });

    let w = window.as_weak();
    window.on_remove_photo(move |index| {
        let Some(window) = w.upgrade() else { return };
        with_state(|state| {
            // Only photos in Deskscreen's own folder (copies) are removed here.
            let managed = os::support_dir().join("screensaver");
            let Some(path) = state.photo_list.get(index as usize).cloned() else {
                return;
            };
            if path.parent() != Some(managed.as_path()) {
                return;
            }
            match std::fs::remove_file(&path) {
                Ok(()) => log!("screensaver: removed {}", path.display()),
                Err(error) => log!("screensaver: couldn't remove {}: {error}", path.display()),
            }
            state.thumbs.remove(&path);
        });
        refresh_status(&window);
    });

    window.on_open_photos_folder(|| {
        let folder = with_state(|state| state.config.screensaver.folder(&os::support_dir()));
        let _ = std::fs::create_dir_all(&folder);
        let _ = os::open(&folder.display().to_string());
    });

    let w = window.as_weak();
    window.on_set_photo_every(move |index| {
        let Some(window) = w.upgrade() else { return };
        let Some((secs, _)) = PHOTO_EVERY.get(index as usize) else {
            return;
        };
        with_state(|state| {
            state.config.screensaver.every_secs = *secs;
            state.apply();
        });
        refresh_status(&window);
    });

    let w = window.as_weak();
    window.on_set_update_setting(move |key, value| {
        let Some(window) = w.upgrade() else { return };
        with_state(|state| {
            match key.as_str() {
                "check" => state.config.updates.check = value,
                "auto" => state.config.updates.auto_install = value,
                _ => return,
            }
            state.apply();
        });
        refresh_status(&window);
    });
    window.on_check_updates(|| with_state(|state| state.updater.check_now()));
    window.on_install_update(|| {
        // Show the window again once the new version is up.
        let _ = std::fs::write(crate::update::show_window_marker(), "");
        with_state(|state| state.updater.install_now());
    });
    let w = window.as_weak();
    window.on_later_update(move || {
        with_state(|state| state.update_later = true);
        if let Some(window) = w.upgrade() {
            refresh_status(&window);
        }
    });
    let w = window.as_weak();
    window.on_skip_update(move || {
        let Some(window) = w.upgrade() else { return };
        with_state(|state| {
            if let crate::update::State::Ready { version } = state.updater.state() {
                state.config.updates.skip = version;
                state.apply();
            }
            state.update_later = true;
        });
        refresh_status(&window);
    });

    let w = window.as_weak();
    window.on_update_screen(move || {
        let confirmed = rfd::MessageDialog::new()
            .set_title("Update the screen?")
            .set_description(format!(
                "Deskscreen writes firmware {} to the screen over USB. Keep it plugged in; it takes about a minute.",
                crate::flash::BUNDLED_VERSION
            ))
            .set_buttons(rfd::MessageButtons::OkCancelCustom("Update".into(), "Cancel".into()))
            .show();
        // macOS shows the custom labels and answers Custom("Update"); on
        // Windows rfd falls back to a plain OK/Cancel box and answers Ok.
        let update = matches!(confirmed, rfd::MessageDialogResult::Ok)
            || confirmed == rfd::MessageDialogResult::Custom("Update".into());
        if !update {
            return;
        }
        with_state(|state| state.engine.update_screen());
        if let Some(window) = w.upgrade() {
            refresh_status(&window);
        }
    });

    window.on_grant_accessibility(|| {
        os::request_accessibility();
        os::open_accessibility_settings();
    });
    let w = window.as_weak();
    window.on_set_start_at_login(move |on| {
        if let Err(error) = os::set_starts_at_login(on) {
            with_state(|state| state.message = format!("Start at login: {error}"));
        }
        if let Some(window) = w.upgrade() {
            refresh_status(&window);
            refresh(&window);
        }
    });
    window.on_open_log(|| os::reveal(&os::log_file()));
    window.on_show_config(|| os::reveal(&os::support_dir().join("config.toml")));
}

fn add_button(window: &MainWindow) {
    // A small native menu isn't available from Slint; ask with a file dialog
    // first (most buttons open an app) and fall back to an empty button.
    let choice = rfd::MessageDialog::new()
        .set_title("Add a button")
        .set_description("Open an app with this button?\n\nYes: choose an app. No: add a folder. Cancel: add another kind of button.")
        .set_buttons(rfd::MessageButtons::YesNoCancel)
        .show();
    let action = match choice {
        rfd::MessageDialogResult::Yes => match pick_app() {
            Some(app) => {
                let path = app.display().to_string();
                QuickAction {
                    label: app_display_name(&path)
                        .chars()
                        .take(config::MAX_LABEL_CHARS)
                        .collect(),
                    icon: config::APP_ICON.into(),
                    color: Color::Gray,
                    live: None,
                    mute: None,
                    kind: ActionKind::Open { target: path },
                }
            }
            None => return,
        },
        rfd::MessageDialogResult::No => QuickAction {
            label: "Folder".into(),
            icon: "folder".into(),
            color: Color::Blue,
            live: None,
            mute: None,
            kind: ActionKind::Folder {
                actions: Vec::new(),
            },
        },
        _ => QuickAction {
            label: "New".into(),
            icon: "apps".into(),
            color: Color::Gray,
            live: None,
            mute: None,
            kind: ActionKind::None,
        },
    };
    with_state(|state| {
        if state.actions().len() >= state.capacity() {
            return;
        }
        if let Some(list) = state.actions_mut() {
            list.push(action);
            state.selected = Some(list.len() - 1);
        }
        state.apply();
    });
    refresh(window);
}

/// If Deskscreen is already running, asks it to show its window and returns true.
pub fn show_running_instance() -> bool {
    match TcpStream::connect_timeout(
        &([127, 0, 0, 1], INSTANCE_PORT).into(),
        Duration::from_millis(300),
    ) {
        Ok(mut stream) => {
            let _ = stream.write_all(b"show\n");
            true
        }
        Err(_) => false,
    }
}

fn show_window(window: &MainWindow) {
    os::set_dock_visible(true);
    let _ = window.show();
    os::bring_to_front();
    #[cfg(windows)]
    {
        use slint::winit_030::WinitWindowAccessor;
        window.window().with_winit_window(|w| {
            w.set_minimized(false);
            w.focus_window();
        });
    }
    // The Dock policy change lands a moment later; activate again then.
    slint::Timer::single_shot(Duration::from_millis(150), os::bring_to_front);
}

/// The first time the installed app runs, it starts itself at login (the
/// switch on the Status page turns that off for good).
fn first_run_start_at_login() {
    let marker = os::support_dir().join(".start-at-login-set");
    // (On Windows the installer sets it, as chosen there.)
    let installed = std::env::current_exe()
        .is_ok_and(|exe| exe.to_string_lossy().contains(".app/Contents/MacOS/"));
    if installed && !marker.exists() {
        match os::set_starts_at_login(true) {
            Ok(()) => {
                let _ = std::fs::create_dir_all(os::support_dir());
                let _ = std::fs::write(&marker, "");
                log!("start at login: on");
            }
            Err(error) => log!("start at login: {error}"),
        }
    }
}

/// Windows: the colored app icon (a black template would vanish on a dark taskbar).
#[cfg(not(target_os = "macos"))]
fn tray_icon_image() -> tray_icon::Icon {
    let image = image::load_from_memory(include_bytes!("../assets/AppIcon.png")).expect("app icon");
    let image = image::imageops::resize(
        &image.to_rgba8(),
        32,
        32,
        image::imageops::FilterType::Lanczos3,
    );
    tray_icon::Icon::from_rgba(image.into_raw(), 32, 32).expect("tray icon")
}

/// macOS: black dots drawn as a template, which the menu bar tints.
#[cfg(target_os = "macos")]
fn tray_icon_image() -> tray_icon::Icon {
    // A 3×3 grid of rounded dots, drawn in black so macOS can tint it.
    let size = 36u32;
    let mut pixels = vec![0u8; (size * size * 4) as usize];
    let cell = 10u32;
    for gy in 0..3 {
        for gx in 0..3 {
            for y in 0..8 {
                for x in 0..8 {
                    let corner = (x == 0 || x == 7) && (y == 0 || y == 7);
                    if corner {
                        continue;
                    }
                    let px = 3 + gx * cell + x;
                    let py = 3 + gy * cell + y;
                    let i = ((py * size + px) * 4) as usize;
                    pixels[i..i + 4].copy_from_slice(&[0, 0, 0, 255]);
                }
            }
        }
    }
    tray_icon::Icon::from_rgba(pixels, size, size).expect("tray icon")
}

/// macOS: start as a menu-bar app that doesn't take the focus at login.
fn select_backend() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        use slint::winit_030::winit::platform::macos::{
            ActivationPolicy, EventLoopBuilderExtMacOS,
        };
        let mut builder = slint::winit_030::winit::event_loop::EventLoop::<
            slint::winit_030::SlintEvent,
        >::with_user_event();
        builder
            .with_activation_policy(ActivationPolicy::Accessory)
            .with_activate_ignoring_other_apps(false);
        slint::BackendSelector::new()
            .backend_name("winit".into())
            .with_winit_event_loop_builder(builder)
            .select()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The window, wired to the engine and filled with its current state.
fn build_window(engine: Engine) -> Result<MainWindow, String> {
    let window = MainWindow::new().map_err(|e| e.to_string())?;
    window.set_is_mac(cfg!(target_os = "macos"));
    window.set_version(env!("CARGO_PKG_VERSION").into());
    window.set_kind_titles(ModelRc::new(VecModel::from(
        [
            "Built-in",
            if os::SHORTCUTS_SUPPORTED {
                "Shortcut"
            } else {
                "Shortcut (macOS only)"
            },
            "Open app / URL",
            "Shell command",
            "Hotkey",
            "Multi-action",
            "Folder",
            "Nothing (display only)",
        ]
        .map(SharedString::from)
        .to_vec(),
    )));
    window.set_builtin_titles(ModelRc::new(VecModel::from(
        BUILTINS.map(|(_, t)| SharedString::from(t)).to_vec(),
    )));
    window.set_step_builtin_titles(ModelRc::new(VecModel::from(
        BUILTINS
            .iter()
            .filter(|(b, _)| *b != Builtin::FocusToggle)
            .map(|(_, t)| SharedString::from(*t))
            .collect::<Vec<_>>(),
    )));
    window.set_half_hours(ModelRc::new(VecModel::from(half_hours())));
    window.set_saver_off_titles(ModelRc::new(VecModel::from(
        SAVER_OFF
            .iter()
            .map(|(_, t)| SharedString::from(*t))
            .collect::<Vec<_>>(),
    )));
    window.set_photo_every_titles(ModelRc::new(VecModel::from(
        PHOTO_EVERY
            .iter()
            .map(|(_, t)| SharedString::from(*t))
            .collect::<Vec<_>>(),
    )));
    window.set_mute_titles(ModelRc::new(VecModel::from(
        mute_titles()
            .into_iter()
            .map(SharedString::from)
            .collect::<Vec<_>>(),
    )));

    let status = engine.status();
    let updater = {
        let engine = engine.clone();
        crate::update::start(move || engine.status().config.updates)
    };
    let state = State {
        engine,
        updater,
        update_later: false,
        config: status.config.clone(),
        saved: None,
        path: Vec::new(),
        selected: None,
        message: String::new(),
        icon_search: String::new(),
        pictures: HashMap::new(),
        photo_list: Vec::new(),
        thumbs: HashMap::new(),
        shortcuts: if os::SHORTCUTS_SUPPORTED {
            os::shortcut_names()
        } else {
            Vec::new()
        },
    };
    STATE.with(|cell| *cell.borrow_mut() = Some(Rc::new(RefCell::new(state))));
    wire(&window);
    refresh_status(&window);
    refresh(&window);
    Ok(window)
}

/// Development aid: renders each page of the window to `dir/<page>.png`.
pub fn snapshot(engine: Engine, dir: PathBuf) -> Result<(), String> {
    let window = build_window(engine)?;
    window.show().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let pages = ["actions", "focus", "screen", "status"];
    let step = Rc::new(RefCell::new(0usize));
    let timer = slint::Timer::default();
    let w = window.as_weak();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(1200),
        move || {
            let Some(window) = w.upgrade() else { return };
            refresh_status(&window);
            let mut n = step.borrow_mut();
            if *n > 0
                && let Ok(buffer) = window.window().take_snapshot()
            {
                let path = dir.join(format!("{}.png", pages[*n - 1]));
                let _ = image::RgbaImage::from_raw(
                    buffer.width(),
                    buffer.height(),
                    buffer.as_bytes().to_vec(),
                )
                .map(|img| img.save(&path));
                println!("{}", path.display());
            }
            if *n == pages.len() {
                let _ = slint::quit_event_loop();
                return;
            }
            if *n == 0 {
                // Select the first button so the inspector shows.
                with_state(|state| state.selected = Some(0));
                refresh(&window);
            }
            window.set_page(*n as i32);
            *n += 1;
        },
    );
    slint::run_event_loop_until_quit().map_err(|e| e.to_string())
}

/// Runs the window and tray until Quit. `show_now`: open the window now.
pub fn run(engine: Engine, show_now: bool) -> Result<(), String> {
    let listener = TcpListener::bind(("127.0.0.1", INSTANCE_PORT))
        .map_err(|e| format!("instance port: {e}"))?;
    select_backend()?;
    let window = build_window(engine)?;

    first_run_start_at_login();
    // "Restart now" on an update: show the window again in the new version.
    let show_now = show_now || std::fs::remove_file(crate::update::show_window_marker()).is_ok();

    // Closing the window keeps Deskscreen running in the tray.
    window.window().on_close_requested(|| {
        os::set_dock_visible(false);
        // Hand the focus back to the previous app, so opening Deskscreen
        // again (Finder, Spotlight) activates it and shows the window.
        os::hide_app();
        slint::CloseRequestResponse::HideWindow
    });

    let status_timer = slint::Timer::default();
    let w = window.as_weak();
    status_timer.start(
        slint::TimerMode::Repeated,
        Duration::from_secs(1),
        move || {
            if let Some(window) = w.upgrade() {
                refresh_status(&window);
            }
        },
    );

    // Second launches ask us to show the window.
    let w = window.as_weak();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut stream = stream;
            let mut buf = [0u8; 8];
            let _ = stream.read(&mut buf);
            let w = w.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(window) = w.upgrade() {
                    log!("opened again: showing the window");
                    show_window(&window);
                }
            });
        }
    });

    // Tray / menu bar icon (created once the event loop runs, as macOS needs).
    let open_item = tray_icon::menu::MenuItem::new("Open Deskscreen…", true, None);
    let quit_item = tray_icon::menu::MenuItem::new("Quit Deskscreen", true, None);
    let open_id = open_item.id().clone();
    let quit_id = quit_item.id().clone();
    let menu = tray_icon::menu::Menu::new();
    menu.append(&open_item).map_err(|e| e.to_string())?;
    menu.append(&tray_icon::menu::PredefinedMenuItem::separator())
        .map_err(|e| e.to_string())?;
    menu.append(&quit_item).map_err(|e| e.to_string())?;
    let tray: Rc<RefCell<Option<tray_icon::TrayIcon>>> = Rc::new(RefCell::new(None));
    let tray_slot = tray.clone();
    let tray_timer = slint::Timer::default();
    let w = window.as_weak();
    os::watch_reopen();
    tray_timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(100),
        move || {
            if (os::take_reopened() | crate::engine::take_window_request())
                && let Some(window) = w.upgrade()
            {
                log!("opened again: showing the window");
                show_window(&window);
            }
            if tray_slot.borrow().is_none() {
                // Windows: a left click opens the window, a right click the menu.
                let builder = tray_icon::TrayIconBuilder::new()
                    .with_menu_on_left_click(cfg!(target_os = "macos"));
                #[cfg(target_os = "macos")]
                let builder = builder.with_icon_templated(tray_icon_image());
                #[cfg(not(target_os = "macos"))]
                let builder = builder.with_icon(tray_icon_image());
                match builder
                    .with_tooltip("Deskscreen")
                    .with_menu(Box::new(menu.clone()))
                    .build()
                {
                    Ok(icon) => *tray_slot.borrow_mut() = Some(icon),
                    Err(error) => log!("tray icon: {error}"),
                }
            }
            while let Ok(event) = tray_icon::TrayIconEvent::receiver().try_recv() {
                if let tray_icon::TrayIconEvent::Click {
                    button: tray_icon::MouseButton::Left,
                    button_state: tray_icon::MouseButtonState::Up,
                    ..
                } = event
                    && !cfg!(target_os = "macos")
                    && let Some(window) = w.upgrade()
                {
                    show_window(&window);
                }
            }
            while let Ok(event) = tray_icon::menu::MenuEvent::receiver().try_recv() {
                if event.id == open_id {
                    if let Some(window) = w.upgrade() {
                        show_window(&window);
                    }
                } else if event.id == quit_id {
                    let _ = slint::quit_event_loop();
                }
            }
        },
    );

    if show_now {
        let w = window.as_weak();
        slint::Timer::single_shot(Duration::ZERO, move || {
            if let Some(window) = w.upgrade() {
                show_window(&window);
            }
        });
    }
    slint::run_event_loop_until_quit().map_err(|e| e.to_string())?;
    drop(tray);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_shortcuts_from_key_events() {
        // Slint's `control` is ⌘ on a Mac and Ctrl elsewhere.
        let keys = shortcut_from_event("a", true, false, true, false).unwrap();
        assert_eq!(
            keys,
            if cfg!(target_os = "macos") {
                "cmd+shift+a"
            } else {
                "ctrl+shift+a"
            }
        );
        assert_eq!(
            shortcut_from_event("\u{F708}", false, false, false, false).as_deref(),
            Some("f5")
        );
        assert_eq!(
            shortcut_from_event(" ", true, false, false, false).map(|k| k.ends_with("space")),
            Some(true)
        );
        assert_eq!(
            shortcut_from_event("!", false, false, true, false).as_deref(),
            Some("shift+1")
        );
        assert_eq!(shortcut_from_event("", false, false, false, false), None);
    }

    #[test]
    fn shows_shortcuts_the_platform_way() {
        if cfg!(target_os = "macos") {
            assert_eq!(display_keys("cmd+shift+a"), "⇧⌘A");
            assert_eq!(display_keys("ctrl+option+return"), "⌃⌥↩");
        } else {
            assert_eq!(display_keys("ctrl+shift+a"), "Ctrl+Shift+A");
        }
        assert_eq!(display_keys(""), "");
    }

    #[test]
    fn kinds_and_mutes_map_both_ways() {
        for i in 0..8 {
            assert_eq!(kind_index(&empty_kind(i)), i);
        }
        for i in 0..6 {
            assert_eq!(mute_index(mute_for(i).as_ref()), i);
        }
        for i in 0..6 {
            assert_eq!(step_index(&empty_step(i)), i);
        }
    }

    #[test]
    fn nearest_choices() {
        assert_eq!(nearest(&SAVER_OFF, 60), 2);
        assert_eq!(nearest(&SAVER_OFF, 0), 5);
        assert_eq!(nearest(&SAVER_OFF, 45), 1);
        assert_eq!(nearest(&PHOTO_EVERY, 3600), 5);
        assert_eq!(half_hours()[44], "22:00");
    }

    #[test]
    fn app_targets() {
        assert!(is_app("Slack"));
        assert!(is_app("/Applications/Slack.app"));
        assert!(is_app("C:\\Program Files\\Zoom\\Zoom.exe"));
        assert!(!is_app("https://example.com"));
        assert!(!is_app("~/Downloads"));
        assert_eq!(
            app_display_name("/Applications/Visual Studio Code.app"),
            "Visual Studio Code"
        );
    }
}
