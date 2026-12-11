//! Quick actions, focus timer and device settings: what to tell the device and
//! which side effects to run. Pure, like `session`; effects are executed by
//! `effects::run` and their outcomes come back as inputs.
//!
//! Folder navigation lives here: the device only ever shows the grid it was
//! last sent, and every per-slot message carries that grid's layout id.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

use base64::Engine;

use crate::config::{ActionKind, AppMute, Builtin, Config, IconSource, Mute, Slot};
use crate::protocol::{
    Action, DeviceSettings, FocusAction, FocusEventKind, HostMessage, SettingsPatch,
};
use crate::text::to_device_text;

/// Longest live value shown on a button.
pub const MAX_LIVE_CHARS: usize = 12;
/// How often a call app's mute state is read from its window.
pub const MUTE_PROBE_EVERY_MS: u64 = 1_000;
/// A call app that briefly can't be read keeps its last state this long.
pub const MUTE_UNKNOWN_GRACE_MS: u64 = 5_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Run a quick action; report back with `Input::ActionDone`.
    RunAction {
        layout: u32,
        index: u8,
        kind: ActionKind,
    },
    SetMicMuted(bool),
    Media(Action),
    /// Run a Shortcut by name (focus start/end hooks).
    Shortcut(String),
    /// Render a button picture on `color`; answer with `Input::IconRendered`.
    RenderIcon {
        id: u32,
        source: IconSource,
        color: u32,
    },
    /// Run a live value command; answer with `Input::LiveValue`.
    RunLive {
        key: u64,
        command: String,
    },
    /// Send a call app's mute shortcut, then return to the previous app;
    /// answer with `Input::ActionDone`.
    AppMute {
        layout: u32,
        index: u8,
        mute: AppMute,
    },
    /// Read a call app's mute state; answer with `Input::AppMuted`.
    ProbeMute {
        process: String,
    },
    Notify {
        title: String,
        body: String,
    },
    OpenConfigApp,
    SaveStats {
        date: String,
        count: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    DeviceReady,
    /// The serial link went away.
    DeviceLost,
    /// A tap on slot `index` of grid `layout` (0 = unknown grid).
    Press {
        index: u8,
        layout: u32,
    },
    /// Back to the top grid.
    Home,
    /// Outcome of a `RunAction`.
    ActionDone {
        layout: u32,
        index: u8,
        ok: bool,
    },
    MicMuted(bool),
    Focus {
        event: FocusEventKind,
        next_min: u16,
    },
    DeviceSettings(DeviceSettings),
    AppOpen,
    ConfigChanged(Config),
    SetSettings(SettingsPatch),
    /// Whether something is playing (from the Now Playing session).
    Playing(bool),
    /// The Mac's local date changed (or was read for the first time).
    Today(String),
    /// Outcome of `Effect::RenderIcon`: the JPEG, or `None` if there's no picture.
    IconRendered {
        id: u32,
        jpeg: Option<Vec<u8>>,
    },
    /// Outcome of `Effect::RunLive`: the first line of output.
    LiveValue {
        key: u64,
        text: String,
    },
    /// The computer was locked or unlocked.
    ComputerLocked(bool),
    /// Monotonic time, about once a second (drives live values).
    Tick {
        mono_ms: u64,
    },
    /// A call app's mute state from its window (`None` = couldn't tell).
    AppMuted {
        process: String,
        muted: Option<bool>,
    },
}

#[derive(Default)]
pub struct Output {
    pub messages: Vec<HostMessage>,
    pub effects: Vec<Effect>,
}

#[derive(Default)]
struct LiveState {
    text: Option<String>,
    next_due_ms: u64,
    running: bool,
}

/// A slot's details, owned so the controller can update itself while using them.
struct SlotInfo {
    back: bool,
    builtin: Option<Builtin>,
    kind: Option<ActionKind>,
    icon: Option<(u32, IconSource, u32)>,
    live: Option<(u64, String, u32)>,
    /// Mic button muting a call app rather than the whole Mac.
    mute: Option<AppMute>,
}

pub fn live_key(command: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    command.trim().hash(&mut hasher);
    hasher.finish()
}

pub struct Controller {
    config: Config,
    /// Folder indices from the top grid to the grid on screen.
    path: Vec<usize>,
    layout: u32,
    mic_muted: Option<bool>,
    playing: Option<bool>,
    /// A focus session is running as far as the start/end Shortcuts know.
    in_focus: bool,
    settings: Option<DeviceSettings>,
    computer_locked: bool,
    today: String,
    sessions_today: u32,
    icons: HashMap<u32, Vec<u8>>,
    rendering: HashSet<u32>,
    no_icon: HashSet<u32>,
    live: HashMap<u64, LiveState>,
    /// Call apps' mute states by process, and (last read time, read running).
    app_muted: HashMap<String, Option<bool>>,
    /// When each app's state was last actually read.
    app_muted_at: HashMap<String, u64>,
    mute_probed: HashMap<String, (u64, bool)>,
    now_ms: u64,
}

