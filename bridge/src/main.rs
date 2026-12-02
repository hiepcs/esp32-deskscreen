use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use deskscreen_bridge::control::{self, Request};
use deskscreen_bridge::now_playing::StreamLine;
use deskscreen_bridge::outbox::{Notice, Outbox};
use deskscreen_bridge::protocol::{
    Action, DeviceEvent, DeviceMessage, HostMessage, decode_device, encode_host,
};
use deskscreen_bridge::serial::{self, LineReader, ReadOutcome};
use deskscreen_bridge::session::{Clock, Environment, Input, Session};
use deskscreen_bridge::volume::{self, VolumeReading};
use deskscreen_bridge::{artwork, install, log, macos};
use serialport::SerialPort;

const TICK: Duration = Duration::from_millis(250);
const RECONNECT_EVERY: Duration = Duration::from_secs(2);
const POLL_EVERY: Duration = Duration::from_secs(1);

const USAGE: &str = "\
deskscreen-bridge — feeds the deskscreen ESP32 panel

USAGE:
  deskscreen-bridge run [--port /dev/cu.usbserial-XXXX]
  deskscreen-bridge install     copy this binary and start the login service
  deskscreen-bridge uninstall   stop and remove the login service
  deskscreen-bridge snapshot OUT.png   save what the panel shows (needs a running bridge)
  deskscreen-bridge tap X Y            simulate a touch (needs a running bridge)
  deskscreen-bridge swipe X1 Y1 X2 Y2  simulate a drag (needs a running bridge)
";

enum Event {
    Input(Input),
    Device { generation: u64, event: DeviceEvent },
    SerialLost { generation: u64 },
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
        Some("tap" | "swipe") => match control::parse(&args.join(" ")) {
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

    let (events, inbox) = mpsc::channel::<Event>();
    macos::spawn_now_playing_stream(media_control.clone(), events.clone(), |line| match line {
        StreamLine::Playing(snapshot) => Some(Event::Input(Input::NowPlaying(Some(snapshot)))),
        StreamLine::Nothing => Some(Event::Input(Input::NowPlaying(None))),
        StreamLine::Ignored => None,
    });
    spawn_system_poller(events.clone());
    let commands = spawn_command_worker(media_control, events.clone());

    event_loop(explicit_port, &events, &inbox, &commands);
    Ok(())
}

fn spawn_system_poller(events: Sender<Event>) {
    thread::spawn(move || {
        loop {
            let asleep = macos::main_display_asleep();
            if events
                .send(Event::Input(Input::DisplayAsleep(asleep)))
                .is_err()
            {
                return;
            }
            let reading = volume::read().unwrap_or(VolumeReading {
                level: None,
                muted: false,
            });
            if events.send(Event::Input(Input::Volume(reading))).is_err() {
                return;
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
                _ => macos::send_media_command(&media_control, action),
            }
        }
    });
    sender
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

fn event_loop(
    explicit_port: Option<String>,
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
    let mut link: Option<Link> = None;
    let mut generation = 0_u64;
    let mut last_connect_attempt: Option<Instant> = None;
    let mut last_tick = Instant::now();
    let support_dir = install::Paths::current().map(|p| p.support_dir).ok();
    let mut snapshot: Option<control::Snapshot> = None;
    let mut outbox = Outbox::new();

    loop {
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
        match event {
            Some(Event::Input(input)) => outgoing = session.handle(input, clock()),
            Some(Event::Device { generation, event }) if Some(generation) == current => match event
            {
                DeviceEvent::Message(DeviceMessage::Ready { fw }) => {
                    log!("device ready (firmware {fw})");
                    outbox.clear();
                    outgoing = session.handle(Input::DeviceReady, clock());
                }
                DeviceEvent::Message(DeviceMessage::Command { action }) => {
                    let _ = commands.send(action);
                }
                DeviceEvent::Message(DeviceMessage::Log { msg }) => log!("device: {msg}"),
                DeviceEvent::Message(DeviceMessage::ArtAck { id, ofs, ok }) => {
                    let next = outbox.ack(id, ofs, ok, clock().mono_ms);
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
            Some(_) | None => {}
        }
        let outgoing = outbox.push(outgoing, clock().mono_ms);
        send(&mut link, &outgoing);

        if last_tick.elapsed() >= TICK {
            last_tick = Instant::now();
            match support_dir.as_deref().and_then(control::take) {
                Some(Request::Snapshot(out)) => {
                    snapshot = Some(control::Snapshot::new(out));
                    send(&mut link, &[HostMessage::DebugSnap]);
                }
                Some(Request::Tap { x, y }) => send(&mut link, &[HostMessage::DebugTap { x, y }]),
                Some(Request::Swipe { x1, y1, x2, y2 }) => {
                    send(&mut link, &[HostMessage::DebugSwipe { x1, y1, x2, y2 }]);
                }
                None => {}
            }
            let mut tick = session.handle(Input::Tick, clock());
            let (retry, notice) = outbox.tick(clock().mono_ms);
            match notice {
                Some(Notice::Restarted { id }) => log!("art {id}: no ack, restarting"),
                Some(Notice::GaveUp { id }) => log!("art {id}: giving up"),
                None => {}
            }
            tick = outbox.push(tick, clock().mono_ms);
            tick.extend(retry);
            send(&mut link, &tick);
        }
    }
}
