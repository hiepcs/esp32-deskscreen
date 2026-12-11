// Windows: a windowed app (no console); CLI commands attach to the caller's.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::path::PathBuf;
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use deskscreen::control::{self, Request};
use deskscreen::platform as os;
use deskscreen::{engine, gui, log};

const USAGE: &str = "\
deskscreen — desk screen companion

USAGE:
  deskscreen                     open Deskscreen (tray icon + window)
  deskscreen --background        start without showing the window (login)
  deskscreen run [--port PORT]   engine only, no window
  deskscreen install            start at login, and start now in the background
  deskscreen uninstall          don't start at login any more
  deskscreen snapshot OUT.png   save what the panel shows (Deskscreen running)
  deskscreen tap X Y            simulate a touch (Deskscreen running)
  deskscreen hold X Y           simulate a 1 s press (Deskscreen running)
  deskscreen touchlog on|off    log every real touch to the log
  deskscreen swipe X1 Y1 X2 Y2  simulate a drag (Deskscreen running)
  deskscreen send JSON          debug: send one raw line to the screen
  deskscreen update-screen      write this app's firmware to the screen (Deskscreen running)
";

fn main() -> ExitCode {
    // (Old macOS passes -psn_… when opened from Finder.)
    let args: Vec<String> = std::env::args()
        .skip(1)
        .filter(|a| !a.starts_with("-psn_"))
        .collect();
    #[cfg(windows)]
    if args.first().is_some_and(|a| a != "--background") {
        os::attach_console();
    }
    let result = match args.first().map(String::as_str) {
        // The app: engine + tray + window. A second launch just shows the window.
        None | Some("--background") => {
            if gui::show_running_instance() {
                return ExitCode::SUCCESS;
            }
            if let Err(error) = deskscreen::logging::to_file(&os::log_file()) {
                eprintln!("log file: {error}");
            }
            let engine = engine::start(None);
            gui::run(engine, args.is_empty()).map_err(std::io::Error::other)
        }
        Some("run") => {
            let port = match args.get(1).map(String::as_str) {
                Some("--port") => match args.get(2) {
                    Some(port) => Some(port.clone()),
                    None => return usage(),
                },
                None => None,
                Some(_) => return usage(),
            };
            engine::start(port);
            loop {
                thread::park();
            }
        }
        Some("ui-snapshot") => match args.get(1) {
            // No real port: don't compete with a running Deskscreen for the screen.
            Some(dir) => gui::snapshot(
                engine::start(Some("/dev/null-no-screen".into())),
                PathBuf::from(dir),
            )
            .map_err(std::io::Error::other),
            None => return usage(),
        },
        Some("install") => os::install_service().map(|log_file| {
            println!("installed; logs: {}", log_file.display());
        }),
        Some("uninstall") => os::uninstall_service(),
        Some("snapshot") => match args.get(1) {
            Some(out) => snapshot(PathBuf::from(out)),
            None => return usage(),
        },
        Some("tap" | "hold" | "swipe" | "touchlog" | "send" | "update-screen") => {
            match control::parse(&args.join(" ")) {
                Some(request) => control::submit(&os::support_dir(), &request),
                None => return usage(),
            }
        }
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
    let _ = std::fs::remove_file(&out);
    control::submit(&os::support_dir(), &Request::Snapshot(out.clone()))?;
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
