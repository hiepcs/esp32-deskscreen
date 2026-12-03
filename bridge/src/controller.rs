//! Quick actions, focus timer and device settings: what to tell the device and
//! which side effects to run. Pure, like `session`; effects are executed by
//! `effects::run` and their outcomes come back as inputs.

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
    Shortcut(String),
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
    /// The Mac's local date changed (or was read for the first time).
    Today(String),
}

#[derive(Default)]
pub struct Output {
    pub messages: Vec<HostMessage>,
    pub effects: Vec<Effect>,
}

pub struct Controller {
    config: Config,
    mic_muted: Option<bool>,
    settings: Option<DeviceSettings>,
    dnd_on: bool,
    today: String,
    sessions_today: u32,
}

impl Controller {
    pub fn new(config: Config, today: String, sessions_today: u32) -> Self {
        Self {
            config,
            mic_muted: None,
            settings: None,
            dnd_on: false,
            today,
            sessions_today,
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
                    self.push_mic_state(&mut out);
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

    fn push_layout(&self, out: &mut Output) {
        out.messages.push(HostMessage::QaLayout {
            buttons: self.config.qa_buttons(),
        });
        self.push_mic_state(out);
    }

    fn push_mic_state(&self, out: &mut Output) {
        let Some(muted) = self.mic_muted else { return };
        for (index, action) in self.config.actions.iter().enumerate() {
            if action.kind
                == (ActionKind::Builtin {
                    builtin: Builtin::MicMute,
                })
            {
                out.messages.push(HostMessage::QaState {
                    index: index as u8,
                    active: muted,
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
                    self.push_mic_state(out);
                }
                Builtin::FocusToggle => {
                    out.messages.push(HostMessage::FocusCommand {
                        action: FocusAction::Toggle,
                    });
                    ok(out);
                }
                Builtin::PlayPause => {
                    out.effects.push(Effect::Media(Action::Toggle));
                    ok(out);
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
        let focus = &self.config.focus;
        match event {
            FocusEventKind::FocusStart => {
                if !self.dnd_on && !focus.dnd_on_shortcut.is_empty() {
                    out.effects
                        .push(Effect::Shortcut(focus.dnd_on_shortcut.clone()));
                }
                self.dnd_on = true;
            }
            FocusEventKind::FocusEnd => {
                self.dnd_off(out);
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
            FocusEventKind::BreakStart => {}
            FocusEventKind::BreakEnd => out.effects.push(Effect::Notify {
                title: "Break over".into(),
                body: "Back to focus.".into(),
            }),
            FocusEventKind::Stopped => self.dnd_off(out),
        }
    }

    fn dnd_off(&mut self, out: &mut Output) {
        let shortcut = &self.config.focus.dnd_off_shortcut;
        if self.dnd_on && !shortcut.is_empty() {
            out.effects.push(Effect::Shortcut(shortcut.clone()));
        }
        self.dnd_on = false;
    }

    fn save_stats(&self) -> Effect {
        Effect::SaveStats {
            date: self.today.clone(),
            count: self.sessions_today,
        }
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
    fn media_and_focus_builtins_answer_immediately() {
        let mut c = controller();
        let out = c.handle(Input::Press(5));
        assert_eq!(out.effects, vec![Effect::Media(Action::Toggle)]);
        assert_eq!(
            out.messages,
            vec![HostMessage::QaResult { index: 5, ok: true }]
        );
        let out = c.handle(Input::Press(4));
        assert!(out.effects.is_empty());
        assert_eq!(
            out.messages,
            vec![
                HostMessage::FocusCommand {
                    action: FocusAction::Toggle
                },
                HostMessage::QaResult { index: 4, ok: true }
            ]
        );
    }

    #[test]
    fn press_beyond_layout_resends_it() {
        let mut c = controller();
        let out = c.handle(Input::Press(42));
        assert!(matches!(out.messages[0], HostMessage::QaLayout { .. }));
        assert!(out.effects.is_empty());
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
    fn focus_cycle_toggles_dnd_counts_and_notifies() {
        let mut c = controller();
        let out = c.handle(Input::Focus {
            event: FocusEventKind::FocusStart,
            next_min: 0,
        });
        assert_eq!(
            out.effects,
            vec![Effect::Shortcut("deskscreen focus on".into())]
        );

        let out = c.handle(Input::Focus {
            event: FocusEventKind::FocusEnd,
            next_min: 5,
        });
        assert_eq!(out.messages, vec![HostMessage::FocusStats { today: 1 }]);
        assert_eq!(
            out.effects,
            vec![
                Effect::Shortcut("deskscreen focus off".into()),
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

        assert!(
            c.handle(Input::Focus {
                event: FocusEventKind::BreakStart,
                next_min: 25
            })
            .effects
            .is_empty()
        );
        let out = c.handle(Input::Focus {
            event: FocusEventKind::BreakEnd,
            next_min: 25,
        });
        assert!(
            matches!(&out.effects[..], [Effect::Notify { title, .. }] if title == "Break over")
        );
    }

    #[test]
    fn stopping_turns_dnd_off_only_if_it_was_on() {
        let mut c = controller();
        assert!(
            c.handle(Input::Focus {
                event: FocusEventKind::Stopped,
                next_min: 0
            })
            .effects
            .is_empty()
        );
        c.handle(Input::Focus {
            event: FocusEventKind::FocusStart,
            next_min: 0,
        });
        let out = c.handle(Input::Focus {
            event: FocusEventKind::Stopped,
            next_min: 0,
        });
        assert_eq!(
            out.effects,
            vec![Effect::Shortcut("deskscreen focus off".into())]
        );
    }

    #[test]
    fn empty_dnd_shortcuts_are_skipped() {
        let mut config = Config::default();
        config.focus.dnd_on_shortcut.clear();
        config.focus.dnd_off_shortcut.clear();
        let mut c = Controller::new(config, "2026-12-03".into(), 0);
        assert!(
            c.handle(Input::Focus {
                event: FocusEventKind::FocusStart,
                next_min: 0
            })
            .effects
            .is_empty()
        );
        let out = c.handle(Input::Focus {
            event: FocusEventKind::FocusEnd,
            next_min: 5,
        });
        assert!(!out.effects.iter().any(|e| matches!(e, Effect::Shortcut(_))));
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

    #[test]
    fn app_open_opens_the_config_app() {
        assert_eq!(
            controller().handle(Input::AppOpen).effects,
            vec![Effect::OpenConfigApp]
        );
    }
}
