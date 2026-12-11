//! The engine: talks to the screen, runs Now Playing, buttons and the focus
//! timer. Runs on its own thread; the window and tray talk to it through
//! `Engine`.

use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::config::Config;
use crate::control::{self, Request};
use crate::controller::{self, Controller, Effect};
use crate::effects;
use crate::now_playing::StreamLine;
use crate::outbox::{AckKey, Notice, Outbox};
use crate::platform as os;
use crate::protocol::{
    Action, DeviceEvent, DeviceMessage, DeviceSettings, HostMessage, PlaybackState, SettingsPatch,
    decode_device, encode_host,
};
use crate::serial::{self, LineReader, ReadOutcome};
use crate::session::{Clock, Environment, Input, Session};
use crate::volume::VolumeReading;
use crate::{appicon, artwork, flash, log, saver};

use serialport::SerialPort;

const TICK: Duration = Duration::from_millis(250);
const RECONNECT_EVERY: Duration = Duration::from_secs(2);
const POLL_EVERY: Duration = Duration::from_secs(1);
const CONFIG_CHECK_EVERY: Duration = Duration::from_secs(2);
const DATE_CHECK_EVERY: Duration = Duration::from_secs(60);

/// What the window can ask the engine to do.
pub enum UiRequest {
    /// Validate, save and apply a new configuration.
    SetConfig(Config, Sender<Result<(), String>>),
    /// Change settings stored on the screen.
    SetSettings(SettingsPatch),
    /// Write the bundled firmware to the screen.
    UpdateScreen,
}

/// What the window shows; refreshed by the engine a few times a second.
#[derive(Debug, Clone, Default)]
pub struct Status {
    pub connected: bool,
    pub port: Option<String>,
    pub firmware: Option<String>,
    pub config: Config,
    pub config_error: Option<String>,
    pub config_path: PathBuf,
    pub log_path: PathBuf,
    pub settings: Option<DeviceSettings>,
    pub sessions_today: u32,
    /// The last (or current) screen update.
    pub flash: Option<flash::Progress>,
}

/// A running engine.
#[derive(Clone)]
pub struct Engine {
    events: Sender<Event>,
    status: Arc<Mutex<Status>>,
}

impl Engine {
    pub fn status(&self) -> Status {
        self.status
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub fn set_config(&self, config: Config) -> Result<(), String> {
        let (reply, answer) = mpsc::channel();
        self.events
            .send(Event::Ui(UiRequest::SetConfig(config, reply)))
            .map_err(|_| "the engine stopped".to_string())?;
        answer
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| "the engine didn't answer".to_string())?
    }

    pub fn set_settings(&self, patch: SettingsPatch) {
        let _ = self.events.send(Event::Ui(UiRequest::SetSettings(patch)));
    }

    /// Starts writing the bundled firmware to the screen (progress in `status().flash`).
    pub fn update_screen(&self) {
        let _ = self.events.send(Event::Ui(UiRequest::UpdateScreen));
    }
}

enum Event {
    Input(Input),
    Control(controller::Input),
    Device {
        generation: u64,
        event: DeviceEvent,
    },
    SerialLost {
        generation: u64,
    },
    Ui(UiRequest),
    /// A screensaver photo, prepared off the loop (`None`: couldn't read it).
    Photo(Option<Vec<u8>>),
    /// The screen update finished (the port is free again).
    FlashDone,
}

struct MacEnvironment {
    app_names: os::AppNames,
}

impl Environment for MacEnvironment {
    fn prepare_art(&mut self, source: &[u8]) -> Option<Vec<u8>> {
        let jpeg = artwork::prepare(source);
        if jpeg.is_none() {
            log!("artwork could not be decoded ({} bytes)", source.len());
        }
        jpeg
    }

    fn app_name(&mut self, bundle_id: &str) -> String {
        self.app_names.name(bundle_id)
    }
}

/// Where the engine keeps its files.
struct Paths {
    support_dir: PathBuf,
    log_file: PathBuf,
}