impl Controller {
    pub fn new(config: Config, today: String, sessions_today: u32) -> Self {
        Self {
            config,
            path: Vec::new(),
            layout: 0,
            mic_muted: None,
            playing: None,
            in_focus: false,
            settings: None,
            computer_locked: false,
            today,
            sessions_today,
            icons: HashMap::new(),
            rendering: HashSet::new(),
            no_icon: HashSet::new(),
            live: HashMap::new(),
            app_muted: HashMap::new(),
            app_muted_at: HashMap::new(),
            mute_probed: HashMap::new(),
            now_ms: 0,
        }
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn settings(&self) -> Option<DeviceSettings> {
        self.settings
    }

    /// Controls on the screen do nothing while the computer is locked (unless
    /// that's switched off on the screen).
    pub fn controls_locked(&self) -> bool {
        self.computer_locked && self.settings.is_none_or(|s| s.lock)
    }

    pub fn sessions_today(&self) -> u32 {
        self.sessions_today
    }

    pub fn path(&self) -> &[usize] {
        &self.path
    }

    pub fn handle(&mut self, input: Input) -> Output {
        let mut out = Output::default();
        match input {
            Input::DeviceReady => {
                // Settings come back from the device after `ready`; until then unknown.
                self.settings = None;
                self.path.clear();
                self.push_layout(&mut out);
                out.messages
                    .push(HostMessage::FocusConfig(self.config.focus_settings()));
                out.messages.push(HostMessage::FocusStats {
                    today: self.sessions_today,
                });
            }
            Input::DeviceLost => self.settings = None,
            Input::Press { index, layout } => self.press(index, layout, &mut out),
            Input::Home => {
                if !self.path.is_empty() {
                    self.path.clear();
                    self.push_layout(&mut out);
                }
            }
            Input::ActionDone { layout, index, ok } => {
                let toggle = self
                    .slot_infos()
                    .get(usize::from(index))
                    .is_some_and(|s| self.shows_state(s));
                if layout == self.layout && !toggle {
                    out.messages
                        .push(HostMessage::QaResult { layout, index, ok });
                }
            }
            Input::MicMuted(muted) => {
                if self.mic_muted != Some(muted) {
                    self.mic_muted = Some(muted);
                    self.push_toggle_states(&mut out);
                }
            }
            Input::Playing(playing) => {
                if self.playing != Some(playing) {
                    self.playing = Some(playing);
                    self.push_toggle_states(&mut out);
                }
            }
            Input::Focus { event, next_min } => self.focus(event, next_min, &mut out),
            Input::DeviceSettings(settings) => self.settings = Some(settings),
            Input::AppOpen if self.controls_locked() => {}
            Input::AppOpen => out.effects.push(Effect::OpenConfigApp),
            Input::ComputerLocked(locked) => self.computer_locked = locked,
            Input::ConfigChanged(config) => {
                let layout_changed = config.actions != self.config.actions;
                let focus_changed = config.focus != self.config.focus;
                self.config = config;
                if layout_changed {
                    // Images may have been replaced under the same name.
                    self.no_icon.clear();
                    self.push_layout(&mut out);
                }
                if focus_changed {
                    out.messages
                        .push(HostMessage::FocusConfig(self.config.focus_settings()));
                }
            }
            Input::SetSettings(patch) => out.messages.push(HostMessage::SettingsSet(patch)),
            Input::IconRendered { id, jpeg } => self.icon_rendered(id, jpeg, &mut out),
            Input::LiveValue { key, text } => self.live_value(key, text, &mut out),
            Input::Tick { mono_ms } => {
                self.now_ms = mono_ms;
                self.run_due_live(&mut out);
                self.run_due_mute_probes(&mut out);
            }
            Input::AppMuted { process, muted } => {
                if let Some((_, running)) = self.mute_probed.get_mut(&process) {
                    *running = false;
                }
                let known_recently = self
                    .app_muted_at
                    .get(&process)
                    .is_some_and(|at| self.now_ms.saturating_sub(*at) < MUTE_UNKNOWN_GRACE_MS);
                if muted.is_some() {
                    self.app_muted_at.insert(process.clone(), self.now_ms);
                } else if known_recently {
                    return out; // a brief gap: keep showing the last state
                }
                if self.app_muted.get(&process) != Some(&muted) {
                    self.app_muted.insert(process, muted);
                    self.push_toggle_states(&mut out);
                }
            }
            Input::Today(date) => {
                if date != self.today {
                    self.today = date;
                    self.sessions_today = 0;
                    out.messages.push(HostMessage::FocusStats { today: 0 });
                    out.effects.push(self.save_stats());
                }
            }
        }
        out
    }

    fn slot_infos(&self) -> Vec<SlotInfo> {
        self.config
            .slots(&self.path)
            .into_iter()
            .map(|slot| match slot {
                Slot::Back => SlotInfo {
                    back: true,
                    builtin: None,
                    kind: None,
                    icon: None,
                    live: None,
                    mute: None,
                },
                Slot::Action(action) => SlotInfo {
                    back: false,
                    builtin: match action.kind {
                        ActionKind::Builtin { builtin } => Some(builtin),
                        _ => None,
                    },
                    kind: Some(action.kind.clone()),
                    icon: action
                        .icon_source()
                        .map(|source| (action.icon_id(), source, action.color.rgb())),
                    live: action.live.as_ref().map(|live| {
                        (
                            live_key(&live.command),
                            live.command.trim().to_owned(),
                            live.every_secs,
                        )
                    }),
                    mute: match action.kind {
                        ActionKind::Builtin {
                            builtin: Builtin::MicMute,
                        } => action.mute.as_ref().and_then(Mute::app),
                        _ => None,
                    },
                },
            })
            .collect()
    }

    /// The grid on screen: layout, toggle states, pictures (cached now, others
    /// once rendered) and live values.
    fn push_layout(&mut self, out: &mut Output) {
        if self.config.folder(&self.path).is_none() {
            self.path.clear(); // the folder was deleted or moved
        }
        self.layout = self.layout.wrapping_add(1).max(1);
        out.messages.push(HostMessage::QaLayout {
            id: self.layout,
            buttons: self.config.qa_buttons(&self.path),
        });
        self.push_toggle_states(out);
        for (index, slot) in self.slot_infos().into_iter().enumerate() {
            let index = index as u8;
            if let Some((id, source, color)) = slot.icon {
                if let Some(jpeg) = self.icons.get(&id) {
                    out.messages.push(icon_message(index, id, jpeg));
                } else if !self.no_icon.contains(&id) && self.rendering.insert(id) {
                    out.effects.push(Effect::RenderIcon { id, source, color });
                }
            }
            if let Some((key, _, _)) = slot.live {
                let state = self.live.entry(key).or_default();
                state.next_due_ms = 0; // refresh what just came on screen
                if let Some(text) = &state.text {
                    out.messages.push(HostMessage::QaValue {
                        layout: self.layout,
                        index,
                        text: text.clone(),
                    });
                }
            }
        }
        self.run_due_live(out);
    }

    fn run_due_live(&mut self, out: &mut Output) {
        if self.settings.is_none() {
            return; // no screen: nothing to show it on
        }
        for slot in self.slot_infos() {
            let Some((key, command, every_secs)) = slot.live else {
                continue;
            };
            let state = self.live.entry(key).or_default();
            if !state.running && self.now_ms >= state.next_due_ms {
                state.running = true;
                state.next_due_ms = self.now_ms + u64::from(every_secs) * 1000;
                out.effects.push(Effect::RunLive { key, command });
            }
        }
    }

    fn live_value(&mut self, key: u64, text: String, out: &mut Output) {
        let first = text
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or("");
        let text: String = to_device_text(first).chars().take(MAX_LIVE_CHARS).collect();
        let state = self.live.entry(key).or_default();
        state.running = false;
        if state.text.as_deref() == Some(text.as_str()) {
            return;
        }
        state.text = Some(text.clone());
        for (index, slot) in self.slot_infos().iter().enumerate() {
            if slot.live.as_ref().is_some_and(|(k, _, _)| *k == key) {
                out.messages.push(HostMessage::QaValue {
                    layout: self.layout,
                    index: index as u8,
                    text: text.clone(),
                });
            }
        }
    }

    fn icon_rendered(&mut self, id: u32, jpeg: Option<Vec<u8>>, out: &mut Output) {
        self.rendering.remove(&id);
        let Some(jpeg) = jpeg else {
            self.no_icon.insert(id);
            return;
        };
        for (index, slot) in self.slot_infos().iter().enumerate() {
            if slot
                .icon
                .as_ref()
                .is_some_and(|(button_id, _, _)| *button_id == id)
            {
                out.messages.push(icon_message(index as u8, id, &jpeg));
            }
        }
        self.icons.insert(id, jpeg);
    }

    /// Whether a slot shows live state (rather than flashing ✓ / ✗).
    fn shows_state(&self, slot: &SlotInfo) -> bool {
        match &slot.mute {
            Some(mute) => self
                .app_muted
                .get(&mute.process)
                .copied()
                .flatten()
                .is_some(),
            None => slot.builtin.is_some_and(Builtin::is_toggle),
        }
    }

    fn mic_state(&self, slot: &SlotInfo) -> Option<bool> {
        match &slot.mute {
            // An app whose state can't be read shows as not muted.
            Some(mute) => Some(
                self.app_muted
                    .get(&mute.process)
                    .copied()
                    .flatten()
                    .unwrap_or(false),
            ),
            None => self.mic_muted,
        }
    }

    fn run_due_mute_probes(&mut self, out: &mut Output) {
        if self.settings.is_none() {
            return;
        }
        for slot in self.slot_infos() {
            let Some(mute) = slot.mute else { continue };
            let (last, running) = self
                .mute_probed
                .entry(mute.process.clone())
                .or_insert((0, false));
            if !*running && (*last == 0 || self.now_ms.saturating_sub(*last) >= MUTE_PROBE_EVERY_MS)
            {
                *last = self.now_ms.max(1);
                *running = true;
                out.effects.push(Effect::ProbeMute {
                    process: mute.process,
                });
            }
        }
    }

    /// `qa.state` for every toggle on screen whose state is known.
    fn push_toggle_states(&self, out: &mut Output) {
        for (index, slot) in self.slot_infos().iter().enumerate() {
            let active = match slot.builtin {
                Some(Builtin::MicMute) => self.mic_state(slot),
                Some(Builtin::PlayPause) => self.playing,
                _ => None,
            };
            if let Some(active) = active {
                out.messages.push(HostMessage::QaState {
                    layout: self.layout,
                    index: index as u8,
                    active,
                });
            }
        }
    }

    fn press(&mut self, index: u8, layout: u32, out: &mut Output) {
        // Older firmware doesn't lock its buttons itself: refuse here.
        if self.controls_locked() {
            out.messages.push(HostMessage::QaResult {
                layout: self.layout,
                index,
                ok: false,
            });
            return;
        }
        if layout != 0 && layout != self.layout {
            self.push_layout(out); // pressed on a grid that has since changed
            return;
        }
        let slots = self.slot_infos();
        let Some(slot) = slots.get(usize::from(index)) else {
            self.push_layout(out);
            return;
        };
        let layout = self.layout;
        let ok = |out: &mut Output| {
            out.messages.push(HostMessage::QaResult {
                layout,
                index,
                ok: true,
            })
        };
        if slot.back {
            self.path.pop();
            self.push_layout(out);
            return;
        }
        let Some(kind) = slot.kind.clone() else {
            return;
        };
        match kind {
            ActionKind::Folder { .. } => {
                let offset = usize::from(!self.path.is_empty()); // Back takes slot 0
                self.path.push(usize::from(index) - offset);
                self.push_layout(out);
            }
            ActionKind::None => {}
            ActionKind::Builtin {
                builtin: Builtin::MicMute,
            } if slot.mute.is_some() => {
                let mute = slot.mute.clone().expect("checked");
                // Flip now if the state is known; the next read confirms or corrects it.
                if let Some(Some(muted)) = self.app_muted.get(&mute.process).copied() {
                    self.app_muted.insert(mute.process.clone(), Some(!muted));
                    self.push_toggle_states(out);
                }
                // Read again soon after the shortcut lands.
                let soon = (self.now_ms + 700)
                    .saturating_sub(MUTE_PROBE_EVERY_MS)
                    .max(1);
                self.mute_probed.insert(mute.process.clone(), (soon, false));
                out.effects.push(Effect::AppMute {
                    layout,
                    index,
                    mute,
                });
            }
            ActionKind::Builtin { builtin } => match builtin {
                Builtin::MicMute => {
                    let muted = !self.mic_muted.unwrap_or(false);
                    out.effects.push(Effect::SetMicMuted(muted));
                    // Show it now; the poller confirms (or corrects) shortly.
                    self.mic_muted = Some(muted);
                    self.push_toggle_states(out);
                }
                Builtin::FocusToggle => {
                    out.messages.push(HostMessage::FocusCommand {
                        action: FocusAction::Toggle,
                    });
                    ok(out);
                }
                Builtin::PlayPause => {
                    out.effects.push(Effect::Media(Action::Toggle));
                    // Flip now; the next Now Playing update confirms or corrects it.
                    self.playing = Some(!self.playing.unwrap_or(false));
                    self.push_toggle_states(out);
                }
                Builtin::NextTrack => {
                    out.effects.push(Effect::Media(Action::Next));
                    ok(out);
                }
                Builtin::PreviousTrack => {
                    out.effects.push(Effect::Media(Action::Prev));
                    ok(out);
                }
                Builtin::VolumeUp => {
                    out.effects.push(Effect::Media(Action::VolUp));
                    ok(out);
                }
                Builtin::VolumeDown => {
                    out.effects.push(Effect::Media(Action::VolDown));
                    ok(out);
                }
                Builtin::DisplaySleep | Builtin::LockScreen => {
                    out.effects.push(Effect::RunAction {
                        layout,
                        index,
                        kind: ActionKind::Builtin { builtin },
                    });
                }
            },
            kind => out.effects.push(Effect::RunAction {
                layout,
                index,
                kind,
            }),
        }
    }

    fn focus(&mut self, event: FocusEventKind, next_min: u16, out: &mut Output) {
        match event {
            FocusEventKind::FocusStart | FocusEventKind::Resumed => self.focus_running(true, out),
            FocusEventKind::Paused | FocusEventKind::Stopped => self.focus_running(false, out),
            FocusEventKind::BreakStart => {}
            FocusEventKind::FocusEnd => {
                self.focus_running(false, out);
                self.sessions_today += 1;
                out.messages.push(HostMessage::FocusStats {
                    today: self.sessions_today,
                });
                out.effects.push(self.save_stats());
                out.effects.push(Effect::Notify {
                    title: "Focus done".into(),
                    body: format!("Take a {next_min} min break."),
                });
            }
            FocusEventKind::BreakEnd => out.effects.push(Effect::Notify {
                title: "Break over".into(),
                body: "Back to focus.".into(),
            }),
        }
    }

    /// Runs the start / end Shortcut when the focus state really changes.
    fn focus_running(&mut self, running: bool, out: &mut Output) {
        if self.in_focus == running {
            return;
        }
        self.in_focus = running;
        let focus = &self.config.focus;
        let shortcut = if running {
            &focus.on_start_shortcut
        } else {
            &focus.on_end_shortcut
        };
        if !shortcut.trim().is_empty() {
            out.effects
                .push(Effect::Shortcut(shortcut.trim().to_owned()));
        }
    }

    fn save_stats(&self) -> Effect {
        Effect::SaveStats {
            date: self.today.clone(),
            count: self.sessions_today,
        }
    }
}

fn icon_message(index: u8, id: u32, jpeg: &[u8]) -> HostMessage {
    HostMessage::QaIcon {
        index,
        id,
        d: base64::engine::general_purpose::STANDARD.encode(jpeg),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Color, Live, QuickAction};
    use crate::protocol::QaButton;

    fn controller() -> Controller {
        Controller::new(Config::default(), "2026-12-03".into(), 0)
    }

    fn connected(config: Config) -> Controller {
        let mut c = Controller::new(config, "2026-12-03".into(), 0);
        c.handle(Input::DeviceSettings(DeviceSettings::default()));
        c
    }

    fn action(label: &str, kind: ActionKind) -> QuickAction {
        QuickAction {
            label: label.into(),
            icon: "add".into(),
            color: Color::Gray,
            live: None,
            mute: None,
            kind,
        }
    }

    fn layout_of(out: &Output) -> Option<(u32, Vec<QaButton>)> {
        out.messages.iter().find_map(|m| match m {
            HostMessage::QaLayout { id, buttons } => Some((*id, buttons.clone())),
            _ => None,
        })
    }

    fn press(c: &mut Controller, index: u8) -> Output {
        let layout = c.layout;
        c.handle(Input::Press { index, layout })
    }

    fn render_effects(out: &Output) -> Vec<u32> {
        out.effects
            .iter()
            .filter_map(|e| match e {
                Effect::RenderIcon { id, .. } => Some(*id),
                _ => None,
            })
            .collect()
    }

    fn icon_messages(out: &Output) -> Vec<(u8, u32)> {
        out.messages
            .iter()
            .filter_map(|m| match m {
                HostMessage::QaIcon { index, id, .. } => Some((*index, *id)),
                _ => None,
            })
            .collect()
    }

    fn with_folder() -> Config {
        let mut config = Config::default();
        config.actions[8] = QuickAction {
            label: "Dev".into(),
            icon: "folder".into(),
            color: Color::Blue,
            live: None,
            mute: None,
            kind: ActionKind::Folder {
                actions: vec![
                    action(
                        "Build",
                        ActionKind::Shell {
                            command: "make".into(),
                        },
                    ),
                    QuickAction {
                        label: "Git".into(),
                        icon: "folder".into(),
                        color: Color::Gray,
                        live: None,
                        mute: None,
                        kind: ActionKind::Folder {
                            actions: vec![action(
                                "Pull",
                                ActionKind::Shell {
                                    command: "git pull".into(),
                                },
                            )],
                        },
                    },
                ],
            },
        };
        config
    }

    #[test]
    fn ready_sends_layout_focus_config_and_stats() {
        let mut c = controller();
        let out = c.handle(Input::DeviceReady);
        let (id, buttons) = layout_of(&out).unwrap();
        assert_ne!(id, 0);
        assert_eq!(buttons.len(), 9);
        assert!(matches!(out.messages[0], HostMessage::QaLayout { .. }));
        assert!(
            out.messages
                .iter()
                .any(|m| matches!(m, HostMessage::FocusConfig(_)))
        );
        assert!(out.messages.contains(&HostMessage::FocusStats { today: 0 }));
    }

    #[test]
    fn mic_press_toggles_optimistically() {
        let mut c = controller();
        c.handle(Input::DeviceReady);
        c.handle(Input::MicMuted(false));
        let layout = c.layout;
        let out = press(&mut c, 0);
        assert_eq!(out.effects, vec![Effect::SetMicMuted(true)]);
        assert_eq!(
            out.messages,
            vec![HostMessage::QaState {
                layout,
                index: 0,
                active: true
            }]
        );
        assert!(c.handle(Input::MicMuted(true)).messages.is_empty());
        assert!(
            c.handle(Input::ActionDone {
                layout,
                index: 0,
                ok: true
            })
            .messages
            .is_empty()
        );
    }

    #[test]
    fn presses_do_nothing_while_the_computer_is_locked() {
        let mut c = connected(Config::default());
        let layout = c.layout;
        c.handle(Input::ComputerLocked(true));
        assert!(c.controls_locked());
        let out = press(&mut c, 6);
        assert!(out.effects.is_empty(), "{:?}", out.effects);
        assert_eq!(
            out.messages,
            vec![HostMessage::QaResult {
                layout,
                index: 6,
                ok: false
            }]
        );
        assert!(c.handle(Input::AppOpen).effects.is_empty());
        // Unless the screen's "Lock with the computer" is off.
        c.handle(Input::DeviceSettings(DeviceSettings {
            lock: false,
            ..DeviceSettings::default()
        }));
        assert!(!c.controls_locked());
        assert!(!press(&mut c, 6).effects.is_empty());
        c.handle(Input::DeviceSettings(DeviceSettings::default()));
        c.handle(Input::ComputerLocked(false));
        assert!(!press(&mut c, 6).effects.is_empty());
    }

    #[test]
    fn external_actions_report_their_result_on_the_same_grid_only() {
        let mut c = controller();
        c.handle(Input::DeviceReady);
        let layout = c.layout;
        let out = press(&mut c, 6);
        assert_eq!(
            out.effects,
            vec![Effect::RunAction {
                layout,
                index: 6,
                kind: ActionKind::Open {
                    target: if cfg!(windows) { "Spotify" } else { "Octave" }.into()
                }
            }]
        );
        let out = c.handle(Input::ActionDone {
            layout,
            index: 6,
            ok: false,
        });
        assert_eq!(
            out.messages,
            vec![HostMessage::QaResult {
                layout,
                index: 6,
                ok: false
            }]
        );
        let out = c.handle(Input::ActionDone {
            layout: layout + 7,
            index: 6,
            ok: true,
        });
        assert!(out.messages.is_empty(), "a different grid is on screen now");
    }

    #[test]
    fn focus_builtin_answers_immediately() {
        let mut c = controller();
        c.handle(Input::DeviceReady);
        let layout = c.layout;
        let out = press(&mut c, 3);
        assert!(out.effects.is_empty());
        assert_eq!(
            out.messages,
            vec![
                HostMessage::FocusCommand {
                    action: FocusAction::Toggle
                },
                HostMessage::QaResult {
                    layout,
                    index: 3,
                    ok: true
                }
            ]
        );
    }

    #[test]
    fn play_pause_follows_playback_and_flips_on_press() {
        let mut c = controller();
        let out = c.handle(Input::DeviceReady);
        assert!(
            !out.messages
                .iter()
                .any(|m| matches!(m, HostMessage::QaState { index: 4, .. }))
        );
        let layout = c.layout;
        let out = c.handle(Input::Playing(true));
        assert_eq!(
            out.messages,
            vec![HostMessage::QaState {
                layout,
                index: 4,
                active: true
            }]
        );
        assert!(
            c.handle(Input::Playing(true)).messages.is_empty(),
            "only on change"
        );
        let out = press(&mut c, 4);
        assert_eq!(out.effects, vec![Effect::Media(Action::Toggle)]);
        assert_eq!(
            out.messages,
            vec![HostMessage::QaState {
                layout,
                index: 4,
                active: false
            }]
        );
        assert!(c.handle(Input::Playing(false)).messages.is_empty());
    }

    #[test]
    fn play_pause_layout_shows_pause_while_playing_without_turning_red() {
        let buttons = Config::default().qa_buttons(&[]);
        assert!(buttons[4].toggle);
        assert_eq!(
            buttons[4].icon_active,
            crate::config::icons()["pause"].to_string()
        );
        assert_eq!(buttons[4].active_color, 0);
        assert_eq!(buttons[0].active_color, 0xE5484D, "mic still turns red");
    }

    #[test]
    fn folders_open_go_back_and_go_home() {
        let mut c = controller();
        c.handle(Input::ConfigChanged(with_folder()));
        c.handle(Input::DeviceReady);
        let out = press(&mut c, 8);
        let (_, buttons) = layout_of(&out).unwrap();
        assert_eq!(c.path(), &[8]);
        assert_eq!(
            buttons.iter().map(|b| b.label.as_str()).collect::<Vec<_>>(),
            ["Back", "Build", "Git"]
        );

        let out = press(&mut c, 2); // Git (Back is slot 0)
        assert_eq!(c.path(), &[8, 1]);
        assert_eq!(layout_of(&out).unwrap().1[1].label, "Pull");

        let layout = c.layout;
        let out = press(&mut c, 1);
        assert_eq!(
            out.effects,
            vec![Effect::RunAction {
                layout,
                index: 1,
                kind: ActionKind::Shell {
                    command: "git pull".into()
                }
            }]
        );

        press(&mut c, 0); // Back
        assert_eq!(c.path(), &[8]);
        press(&mut c, 2);
        let out = c.handle(Input::Home);
        assert!(c.path().is_empty());
        assert_eq!(layout_of(&out).unwrap().1.len(), 9);
        assert!(c.handle(Input::Home).messages.is_empty(), "already home");
    }

    #[test]
    fn a_press_on_an_old_grid_only_resyncs() {
        let mut c = controller();
        c.handle(Input::ConfigChanged(with_folder()));
        c.handle(Input::DeviceReady);
        let old = c.layout;
        press(&mut c, 8); // into Dev
        let out = c.handle(Input::Press {
            index: 1,
            layout: old,
        });
        assert!(
            out.effects.is_empty(),
            "must not run Dev's Build for a press on the top grid"
        );
        assert!(layout_of(&out).is_some());
    }

    #[test]
    fn a_deleted_folder_falls_back_to_the_top_grid() {
        let mut c = controller();
        c.handle(Input::ConfigChanged(with_folder()));
        c.handle(Input::DeviceReady);
        press(&mut c, 8);
        let out = c.handle(Input::ConfigChanged(Config::default()));
        assert!(c.path().is_empty());
        assert_eq!(layout_of(&out).unwrap().1.len(), 9);
    }

    #[test]
    fn hotkeys_and_multi_actions_run_as_actions() {
        let mut config = Config::default();
        config.actions[7] = action(
            "Find",
            ActionKind::Hotkey {
                keys: "cmd+f".into(),
                app: String::new(),
            },
        );
        config.actions[8] = action(
            "Day",
            ActionKind::Multi {
                steps: vec![crate::config::Step::Wait { ms: 10 }],
            },
        );
        let mut c = controller();
        c.handle(Input::ConfigChanged(config));
        c.handle(Input::DeviceReady);
        assert!(matches!(
            &press(&mut c, 7).effects[..],
            [Effect::RunAction {
                kind: ActionKind::Hotkey { .. },
                ..
            }]
        ));
        assert!(matches!(
            &press(&mut c, 8).effects[..],
            [Effect::RunAction {
                kind: ActionKind::Multi { .. },
                ..
            }]
        ));
    }

    #[test]
    fn app_icons_are_rendered_once_then_sent_after_every_layout() {
        let mut c = controller();
        let out = c.handle(Input::DeviceReady);
        let ids = render_effects(&out);
        assert_eq!(ids.len(), 3);
        assert!(icon_messages(&out).is_empty());
        assert!(
            render_effects(&c.handle(Input::DeviceReady)).is_empty(),
            "still rendering"
        );
        let out = c.handle(Input::IconRendered {
            id: ids[0],
            jpeg: Some(vec![1, 2, 3]),
        });
        assert_eq!(icon_messages(&out), vec![(6, ids[0])]);
        let out = c.handle(Input::DeviceReady);
        assert_eq!(icon_messages(&out), vec![(6, ids[0])]);
        assert!(
            matches!(out.messages[0], HostMessage::QaLayout { .. }),
            "layout first"
        );
    }

    #[test]
    fn image_icons_render_from_the_images_folder() {
        let mut config = Config::default();
        config.actions[5].icon = "image:cat.png".into();
        let mut c = Controller::new(config, "2026-12-03".into(), 0);
        let out = c.handle(Input::DeviceReady);
        assert!(out
            .effects
            .iter()
            .any(|e| matches!(e, Effect::RenderIcon { source: IconSource::Image(f), .. } if f == "cat.png")));
    }

    #[test]
    fn pictures_that_fail_are_not_retried_until_the_config_changes() {
        let mut c = controller();
        let ids = render_effects(&c.handle(Input::DeviceReady));
        c.handle(Input::IconRendered {
            id: ids[1],
            jpeg: None,
        });
        assert!(!render_effects(&c.handle(Input::DeviceReady)).contains(&ids[1]));
        let mut config = Config::default();
        config.actions[0].label = "Microphone".into();
        assert!(render_effects(&c.handle(Input::ConfigChanged(config))).contains(&ids[1]));
    }

    fn with_live(every_secs: u32) -> Config {
        let mut config = Config::default();
        config.actions[8] = QuickAction {
            live: Some(Live {
                command: "date +%H:%M".into(),
                every_secs,
            }),
            ..action("Time", ActionKind::None)
        };
        config
    }

    fn live_runs(out: &Output) -> usize {
        out.effects
            .iter()
            .filter(|e| matches!(e, Effect::RunLive { .. }))
            .count()
    }

    #[test]
    fn live_values_refresh_on_schedule_and_only_with_a_screen() {
        let mut c = controller();
        c.handle(Input::ConfigChanged(with_live(10)));
        assert_eq!(
            live_runs(&c.handle(Input::DeviceReady)),
            0,
            "no screen settings yet"
        );

        let mut c = connected(with_live(10));
        let out = c.handle(Input::DeviceReady);
        // DeviceReady forgets settings until the device re-reports them.
        assert_eq!(live_runs(&out), 0);
        c.handle(Input::DeviceSettings(
            connected(Config::default()).settings().unwrap(),
        ));
        let out = c.handle(Input::Tick { mono_ms: 1_000 });
        assert_eq!(live_runs(&out), 1);
        let key = live_key("date +%H:%M");
        let layout = c.layout;
        let out = c.handle(Input::LiveValue {
            key,
            text: "09:41\nextra".into(),
        });
        assert_eq!(
            out.messages,
            vec![HostMessage::QaValue {
                layout,
                index: 8,
                text: "09:41".into()
            }]
        );
        assert!(
            c.handle(Input::LiveValue {
                key,
                text: "09:41".into()
            })
            .messages
            .is_empty(),
            "unchanged"
        );
        assert_eq!(live_runs(&c.handle(Input::Tick { mono_ms: 10_999 })), 0);
        assert_eq!(live_runs(&c.handle(Input::Tick { mono_ms: 11_000 })), 1);
        assert_eq!(
            live_runs(&c.handle(Input::Tick { mono_ms: 30_000 })),
            0,
            "previous run still going"
        );
    }

    #[test]
    fn live_values_are_resent_with_the_layout_and_capped() {
        let mut c = connected(with_live(60));
        c.handle(Input::Tick { mono_ms: 0 });
        let key = live_key("date +%H:%M");
        c.handle(Input::LiveValue {
            key,
            text: "a very long value indeed".into(),
        });
        let mut config = with_live(60);
        config.actions[0].label = "Microphone".into();
        let out = c.handle(Input::ConfigChanged(config));
        assert!(out.messages.iter().any(|m| matches!(
            m,
            HostMessage::QaValue { index: 8, text, .. } if text == "a very long " && text.chars().count() == MAX_LIVE_CHARS
        )));
    }

    fn slack_mic() -> Config {
        let mut config = Config::default();
        config.actions[0].mute = Some(Mute::Slack);
        config
    }

    fn probes(out: &Output) -> Vec<String> {
        out.effects
            .iter()
            .filter_map(|e| match e {
                Effect::ProbeMute { process } => Some(process.clone()),
                _ => None,
            })
            .collect()
    }

    fn slack_process() -> String {
        Mute::Slack.app().unwrap().process
    }

    #[test]
    fn app_mute_sends_the_apps_shortcut_not_the_system_mic() {
        let mut c = connected(slack_mic());
        let layout = c.layout;
        let out = press(&mut c, 0);
        assert!(matches!(
            &out.effects[..],
            [Effect::AppMute { index: 0, mute, .. }] if Some(mute) == Mute::Slack.app().as_ref()
        ));
        // Unknown state: the press flashes a result like a normal button.
        let out = c.handle(Input::ActionDone {
            layout,
            index: 0,
            ok: true,
        });
        assert_eq!(
            out.messages,
            vec![HostMessage::QaResult {
                layout,
                index: 0,
                ok: true
            }]
        );
    }

    #[test]
    fn app_mute_state_is_read_from_the_app_and_shown() {
        let mut c = connected(slack_mic());
        assert_eq!(
            probes(&c.handle(Input::Tick { mono_ms: 1_000 })),
            [slack_process()]
        );
        assert!(
            probes(&c.handle(Input::Tick { mono_ms: 1_500 })).is_empty(),
            "still reading"
        );
        let layout = c.layout;
        let out = c.handle(Input::AppMuted {
            process: slack_process(),
            muted: Some(true),
        });
        assert_eq!(
            out.messages,
            vec![HostMessage::QaState {
                layout,
                index: 0,
                active: true
            }]
        );
        assert!(probes(&c.handle(Input::Tick { mono_ms: 1_900 })).is_empty());
        assert_eq!(
            probes(&c.handle(Input::Tick { mono_ms: 2_000 })),
            [slack_process()]
        );

        // Known state: a press flips it at once and doesn't flash a result.
        let out = press(&mut c, 0);
        assert!(out.messages.contains(&HostMessage::QaState {
            layout,
            index: 0,
            active: false
        }));
        assert!(
            c.handle(Input::ActionDone {
                layout,
                index: 0,
                ok: true
            })
            .messages
            .is_empty()
        );

        // A brief gap in reading keeps the state; a long one shows not muted.
        c.handle(Input::Tick { mono_ms: 10_000 });
        c.handle(Input::AppMuted {
            process: slack_process(),
            muted: Some(true),
        });
        c.handle(Input::Tick { mono_ms: 12_000 });
        let gap = c.handle(Input::AppMuted {
            process: slack_process(),
            muted: None,
        });
        assert!(gap.messages.is_empty(), "brief gap keeps the state");
        c.handle(Input::Tick { mono_ms: 15_000 });
        let out = c.handle(Input::AppMuted {
            process: slack_process(),
            muted: None,
        });
        assert_eq!(
            out.messages,
            vec![HostMessage::QaState {
                layout,
                index: 0,
                active: false
            }]
        );
    }

    #[test]
    fn system_mic_is_unchanged_and_not_probed() {
        let mut c = connected(Config::default());
        assert!(probes(&c.handle(Input::Tick { mono_ms: 5_000 })).is_empty());
        c.handle(Input::MicMuted(false));
        assert_eq!(press(&mut c, 0).effects, vec![Effect::SetMicMuted(true)]);
    }

    #[test]
    fn hooks_run_on_start_pause_resume_and_done() {
        use FocusEventKind::*;
        let mut config = Config::default();
        config.focus.on_start_shortcut = "Work mode".into();
        config.focus.on_end_shortcut = "Relax".into();
        let mut c = Controller::new(config, "2026-12-03".into(), 0);
        let run = |c: &mut Controller, event| -> Vec<String> {
            c.handle(Input::Focus { event, next_min: 5 })
                .effects
                .into_iter()
                .filter_map(|e| match e {
                    Effect::Shortcut(name) => Some(name),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(run(&mut c, FocusStart), ["Work mode"]);
        assert_eq!(run(&mut c, Paused), ["Relax"]);
        assert!(run(&mut c, Stopped).is_empty(), "never twice in a row");
        assert_eq!(run(&mut c, Resumed), ["Work mode"]);
        assert_eq!(run(&mut c, FocusEnd), ["Relax"]);
        assert!(run(&mut c, BreakStart).is_empty());
    }

    #[test]
    fn focus_end_counts_and_notifies() {
        let mut c = controller();
        let out = c.handle(Input::Focus {
            event: FocusEventKind::FocusEnd,
            next_min: 5,
        });
        assert_eq!(out.messages, vec![HostMessage::FocusStats { today: 1 }]);
        assert!(
            out.effects
                .iter()
                .any(|e| matches!(e, Effect::Notify { title, .. } if title == "Focus done"))
        );
    }

    #[test]
    fn session_count_resets_on_a_new_day() {
        let mut c = Controller::new(Config::default(), "2026-12-03".into(), 3);
        assert!(
            c.handle(Input::Today("2026-12-03".into()))
                .messages
                .is_empty()
        );
        let out = c.handle(Input::Today("2026-12-04".into()));
        assert_eq!(out.messages, vec![HostMessage::FocusStats { today: 0 }]);
    }

    #[test]
    fn settings_are_cached_and_forwarded() {
        let mut c = connected(Config::default());
        assert!(c.settings().is_some());
        let patch = SettingsPatch {
            flip: Some(true),
            ..Default::default()
        };
        assert_eq!(
            c.handle(Input::SetSettings(patch)).messages,
            vec![HostMessage::SettingsSet(patch)]
        );
        c.handle(Input::DeviceLost);
        assert_eq!(c.settings(), None);
    }

    #[test]
    fn app_open_opens_the_config_app() {
        assert_eq!(
            controller().handle(Input::AppOpen).effects,
            vec![Effect::OpenConfigApp]
        );
    }
}
