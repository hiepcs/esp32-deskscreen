use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use deskscreen_bridge::config::Config;
use deskscreen_bridge::control::{self, Request};
use deskscreen_bridge::controller::{self, Controller, Effect};
use deskscreen_bridge::effects;
use deskscreen_bridge::ipc::{self, Call};
use deskscreen_bridge::now_playing::StreamLine;
use deskscreen_bridge::outbox::{AckKey, Notice, Outbox};
use deskscreen_bridge::protocol::{
    Action, DeviceEvent, DeviceMessage, HostMessage, PlaybackState, decode_device, encode_host,
};
use deskscreen_bridge::serial::{self, LineReader, ReadOutcome};
use deskscreen_bridge::session::{Clock, Environment, Input, Session};
use deskscreen_bridge::volume::{self, VolumeReading};
use deskscreen_bridge::{appicon, artwork, hotkey, install, log, macos};
use serialport::SerialPort;

const TICK: Duration = Duration::from_millis(250);
const RECONNECT_EVERY: Duration = Duration::from_secs(2);
const POLL_EVERY: Duration = Duration::from_secs(1);
const CONFIG_CHECK_EVERY: Duration = Duration::from_secs(2);
const DATE_CHECK_EVERY: Duration = Duration::from_secs(60);

const USAGE: &str = "\
deskscreen-bridge — feeds the deskscreen ESP32 panel

USAGE:
  deskscreen-bridge run [--port /dev/cu.usbserial-XXXX]
  deskscreen-bridge install     copy this binary and start the login service
  deskscreen-bridge uninstall   stop and remove the login service
  deskscreen-bridge snapshot OUT.png   save what the panel shows (needs a running bridge)
  deskscreen-bridge tap X Y            simulate a touch (needs a running bridge)
  deskscreen-bridge hold X Y           simulate a 1 s press (needs a running bridge)
  deskscreen-bridge touchlog on|off    log every real touch to the bridge log
  deskscreen-bridge swipe X1 Y1 X2 Y2  simulate a drag (needs a running bridge)
";

enum Event {
    Input(Input),
    Control(controller::Input),
    Device { generation: u64, event: DeviceEvent },
    SerialLost { generation: u64 },
    Ipc(Call),
}