/// Starts the engine on its own threads.
/// Set by the screen's "Open Deskscreen" button; the window polls it.
static SHOW_WINDOW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn request_window() {
    SHOW_WINDOW.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// Whether the screen asked to open the window since the last call.
pub fn take_window_request() -> bool {
    SHOW_WINDOW.swap(false, std::sync::atomic::Ordering::SeqCst)
}

pub fn start(explicit_port: Option<String>) -> Engine {
    log!("deskscreen {} starting", env!("CARGO_PKG_VERSION"));
    let paths = Paths {
        support_dir: os::support_dir(),
        log_file: os::log_file(),
    };
    let (events, inbox) = mpsc::channel::<Event>();
    let sink = events.clone();
    if let Err(error) = os::start_now_playing(move |line| {
        let input = match line {
            StreamLine::Playing(snapshot) => Input::NowPlaying(Some(snapshot)),
            StreamLine::Nothing => Input::NowPlaying(None),
            StreamLine::Ignored => return true,
        };
        sink.send(Event::Input(input)).is_ok()
    }) {
        log!("{error}");
    }
    spawn_system_poller(events.clone());
    let commands = spawn_command_worker(events.clone());
    let status = Arc::new(Mutex::new(Status::default()));
    let engine = Engine {
        events: events.clone(),
        status: status.clone(),
    };
    thread::spawn(move || event_loop(explicit_port, &paths, &events, &inbox, &commands, &status));
    engine
}

fn spawn_system_poller(events: Sender<Event>) {
    thread::spawn(move || {
        let mut last_date_check: Option<Instant> = None;
        loop {
            let asleep = os::display_asleep();
            if events
                .send(Event::Input(Input::DisplayAsleep(asleep)))
                .is_err()
            {
                return;
            }
            let _ = events.send(Event::Input(Input::Locked(os::session_locked())));
            let (reading, input_level) = os::volume().unwrap_or((
                VolumeReading {
                    level: None,
                    muted: false,
                },
                None,
            ));
            let _ = events.send(Event::Input(Input::Volume(reading)));
            if let Some(level) = input_level {
                let _ = events.send(Event::Control(controller::Input::MicMuted(level == 0)));
            }
            if last_date_check.is_none_or(|at| at.elapsed() >= DATE_CHECK_EVERY) {
                last_date_check = Some(Instant::now());
                let _ = events.send(Event::Control(controller::Input::Today(
                    effects::local_date(),
                )));
            }
            thread::sleep(POLL_EVERY);
        }
    });
}

fn spawn_command_worker(events: Sender<Event>) -> Sender<Action> {
    let (sender, receiver) = mpsc::channel::<Action>();
    thread::spawn(move || {
        for action in receiver {
            match action {
                Action::VolUp | Action::VolDown => {
                    if let Some(reading) = os::volume_step(action == Action::VolUp) {
                        let _ = events.send(Event::Input(Input::Volume(reading)));
                    }
                }
                _ => {
                    os::media_command(action);
                }
            }
        }
    });
    sender
}

/// Runs controller effects off the main loop; outcomes come back as events.
fn run_effects(
    effects: Vec<Effect>,
    paths: &Paths,
    events: &Sender<Event>,
    commands: &Sender<Action>,
) {
    for effect in effects {
        match effect {
            Effect::Media(action) => {
                let _ = commands.send(action);
            }
            Effect::SaveStats { date, count } => effects::save_stats(
                &paths.support_dir.join("stats.json"),
                &effects::Stats {
                    date,
                    focus_sessions: count,
                },
            ),
            effect => {
                let events = events.clone();
                let images = paths.support_dir.join("images");
                thread::spawn(move || match effect {
                    Effect::RunAction {
                        layout,
                        index,
                        kind,
                    } => {
                        let ok = effects::run_action(&kind);
                        let _ = events.send(Event::Control(controller::Input::ActionDone {
                            layout,
                            index,
                            ok,
                        }));
                    }
                    Effect::SetMicMuted(muted) => {
                        if !os::set_mic_muted(muted) {
                            log!("could not change the microphone level");
                        }
                    }
                    Effect::Notify { title, body } => os::notify(&title, &body),
                    Effect::OpenConfigApp => request_window(),
                    Effect::Shortcut(name) => {
                        if os::run_shortcut(&name) {
                            log!("ran shortcut \"{name}\"");
                        }
                    }
                    Effect::RenderIcon { id, source, color } => {
                        let jpeg = effects::load_icon(&source, &images)
                            .map(|icon| appicon::compose(&icon, color));
                        if jpeg.is_none() {
                            log!("no picture for {source:?}");
                        }
                        let _ = events
                            .send(Event::Control(controller::Input::IconRendered { id, jpeg }));
                    }
                    Effect::AppMute {
                        layout,
                        index,
                        mute,
                    } => {
                        let (ok, now_muted) = effects::app_mute(&mute);
                        if now_muted.is_some() {
                            let process = mute.process.clone();
                            let _ = events.send(Event::Control(controller::Input::AppMuted {
                                process,
                                muted: now_muted,
                            }));
                        }
                        let _ = events.send(Event::Control(controller::Input::ActionDone {
                            layout,
                            index,
                            ok,
                        }));
                    }
                    Effect::ProbeMute { process } => {
                        let muted = os::probe_mute(&process);
                        let _ = events.send(Event::Control(controller::Input::AppMuted {
                            process,
                            muted,
                        }));
                    }
                    Effect::RunLive { key, command } => {
                        let text = effects::run_live(&command);
                        let _ =
                            events.send(Event::Control(controller::Input::LiveValue { key, text }));
                    }
                    Effect::Media(_) | Effect::SaveStats { .. } => unreachable!(),
                });
            }
        }
    }
}

fn spawn_serial_reader(
    port: Box<dyn SerialPort>,
    generation: u64,
    events: Sender<Event>,
    stop: Arc<AtomicBool>,
) {
    thread::spawn(move || {
        let mut reader = LineReader::new(port);
        // Reads time out every 200 ms, so a closed link frees the port quickly.
        while !stop.load(Ordering::SeqCst) {
            match reader.read_line() {
                Ok(ReadOutcome::Line(line)) => {
                    let event = decode_device(&line);
                    if events.send(Event::Device { generation, event }).is_err() {
                        return;
                    }
                }
                Ok(ReadOutcome::Oversized) => log!("device sent an oversized line"),
                Ok(ReadOutcome::Nothing) => {}
                Err(error) => {
                    log!("serial read failed: {error}");
                    let _ = events.send(Event::SerialLost { generation });
                    return;
                }
            }
        }
    });
}

struct Link {
    port: Box<dyn SerialPort>,
    path: String,
    generation: u64,
    firmware: Option<String>,
    /// Tells the reader thread to let go of its copy of the port.
    stop: Arc<AtomicBool>,
}

impl Drop for Link {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

fn try_connect(explicit: Option<&str>, generation: u64, events: &Sender<Event>) -> Option<Link> {
    let path = match explicit {
        Some(path) => path.to_owned(),
        None => match serial::discover() {
            Ok(Some(path)) => path,
            Ok(None) => return None,
            Err(error) => {
                log!("{error}");
                return None;
            }
        },
    };
    let port = match serial::open(&path) {
        Ok(port) => port,
        Err(error) => {
            log!("could not open {path}: {error}");
            return None;
        }
    };
    let reader = match port.try_clone() {
        Ok(reader) => reader,
        Err(error) => {
            log!("could not clone {path}: {error}");
            return None;
        }
    };
    let stop = Arc::new(AtomicBool::new(false));
    spawn_serial_reader(reader, generation, events.clone(), stop.clone());
    log!("connected to {path} at {} baud", serial::BAUD);
    Some(Link {
        stop,
        port,
        path,
        generation,
        firmware: None,
    })
}

fn send(link: &mut Option<Link>, messages: &[HostMessage]) {
    let Some(active) = link.as_mut() else { return };
    for message in messages {
        let mut line = encode_host(message);
        line.push('\n');
        if let Err(error) = active
            .port
            .write_all(line.as_bytes())
            .and_then(|()| active.port.flush())
        {
            log!("serial write to {} failed: {error}", active.path);
            *link = None;
            return;
        }
    }
}

/// `config.toml` as last seen: modification time and any parse error.
struct ConfigFile {
    path: PathBuf,
    modified: Option<SystemTime>,
    error: Option<String>,
}

impl ConfigFile {
    fn modified_now(&self) -> Option<SystemTime> {
        std::fs::metadata(&self.path)
            .and_then(|m| m.modified())
            .ok()
    }
}

fn load_config(file: &mut ConfigFile) -> Config {
    match Config::load_or_create(&file.path) {
        Ok(Ok(config)) => {
            file.modified = file.modified_now();
            config
        }
        Ok(Err(invalid)) => {
            log!(
                "{} is invalid ({invalid}); using defaults",
                file.path.display()
            );
            file.modified = file.modified_now();
            file.error = Some(invalid.0);
            Config::default()
        }
        Err(error) => {
            log!(
                "could not read {}: {error}; using defaults",
                file.path.display()
            );
            file.error = Some(error.to_string());
            Config::default()
        }
    }
}

fn event_loop(
    explicit_port: Option<String>,
    paths: &Paths,
    events: &Sender<Event>,
    inbox: &Receiver<Event>,
    commands: &Sender<Action>,
    status: &Mutex<Status>,
) {
    let started = Instant::now();
    let clock = || Clock {
        mono_ms: started.elapsed().as_millis() as u64,
        epoch_ms: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64),
    };
    let mut session = Session::new(MacEnvironment {
        app_names: os::AppNames::default(),
    });

    let mut config_file = ConfigFile {
        path: paths.support_dir.join("config.toml"),
        modified: None,
        error: None,
    };
    let config = load_config(&mut config_file);
    let today = effects::local_date();
    let sessions = effects::load_stats(&paths.support_dir.join("stats.json"))
        .filter(|stats| stats.date == today)
        .map_or(0, |stats| stats.focus_sessions);
    let mut controller = Controller::new(config, today, sessions);

    let mut link: Option<Link> = None;
    let mut generation = 0_u64;
    let mut last_connect_attempt: Option<Instant> = None;
    let mut last_tick = Instant::now();
    let mut last_config_check = Instant::now();
    let mut snapshot: Option<control::Snapshot> = None;
    let mut outbox = Outbox::new();
    let mut time_sync = saver::TimeSync::default();
    let mut photos = saver::Photos::new(clock().epoch_ms);
    let mut h24 = os::uses_24_hour_clock();
    let flash_progress: flash::Shared = Arc::new(Mutex::new(None));
    let mut flashing = false;
    // For automatic screen updates: when nobody is using the screen.
    let mut saver_on = false;
    let mut computer_locked = false;
    let mut auto_flash_tried: Option<String> = None;
    let mut h24_checked = Instant::now();

    loop {
        // However the link was lost (read error, write error), forget device state.
        if link.is_none() {
            if controller.settings().is_some() {
                controller.handle(controller::Input::DeviceLost);
            }
            // Nothing can ack art without a device; `ready` resends it anyway.
            outbox.clear();
        }
        if link.is_none()
            && !flashing
            && last_connect_attempt.is_none_or(|at| at.elapsed() >= RECONNECT_EVERY)
        {
            last_connect_attempt = Some(Instant::now());
            generation += 1;
            link = try_connect(explicit_port.as_deref(), generation, events);
        }

        let event = match inbox.recv_timeout(TICK) {
            Ok(event) => Some(event),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let current = link.as_ref().map(|l| l.generation);
        let mut outgoing = Vec::new();
        let mut control_input: Option<controller::Input> = None;
        match event {
            Some(Event::Input(input)) => {
                if let Input::Locked(locked) = input {
                    computer_locked = locked;
                    control_input = Some(controller::Input::ComputerLocked(locked));
                }
                outgoing = session.handle(input, clock());
            }
            Some(Event::Control(input)) => control_input = Some(input),
            Some(Event::Device { generation, event }) if Some(generation) == current => match event
            {
                DeviceEvent::Message(DeviceMessage::Ready { fw }) => {
                    log!("device ready (firmware {fw})");
                    saver_on = false;
                    if let Some(active) = link.as_mut() {
                        active.firmware = Some(fw);
                    }
                    outbox.clear();
                    outgoing = session.handle(Input::DeviceReady, clock());
                    time_sync.device_ready();
                    photos.device_ready();
                    outgoing.extend(time_sync.tick(chrono::Local::now().naive_local(), h24));
                    control_input = Some(controller::Input::DeviceReady);
                }
                DeviceEvent::Message(DeviceMessage::Command { action }) => {
                    if controller.controls_locked() {
                        log!("{action:?} ignored: the computer is locked");
                    } else {
                        let _ = commands.send(action);
                    }
                }
                DeviceEvent::Message(DeviceMessage::Log { msg }) => log!("device: {msg}"),
                DeviceEvent::Message(DeviceMessage::ArtAck { id, ofs, ok }) => {
                    let (next, notice) = outbox.ack(AckKey::Art { id, ofs }, ok, clock().mono_ms);
                    log_notice(notice);
                    send(&mut link, &next);
                }
                DeviceEvent::Message(DeviceMessage::QaIconAck { index, id, ok }) => {
                    let (next, notice) =
                        outbox.ack(AckKey::Icon { index, id }, ok, clock().mono_ms);
                    log_notice(notice);
                    send(&mut link, &next);
                }
                DeviceEvent::Message(DeviceMessage::DebugRow { y, d }) => {
                    if let Some(active) = snapshot.as_mut()
                        && active.add_row(y, &d)
                    {
                        match active.to_image().save(&active.out) {
                            Ok(()) => log!("snapshot saved to {}", active.out.display()),
                            Err(error) => log!("snapshot save failed: {error}"),
                        }
                        snapshot = None;
                    }
                }
                DeviceEvent::Message(DeviceMessage::QaPress { index, layout }) => {
                    control_input = Some(controller::Input::Press { index, layout });
                }
                DeviceEvent::Message(DeviceMessage::QaHome) => {
                    control_input = Some(controller::Input::Home);
                }
                DeviceEvent::Message(DeviceMessage::FocusEvent {
                    event,
                    round,
                    next_min,
                }) => {
                    log!("focus: {event:?} (round {round})");
                    control_input = Some(controller::Input::Focus { event, next_min });
                }
                DeviceEvent::Message(DeviceMessage::Settings(settings)) => {
                    control_input = Some(controller::Input::DeviceSettings(settings));
                }
                DeviceEvent::Message(DeviceMessage::AppOpen) => {
                    control_input = Some(controller::Input::AppOpen);
                }
                DeviceEvent::Message(DeviceMessage::Saver { on, mode }) => {
                    saver_on = on;
                    photos.saver(on, mode);
                }
                DeviceEvent::Message(DeviceMessage::SaverPhotoAck { id, ofs, ok }) => {
                    let (next, notice) = outbox.ack(AckKey::Photo { id, ofs }, ok, clock().mono_ms);
                    log_notice(notice);
                    send(&mut link, &next);
                }
                DeviceEvent::Unknown | DeviceEvent::Noise => {}
                DeviceEvent::Malformed => log!("device sent a malformed line"),
                DeviceEvent::UnsupportedVersion(version) => {
                    log!("device speaks protocol v{version}")
                }
            },
            Some(Event::SerialLost { generation }) if Some(generation) == current => {
                log!("lost the device");
                link = None;
                outbox.clear();
            }
            Some(Event::Ui(UiRequest::SetConfig(config, reply))) => {
                let result = config
                    .validate()
                    .map_err(|invalid| invalid.0)
                    .and_then(|()| {
                        config
                            .save(&config_file.path)
                            .map_err(|e| format!("could not save: {e}"))
                    });
                if result.is_ok() {
                    config_file.modified = config_file.modified_now();
                    config_file.error = None;
                    control_input = Some(controller::Input::ConfigChanged(config));
                }
                let _ = reply.send(result);
            }
            Some(Event::Ui(UiRequest::SetSettings(patch))) => {
                if controller.settings().is_some() {
                    control_input = Some(controller::Input::SetSettings(patch));
                }
            }
            Some(Event::Ui(UiRequest::UpdateScreen)) if !flashing => {
                let port = link
                    .as_ref()
                    .map(|l| l.path.clone())
                    .or_else(|| explicit_port.clone())
                    .or_else(|| serial::discover().ok().flatten());
                match port {
                    Some(port) => {
                        log!(
                            "updating the screen on {port} to firmware {}",
                            flash::BUNDLED_VERSION
                        );
                        // Close our connection: the flasher needs the port.
                        link = None;
                        outbox.clear();
                        flashing = true;
                        let shared = flash_progress.clone();
                        let events = events.clone();
                        thread::spawn(move || {
                            // Let the serial reader let go of the port.
                            thread::sleep(Duration::from_millis(600));
                            let result = flash::flash(&port, &shared);
                            let progress = match result {
                                Ok(()) => flash::Progress::Done,
                                Err(error) => flash::Progress::Failed(error),
                            };
                            log!("screen update: {progress:?}");
                            *shared.lock().unwrap_or_else(|p| p.into_inner()) = Some(progress);
                            let _ = events.send(Event::FlashDone);
                        });
                    }
                    None => {
                        *flash_progress.lock().unwrap_or_else(|p| p.into_inner()) =
                            Some(flash::Progress::Failed(
                                "no screen found: plug it in with a data USB cable".into(),
                            ));
                    }
                }
            }
            Some(Event::FlashDone) => {
                flashing = false;
                last_connect_attempt = None;
            }
            Some(Event::Photo(jpeg)) => {
                let id = photos.prepared(clock().mono_ms, jpeg.is_some());
                if let Some(jpeg) = jpeg
                    && photos.showing()
                {
                    outgoing.extend(saver::chunks(id, &jpeg));
                }
            }
            Some(_) | None => {}
        }
        // The Play/Pause button follows the Music page's playback state.
        let playing = outgoing.iter().rev().find_map(|message| match message {
            HostMessage::Track(track) => Some(track.state == PlaybackState::Playing),
            _ => None,
        });
        if let Some(playing) = playing {
            let out = controller.handle(controller::Input::Playing(playing));
            outgoing.extend(out.messages);
            run_effects(out.effects, paths, events, commands);
        }
        if let Some(input) = control_input {
            let out = controller.handle(input);
            outgoing.extend(out.messages);
            run_effects(out.effects, paths, events, commands);
        }
        let outgoing = outbox.push(outgoing, clock().mono_ms);
        send(&mut link, &outgoing);

        if last_config_check.elapsed() >= CONFIG_CHECK_EVERY {
            last_config_check = Instant::now();
            if config_file.modified_now() != config_file.modified {
                config_file.error = None;
                let config = load_config(&mut config_file);
                if config_file.error.is_none() {
                    log!("reloaded {}", config_file.path.display());
                    let out = controller.handle(controller::Input::ConfigChanged(config));
                    run_effects(out.effects, paths, events, commands);
                    let messages = outbox.push(out.messages, clock().mono_ms);
                    send(&mut link, &messages);
                }
            }
        }

        *status.lock().unwrap_or_else(|p| p.into_inner()) = Status {
            connected: link.as_ref().is_some_and(|l| l.firmware.is_some()),
            port: link.as_ref().map(|l| l.path.clone()),
            firmware: link.as_ref().and_then(|l| l.firmware.clone()),
            config: controller.config().clone(),
            config_error: config_file.error.clone(),
            config_path: config_file.path.clone(),
            log_path: paths.log_file.clone(),
            settings: controller.settings(),
            sessions_today: controller.sessions_today(),
            flash: flash_progress
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone(),
        };

        // "Install automatically" also updates the screen, once per version,
        // while it shows the screensaver or the computer is locked.
        if controller.config().updates.auto_install
            && !flashing
            && (saver_on || computer_locked)
            && let Some(fw) = link.as_ref().and_then(|l| l.firmware.clone())
            && flash::update_available(&fw)
            && auto_flash_tried.as_deref() != Some(fw.as_str())
        {
            log!(
                "updating the screen automatically ({fw} → {})",
                flash::BUNDLED_VERSION
            );
            auto_flash_tried = Some(fw);
            let _ = events.send(Event::Ui(UiRequest::UpdateScreen));
        }

        if last_tick.elapsed() >= TICK {
            last_tick = Instant::now();
            if h24_checked.elapsed() >= Duration::from_secs(600) {
                h24_checked = Instant::now();
                h24 = os::uses_24_hour_clock();
            }
            if link.as_ref().is_some_and(|l| l.firmware.is_some()) {
                let mut timed: Vec<HostMessage> = Vec::new();
                timed.extend(time_sync.tick(chrono::Local::now().naive_local(), h24));
                let screensaver = &controller.config().screensaver;
                let folder = screensaver.folder(&paths.support_dir);
                if let Some(path) = photos.due(clock().mono_ms, screensaver.every_secs, || {
                    saver::list_photos(&folder)
                }) {
                    let events = events.clone();
                    thread::spawn(move || {
                        let jpeg =
                            os::open_image(&path).and_then(|image| saver::prepare_photo(&image));
                        if jpeg.is_none() {
                            log!("screensaver: couldn't use {}", path.display());
                        }
                        let _ = events.send(Event::Photo(jpeg));
                    });
                }
                let timed = outbox.push(timed, clock().mono_ms);
                send(&mut link, &timed);
            }
            // Live value buttons refresh on their own schedules.
            let out = controller.handle(controller::Input::Tick {
                mono_ms: clock().mono_ms,
            });
            run_effects(out.effects, paths, events, commands);
            let live = outbox.push(out.messages, clock().mono_ms);
            send(&mut link, &live);
            // A dropped byte can lose one row; ask once more before giving up.
            if let Some(active) = snapshot.as_mut()
                && active.started.elapsed() >= Duration::from_secs(10)
            {
                let rows = active.rows_received();
                if active.retried {
                    log!("snapshot incomplete: {rows}/480 rows arrived");
                    snapshot = None;
                } else {
                    log!("snapshot: {rows}/480 rows, retrying");
                    *active = control::Snapshot::new(active.out.clone());
                    active.retried = true;
                    send(&mut link, &[HostMessage::DebugSnap]);
                }
            }
            match control::take(&paths.support_dir) {
                Some(Request::Snapshot(out)) => {
                    snapshot = Some(control::Snapshot::new(out));
                    send(&mut link, &[HostMessage::DebugSnap]);
                }
                Some(Request::Tap { x, y }) => {
                    send(&mut link, &[HostMessage::DebugTap { x, y, ms: None }]);
                }
                Some(Request::TouchLog(on)) => {
                    send(&mut link, &[HostMessage::DebugTouchLog { on }])
                }
                Some(Request::Hold { x, y }) => {
                    send(
                        &mut link,
                        &[HostMessage::DebugTap {
                            x,
                            y,
                            ms: Some(1000),
                        }],
                    );
                }
                Some(Request::Swipe { x1, y1, x2, y2 }) => {
                    send(&mut link, &[HostMessage::DebugSwipe { x1, y1, x2, y2 }]);
                }
                Some(Request::UpdateScreen) => {
                    let _ = events.send(Event::Ui(UiRequest::UpdateScreen));
                }
                Some(Request::Raw(line)) => {
                    if let Some(active) = link.as_mut() {
                        let _ = active
                            .port
                            .write_all(format!("{}\n", line.trim()).as_bytes());
                    }
                }
                None => {}
            }
            let mut tick = session.handle(Input::Tick, clock());
            let (retry, notice) = outbox.tick(clock().mono_ms);
            log_notice(notice);
            tick = outbox.push(tick, clock().mono_ms);
            tick.extend(retry);
            send(&mut link, &tick);
        }
    }
}

fn log_notice(notice: Option<Notice>) {
    match notice {
        Some(Notice::Restarted(slot)) => log!("{slot:?}: not acked, resending"),
        Some(Notice::GaveUp(slot)) => log!("{slot:?}: giving up"),
        None => {}
    }
}
