//! Quick actions, focus timer and device settings: what to tell the device and
//! which side effects to run. Pure, like `session`; effects are executed by
//! `effects::run` and their outcomes come back as inputs.

use std::collections::{HashMap, HashSet};

use base64::Engine;

use crate::config::{ActionKind, Builtin, Config};
use crate::protocol::{
    Action, DeviceSettings, FocusAction, FocusEventKind, HostMessage, SettingsPatch,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Run a quick action; report back with `Input::ActionDone`.
    RunAction {
        index: u8,
        kind: ActionKind,
    },
    SetMicMuted(bool),
    Media(Action),
    /// Run a Shortcut by name (focus start/end hooks).
    Shortcut(String),
    /// Render the app icon for `target` on `color`; answer with `Input::IconRendered`.
    RenderIcon {
        id: u32,
        target: String,
        color: u32,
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
    Press(u8),
    /// Outcome of a `RunAction`.
    ActionDone {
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
    /// Outcome of `Effect::RenderIcon`: the JPEG, or `None` if it isn't an app.
    IconRendered {
        id: u32,
        jpeg: Option<Vec<u8>>,
    },
}

#[derive(Default)]
pub struct Output {
    pub messages: Vec<HostMessage>,
    pub effects: Vec<Effect>,
}

pub struct Controller {
    config: Config,
    mic_muted: Option<bool>,
    playing: Option<bool>,
    /// A focus session is running as far as the start/end Shortcuts know.
    in_focus: bool,
    settings: Option<DeviceSettings>,
    today: String,
    sessions_today: u32,
    icons: HashMap<u32, Vec<u8>>,
    rendering: HashSet<u32>,
    not_apps: HashSet<u32>,
}

impl Controller {
    pub fn new(config: Config, today: String, sessions_today: u32) -> Self {
        Self {
            config,
            mic_muted: None,
            playing: None,
            in_focus: false,
            settings: None,
            today,
            sessions_today,
            icons: HashMap::new(),
            rendering: HashSet::new(),
            not_apps: HashSet::new(),
        }
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn settings(&self) -> Option<DeviceSettings> {
        self.settings
    }

    pub fn sessions_today(&self) -> u32 {
        self.sessions_today
    }

    pub fn handle(&mut self, input: Input) -> Output {
        let mut out = Output::default();
        match input {
            Input::DeviceReady => {
                // Settings come back from the device after `ready`; until then unknown.
                self.settings = None;
                self.push_layout(&mut out);
                out.messages
                    .push(HostMessage::FocusConfig(self.config.focus_settings()));
                out.messages.push(HostMessage::FocusStats {
                    today: self.sessions_today,
                });
            }
            Input::DeviceLost => self.settings = None,
            Input::Press(index) => self.press(index, &mut out),
            Input::ActionDone { index, ok } => {
                if !self.is_toggle(index) {
                    out.messages.push(HostMessage::QaResult { index, ok });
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
            Input::AppOpen => out.effects.push(Effect::OpenConfigApp),
            Input::ConfigChanged(config) => {
                let layout_changed = config.actions != self.config.actions;
                let focus_changed = config.focus != self.config.focus;
                self.config = config;
                if layout_changed {
                    self.push_layout(&mut out);
                }
                if focus_changed {
                    out.messages
                        .push(HostMessage::FocusConfig(self.config.focus_settings()));
                }
            }
            Input::SetSettings(patch) => out.messages.push(HostMessage::SettingsSet(patch)),
            Input::IconRendered { id, jpeg } => self.icon_rendered(id, jpeg, &mut out),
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

    fn is_toggle(&self, index: u8) -> bool {
        matches!(
            self.config.actions.get(usize::from(index)).map(|a| &a.kind),
            Some(ActionKind::Builtin { builtin }) if builtin.is_toggle()
        )
    }

    /// The layout, the mic state, then each app icon (cached ones now, others
    /// once rendered).
    fn push_layout(&mut self, out: &mut Output) {
        out.messages.push(HostMessage::QaLayout {
            buttons: self.config.qa_buttons(),
        });
        self.push_toggle_states(out);
        for (index, id, target, color) in self.config.app_icons() {
            if let Some(jpeg) = self.icons.get(&id) {
                out.messages.push(icon_message(index, id, jpeg));
            } else if !self.not_apps.contains(&id) && self.rendering.insert(id) {
                out.effects.push(Effect::RenderIcon { id, target, color });
            }
        }
    }

    fn icon_rendered(&mut self, id: u32, jpeg: Option<Vec<u8>>, out: &mut Output) {
        self.rendering.remove(&id);
        let Some(jpeg) = jpeg else {
            self.not_apps.insert(id);
            return;
        };
        for (index, button_id, _, _) in self.config.app_icons() {
            if button_id == id {
                out.messages.push(icon_message(index, id, &jpeg));
            }
        }
        self.icons.insert(id, jpeg);
    }

    /// `qa.state` for every toggle whose state is known.
    fn push_toggle_states(&self, out: &mut Output) {
        for (index, action) in self.config.actions.iter().enumerate() {
            let active = match action.kind {
                ActionKind::Builtin {
                    builtin: Builtin::MicMute,
                } => self.mic_muted,
                ActionKind::Builtin {
                    builtin: Builtin::PlayPause,
                } => self.playing,
                _ => None,
            };
            if let Some(active) = active {
                out.messages.push(HostMessage::QaState {
                    index: index as u8,
                    active,
                });
            }
        }
    }

    fn press(&mut self, index: u8, out: &mut Output) {
        let Some(action) = self.config.actions.get(usize::from(index)) else {
            // Stale layout on the device: resend it.
            self.push_layout(out);
            return;
        };
        let ok = |out: &mut Output| out.messages.push(HostMessage::QaResult { index, ok: true });
        match &action.kind {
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
                        index,
                        kind: action.kind.clone(),
                    });
                }
            },
            kind => out.effects.push(Effect::RunAction {
                index,
                kind: kind.clone(),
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
    use crate::config::{Color, QuickAction};

    fn controller() -> Controller {
        Controller::new(Config::default(), "2026-12-03".into(), 0)
    }

    fn shell_action() -> QuickAction {
        QuickAction {
            label: "Deploy".into(),
            icon: "rocket_launch".into(),
            color: Color::Orange,
            kind: ActionKind::Shell {
                command: "make deploy".into(),
            },
        }
    }

    #[test]
    fn ready_sends_layout_focus_config_and_stats() {
        let mut c = controller();
        let out = c.handle(Input::DeviceReady);
        assert!(
            matches!(&out.messages[0], HostMessage::QaLayout { buttons } if buttons.len() == 9)
        );
        assert!(matches!(out.messages[1], HostMessage::FocusConfig(_)));
        assert_eq!(out.messages[2], HostMessage::FocusStats { today: 0 });
    }

    #[test]
    fn ready_includes_known_mic_state() {
        let mut c = controller();
        c.handle(Input::MicMuted(true));
        let out = c.handle(Input::DeviceReady);
        assert!(out.messages.contains(&HostMessage::QaState {
            index: 0,
            active: true
        }));
    }

    #[test]
    fn mic_press_toggles_optimistically() {
        let mut c = controller();
        c.handle(Input::MicMuted(false));
        let out = c.handle(Input::Press(0));
        assert_eq!(out.effects, vec![Effect::SetMicMuted(true)]);
        assert_eq!(
            out.messages,
            vec![HostMessage::QaState {
                index: 0,
                active: true
            }]
        );
        // Poller agrees: nothing more to send.
        assert!(c.handle(Input::MicMuted(true)).messages.is_empty());
        // Mic toggles never flash a result.
        assert!(
            c.handle(Input::ActionDone { index: 0, ok: true })
                .messages
                .is_empty()
        );
    }

    #[test]
    fn external_actions_report_their_result() {
        let mut c = controller();
        let out = c.handle(Input::Press(6));
        assert_eq!(
            out.effects,
            vec![Effect::RunAction {
                index: 6,
                kind: ActionKind::Open {
                    target: "Octave".into()
                }
            }]
        );
        assert!(out.messages.is_empty());
        let out = c.handle(Input::ActionDone {
            index: 6,
            ok: false,
        });
        assert_eq!(
            out.messages,
            vec![HostMessage::QaResult {
                index: 6,
                ok: false
            }]
        );
    }

    #[test]
    fn focus_builtin_answers_immediately() {
        let mut c = controller();
        let out = c.handle(Input::Press(3));
        assert!(out.effects.is_empty());
        assert_eq!(
            out.messages,
            vec![
                HostMessage::FocusCommand {
                    action: FocusAction::Toggle
                },
                HostMessage::QaResult { index: 3, ok: true }
            ]
        );
    }

    #[test]
    fn play_pause_follows_playback_and_flips_on_press() {
        let mut c = controller();
        // Unknown until the Now Playing session reports.
        let out = c.handle(Input::DeviceReady);
        assert!(
            !out.messages
                .iter()
                .any(|m| matches!(m, HostMessage::QaState { index: 4, .. }))
        );

        let out = c.handle(Input::Playing(true));
        assert_eq!(
            out.messages,
            vec![HostMessage::QaState {
                index: 4,
                active: true
            }]
        );
        assert!(
            c.handle(Input::Playing(true)).messages.is_empty(),
            "only on change"
        );

        let out = c.handle(Input::Press(4));
        assert_eq!(out.effects, vec![Effect::Media(Action::Toggle)]);
        assert_eq!(
            out.messages,
            vec![HostMessage::QaState {
                index: 4,
                active: false
            }]
        );
        // A toggle never flashes a result.
        assert!(
            c.handle(Input::ActionDone { index: 4, ok: true })
                .messages
                .is_empty()
        );
        // Now Playing confirms the pause: nothing more to send.
        assert!(c.handle(Input::Playing(false)).messages.is_empty());

        let out = c.handle(Input::DeviceReady);
        assert!(out.messages.contains(&HostMessage::QaState {
            index: 4,
            active: false
        }));
    }

    #[test]
    fn play_pause_layout_shows_pause_while_playing_without_turning_red() {
        let buttons = Config::default().qa_buttons();
        assert!(buttons[4].toggle);
        assert_eq!(
            buttons[4].icon_active,
            crate::config::icons()["pause"].to_string()
        );
        assert_eq!(buttons[4].active_color, 0);
        assert_eq!(buttons[0].active_color, 0xE5484D, "mic still turns red");
    }

    #[test]
    fn press_beyond_layout_resends_it() {
        let mut c = controller();
        let out = c.handle(Input::Press(42));
        assert!(matches!(out.messages[0], HostMessage::QaLayout { .. }));
        assert!(
            out.effects
                .iter()
                .all(|e| matches!(e, Effect::RenderIcon { .. }))
        );
    }

    #[test]
    fn config_change_sends_only_what_changed() {
        let mut c = controller();
        let mut config = Config::default();
        config.actions[8] = shell_action();
        let out = c.handle(Input::ConfigChanged(config.clone()));
        assert_eq!(out.messages.len(), 1);
        assert!(matches!(out.messages[0], HostMessage::QaLayout { .. }));

        config.focus.focus_minutes = 50;
        let out = c.handle(Input::ConfigChanged(config.clone()));
        assert!(matches!(&out.messages[..], [HostMessage::FocusConfig(f)] if f.focus_min == 50));

        assert!(c.handle(Input::ConfigChanged(config)).messages.is_empty());
    }

    #[test]
    fn focus_end_counts_and_notifies() {
        let mut c = controller();
        let start = c.handle(Input::Focus {
            event: FocusEventKind::FocusStart,
            next_min: 0,
        });
        assert!(start.effects.is_empty() && start.messages.is_empty());

        let out = c.handle(Input::Focus {
            event: FocusEventKind::FocusEnd,
            next_min: 5,
        });
        assert_eq!(out.messages, vec![HostMessage::FocusStats { today: 1 }]);
        assert_eq!(
            out.effects,
            vec![
                Effect::SaveStats {
                    date: "2026-12-03".into(),
                    count: 1
                },
                Effect::Notify {
                    title: "Focus done".into(),
                    body: "Take a 5 min break.".into()
                },
            ]
        );
        let out = c.handle(Input::Focus {
            event: FocusEventKind::BreakEnd,
            next_min: 25,
        });
        assert!(
            matches!(&out.effects[..], [Effect::Notify { title, .. }] if title == "Break over")
        );
    }

    fn with_hooks() -> Controller {
        let mut config = Config::default();
        config.focus.on_start_shortcut = "Work mode".into();
        config.focus.on_end_shortcut = "Relax".into();
        Controller::new(config, "2026-12-03".into(), 0)
    }

    fn shortcuts(out: &Output) -> Vec<String> {
        out.effects
            .iter()
            .filter_map(|e| match e {
                Effect::Shortcut(name) => Some(name.clone()),
                _ => None,
            })
            .collect()
    }

    fn focus_event(c: &mut Controller, event: FocusEventKind) -> Output {
        c.handle(Input::Focus { event, next_min: 5 })
    }

    #[test]
    fn hooks_run_on_start_pause_resume_and_done() {
        use FocusEventKind::*;
        let mut c = with_hooks();
        assert_eq!(
            shortcuts(&focus_event(&mut c, FocusStart)),
            vec!["Work mode"]
        );
        assert_eq!(shortcuts(&focus_event(&mut c, Paused)), vec!["Relax"]);
        assert_eq!(shortcuts(&focus_event(&mut c, Resumed)), vec!["Work mode"]);
        assert_eq!(shortcuts(&focus_event(&mut c, FocusEnd)), vec!["Relax"]);
        assert!(shortcuts(&focus_event(&mut c, BreakStart)).is_empty());
        assert!(shortcuts(&focus_event(&mut c, BreakEnd)).is_empty());
        assert_eq!(
            shortcuts(&focus_event(&mut c, FocusStart)),
            vec!["Work mode"]
        );
        assert_eq!(shortcuts(&focus_event(&mut c, Stopped)), vec!["Relax"]);
    }

    #[test]
    fn hooks_never_run_twice_in_a_row() {
        use FocusEventKind::*;
        let mut c = with_hooks();
        assert!(
            shortcuts(&focus_event(&mut c, Stopped)).is_empty(),
            "nothing was running"
        );
        focus_event(&mut c, FocusStart);
        assert!(shortcuts(&focus_event(&mut c, FocusStart)).is_empty());
        focus_event(&mut c, Paused);
        assert!(
            shortcuts(&focus_event(&mut c, Stopped)).is_empty(),
            "already ended at pause"
        );
    }

    #[test]
    fn no_hooks_configured_means_no_shortcuts() {
        let mut c = controller();
        assert!(shortcuts(&focus_event(&mut c, FocusEventKind::FocusStart)).is_empty());
        assert!(shortcuts(&focus_event(&mut c, FocusEventKind::FocusEnd)).is_empty());
    }

    #[test]
    fn stopping_or_skipping_does_nothing_on_the_mac() {
        let mut c = controller();
        for event in [FocusEventKind::Stopped, FocusEventKind::BreakStart] {
            let out = c.handle(Input::Focus { event, next_min: 0 });
            assert!(out.effects.is_empty() && out.messages.is_empty());
        }
        assert_eq!(c.sessions_today(), 0);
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
        assert_eq!(c.sessions_today(), 0);
    }

    #[test]
    fn settings_are_cached_and_forwarded() {
        let mut c = controller();
        let s = DeviceSettings {
            flip: true,
            nav_tabs: true,
            nav_dots: false,
            nav_hold: true,
            off_idle: true,
            off_sleep: false,
            off_offline: true,
        };
        c.handle(Input::DeviceSettings(s));
        assert_eq!(c.settings(), Some(s));
        let patch = SettingsPatch {
            flip: Some(false),
            ..Default::default()
        };
        assert_eq!(
            c.handle(Input::SetSettings(patch)).messages,
            vec![HostMessage::SettingsSet(patch)]
        );
        c.handle(Input::DeviceReady);
        assert_eq!(c.settings(), None);
        c.handle(Input::DeviceSettings(s));
        c.handle(Input::DeviceLost);
        assert_eq!(c.settings(), None);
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

    #[test]
    fn app_icons_are_rendered_once_then_sent_after_every_layout() {
        let mut c = controller();
        let apps = Config::default().app_icons();
        let out = c.handle(Input::DeviceReady);
        assert_eq!(
            render_effects(&out),
            apps.iter().map(|a| a.1).collect::<Vec<_>>()
        );
        assert!(icon_messages(&out).is_empty());
        // Asking again while rendering doesn't render twice.
        assert!(render_effects(&c.handle(Input::DeviceReady)).is_empty());

        let out = c.handle(Input::IconRendered {
            id: apps[0].1,
            jpeg: Some(vec![1, 2, 3]),
        });
        assert_eq!(icon_messages(&out), vec![(apps[0].0, apps[0].1)]);
        assert!(
            matches!(&out.messages[0], HostMessage::QaIcon { d, .. } if d == "AQID"),
            "base64 JPEG"
        );

        // Later layouts include the cached icon straight away.
        let out = c.handle(Input::DeviceReady);
        assert_eq!(icon_messages(&out), vec![(apps[0].0, apps[0].1)]);
        assert!(
            matches!(out.messages[0], HostMessage::QaLayout { .. }),
            "layout first"
        );
    }

    #[test]
    fn targets_that_are_not_apps_are_not_retried() {
        let mut c = controller();
        let apps = Config::default().app_icons();
        c.handle(Input::DeviceReady);
        c.handle(Input::IconRendered {
            id: apps[1].1,
            jpeg: None,
        });
        let out = c.handle(Input::DeviceReady);
        assert!(!render_effects(&out).contains(&apps[1].1));
        assert!(!icon_messages(&out).iter().any(|(_, id)| *id == apps[1].1));
    }

    #[test]
    fn app_open_opens_the_config_app() {
        assert_eq!(
            controller().handle(Input::AppOpen).effects,
            vec![Effect::OpenConfigApp]
        );
    }
}