struct MacEnvironment {
    app_names: macos::AppNames,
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

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("run") => {
            let port = match args.get(1).map(String::as_str) {
                Some("--port") => match args.get(2) {
                    Some(port) => Some(port.clone()),
                    None => return usage(),
                },
                None => None,
                Some(_) => return usage(),
            };
            run(port)
        }
        Some("install") => install::Paths::current().and_then(|paths| {
            install::install(&paths)?;
            println!("installed; logs: {}", paths.log_file.display());
            Ok(())
        }),
        Some("uninstall") => install::Paths::current().and_then(|paths| install::uninstall(&paths)),
        Some("snapshot") => match args.get(1) {
            Some(out) => snapshot(PathBuf::from(out)),
            None => return usage(),
        },
        Some("tap" | "hold" | "swipe" | "touchlog") => match control::parse(&args.join(" ")) {
            Some(request) => install::Paths::current()
                .and_then(|paths| control::submit(&paths.support_dir, &request)),
            None => return usage(),
        },
        _ => return usage(),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            log!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn snapshot(out: PathBuf) -> std::io::Result<()> {
    let out = std::path::absolute(out)?;
    let paths = install::Paths::current()?;
    let _ = std::fs::remove_file(&out);
    control::submit(&paths.support_dir, &Request::Snapshot(out.clone()))?;
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(30) {
        if out.exists() {
            println!("{}", out.display());
            return Ok(());
        }
        thread::sleep(Duration::from_millis(200));
    }
    Err(std::io::Error::other(
        "no snapshot after 30 s — is the bridge running and connected?",
    ))
}

fn usage() -> ExitCode {
    eprint!("{USAGE}");
    ExitCode::from(2)
}

fn run(explicit_port: Option<String>) -> std::io::Result<()> {
    let media_control = macos::media_control_path().ok_or_else(|| {
        std::io::Error::other(
            "media-control not found; install it with `brew install media-control`",
        )
    })?;
    log!(
        "deskscreen-bridge {} starting; media-control at {}",
        env!("CARGO_PKG_VERSION"),
        media_control.display()
    );
    let paths = install::Paths::current()?;

    let (events, inbox) = mpsc::channel::<Event>();
    macos::spawn_now_playing_stream(media_control.clone(), events.clone(), |line| match line {
        StreamLine::Playing(snapshot) => Some(Event::Input(Input::NowPlaying(Some(snapshot)))),
        StreamLine::Nothing => Some(Event::Input(Input::NowPlaying(None))),
        StreamLine::Ignored => None,
    });
    spawn_system_poller(events.clone());
    let ctx = effects::Context {
        media_control: media_control.clone(),
    };
    let commands = spawn_command_worker(media_control, events.clone());
    if let Err(error) = ipc::serve(&paths.support_dir, events.clone(), Event::Ipc) {
        log!("config app socket unavailable: {error}");
    }

    event_loop(explicit_port, &paths, &ctx, &events, &inbox, &commands);
    Ok(())
}

fn spawn_system_poller(events: Sender<Event>) {
    thread::spawn(move || {
        let mut last_date_check: Option<Instant> = None;
        loop {
            let asleep = macos::main_display_asleep();
            if events
                .send(Event::Input(Input::DisplayAsleep(asleep)))
                .is_err()
            {
                return;
            }
            let (reading, input_level) = volume::read_with_input().unwrap_or((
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
                if let Some(date) = effects::local_date() {
                    let _ = events.send(Event::Control(controller::Input::Today(date)));
                }
            }
            thread::sleep(POLL_EVERY);
        }
    });
}

fn spawn_command_worker(media_control: PathBuf, events: Sender<Event>) -> Sender<Action> {
    let (sender, receiver) = mpsc::channel::<Action>();
    thread::spawn(move || {
        for action in receiver {
            match action {
                Action::VolUp | Action::VolDown => {
                    if let Some(reading) = volume::step(action == Action::VolUp) {
                        let _ = events.send(Event::Input(Input::Volume(reading)));
                    }
                }
                _ => {
                    macos::send_media_command(&media_control, action);
                }
            }
        }
    });
    sender
}

/// Runs controller effects off the main loop; outcomes come back as events.
fn run_effects(
    effects: Vec<Effect>,
    paths: &install::Paths,
    ctx: &effects::Context,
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
                let ctx = ctx.clone();
                let images = paths.support_dir.join("images");
                thread::spawn(move || match effect {
                    Effect::RunAction {
                        layout,
                        index,
                        kind,
                    } => {
                        let ok = effects::run_action(&kind, &ctx);
                        let _ = events.send(Event::Control(controller::Input::ActionDone {
                            layout,
                            index,
                            ok,
                        }));
                    }
                    Effect::SetMicMuted(muted) => {
                        if !effects::set_mic_muted(muted) {
                            log!("could not change the microphone level");
                        }
                    }
                    Effect::Notify { title, body } => effects::notify(&title, &body),
                    Effect::OpenConfigApp => effects::open_config_app(),
                    Effect::Shortcut(name) => {
                        if effects::run_shortcut(&name) {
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
                        let muted = effects::probe_mute(&process);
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

fn spawn_serial_reader(port: Box<dyn SerialPort>, generation: u64, events: Sender<Event>) {
    thread::spawn(move || {
        let mut reader = LineReader::new(port);
        loop {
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
    spawn_serial_reader(reader, generation, events.clone());
    log!("connected to {path} at {} baud", serial::BAUD);
    Some(Link {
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
    paths: &install::Paths,
    ctx: &effects::Context,
    events: &Sender<Event>,
    inbox: &Receiver<Event>,
    commands: &Sender<Action>,
) {
    let started = Instant::now();
    let clock = || Clock {
        mono_ms: started.elapsed().as_millis() as u64,
        epoch_ms: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64),
    };
    let mut session = Session::new(MacEnvironment {
        app_names: macos::AppNames::default(),
    });

    let mut config_file = ConfigFile {
        path: paths.support_dir.join("config.toml"),
        modified: None,
        error: None,
    };
    let config = load_config(&mut config_file);
    let today = effects::local_date().unwrap_or_default();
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

    loop {
        // However the link was lost (read error, write error), forget device state.
        if link.is_none() {
            if controller.settings().is_some() {
                controller.handle(controller::Input::DeviceLost);
            }
            // Nothing can ack art without a device; `ready` resends it anyway.
            outbox.clear();
        }
        if link.is_none() && last_connect_attempt.is_none_or(|at| at.elapsed() >= RECONNECT_EVERY) {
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
            Some(Event::Input(input)) => outgoing = session.handle(input, clock()),
            Some(Event::Control(input)) => control_input = Some(input),
            Some(Event::Device { generation, event }) if Some(generation) == current => match event
            {
                DeviceEvent::Message(DeviceMessage::Ready { fw }) => {
                    log!("device ready (firmware {fw})");
                    if let Some(active) = link.as_mut() {
                        active.firmware = Some(fw);
                    }
                    outbox.clear();
                    outgoing = session.handle(Input::DeviceReady, clock());
                    control_input = Some(controller::Input::DeviceReady);
                }
                DeviceEvent::Message(DeviceMessage::Command { action }) => {
                    let _ = commands.send(action);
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
            Some(Event::Ipc(call)) => {
                let (reply, input) =
                    answer_ipc(call.request, &controller, &link, paths, &mut config_file);
                let _ = call.reply.send(reply);
                control_input = input;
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
            run_effects(out.effects, paths, ctx, events, commands);
        }
        if let Some(input) = control_input {
            let out = controller.handle(input);
            outgoing.extend(out.messages);
            run_effects(out.effects, paths, ctx, events, commands);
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
                    run_effects(out.effects, paths, ctx, events, commands);
                    let messages = outbox.push(out.messages, clock().mono_ms);
                    send(&mut link, &messages);
                }
            }
        }

        if last_tick.elapsed() >= TICK {
            last_tick = Instant::now();
            // Live value buttons refresh on their own schedules.
            let out = controller.handle(controller::Input::Tick {
                mono_ms: clock().mono_ms,
            });
            run_effects(out.effects, paths, ctx, events, commands);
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

/// Answers a Deskscreen.app request; may produce a controller input to apply.
fn answer_ipc(
    request: ipc::Request,
    controller: &Controller,
    link: &Option<Link>,
    paths: &install::Paths,
    config_file: &mut ConfigFile,
) -> (serde_json::Value, Option<controller::Input>) {
    use serde_json::json;
    match request {
        ipc::Request::Status => (
            ipc::ok(json!({
                "connected": link.as_ref().is_some_and(|l| l.firmware.is_some()),
                "port": link.as_ref().map(|l| l.path.clone()),
                "firmware": link.as_ref().and_then(|l| l.firmware.clone()),
                "bridge_version": env!("CARGO_PKG_VERSION"),
                "config_path": config_file.path,
                "config_error": config_file.error,
                "log_path": paths.log_file,
                "focus_sessions_today": controller.sessions_today(),
                "accessibility": hotkey::accessibility_granted(),
            })),
            None,
        ),
        ipc::Request::GetConfig => (ipc::ok(json!({ "config": controller.config() })), None),
        ipc::Request::SetConfig { config } => {
            if let Err(invalid) = config.validate() {
                return (ipc::error(invalid.0), None);
            }
            if let Err(error) = config.save(&config_file.path) {
                return (ipc::error(format!("could not save: {error}")), None);
            }
            config_file.modified = config_file.modified_now();
            config_file.error = None;
            (
                ipc::ok(json!({})),
                Some(controller::Input::ConfigChanged(config)),
            )
        }
        // Answered on the socket thread (see ipc::handle).
        ipc::Request::ListShortcuts | ipc::Request::ProbeMute { .. } => {
            (ipc::error("unreachable"), None)
        }
        ipc::Request::GetSettings => (ipc::ok(json!({ "settings": controller.settings() })), None),
        ipc::Request::SetSettings { settings } => {
            if controller.settings().is_none() {
                return (ipc::error("the screen isn't connected"), None);
            }
            (
                ipc::ok(json!({})),
                Some(controller::Input::SetSettings(settings)),
            )
        }
        ipc::Request::RequestAccessibility => (
            ipc::ok(json!({ "granted": hotkey::request_accessibility() })),
            None,
        ),
        ipc::Request::Restart => {
            log!("restart requested by the config app");
            thread::spawn(|| {
                thread::sleep(Duration::from_millis(200));
                std::process::exit(0);
            });
            (ipc::ok(json!({})), None)
        }
    }
}
