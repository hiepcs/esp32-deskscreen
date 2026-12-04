//! Local API for Deskscreen.app: one JSON request line, one JSON response
//! line, over a Unix socket that only the current user can open.

use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::Config;
use crate::log;
use crate::protocol::SettingsPatch;

pub const SOCKET_NAME: &str = "bridge.sock";
const MAX_REQUEST_BYTES: u64 = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    Status,
    GetConfig,
    SetConfig {
        config: Config,
    },
    GetSettings,
    /// Names of the user's Shortcuts (for the focus hooks).
    ListShortcuts,
    /// Show macOS's Accessibility prompt for the bridge (needed for hotkeys).
    RequestAccessibility,
    /// Debug: read a call app's mute control now (e.g. "Slack").
    ProbeMute {
        process: String,
    },
    SetSettings {
        settings: SettingsPatch,
    },
    /// Exit; launchd's KeepAlive starts a fresh bridge.
    Restart,
}

pub struct Call {
    pub request: Request,
    pub reply: Sender<Value>,
}

pub fn ok(data: Value) -> Value {
    json!({ "ok": true, "data": data })
}

pub fn error(message: impl Into<String>) -> Value {
    json!({ "ok": false, "error": message.into() })
}

pub fn parse_request(line: &str) -> Result<Request, Value> {
    serde_json::from_str(line).map_err(|e| error(format!("bad request: {e}")))
}

/// Listen on `<dir>/bridge.sock`, turning each request into a `Call` via `wrap`.
pub fn serve<T: Send + 'static>(
    dir: &Path,
    sink: Sender<T>,
    wrap: fn(Call) -> T,
) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let path = dir.join(SOCKET_NAME);
    let _ = fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    thread::spawn(move || {
        for stream in listener.incoming() {
            match stream {
                Ok(stream) => {
                    let sink = sink.clone();
                    thread::spawn(move || {
                        if let Err(e) = handle(stream, &sink, wrap) {
                            log!("config app connection: {e}");
                        }
                    });
                }
                Err(e) => log!("config socket accept failed: {e}"),
            }
        }
    });
    Ok(())
}

fn handle<T>(stream: UnixStream, sink: &Sender<T>, wrap: fn(Call) -> T) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut line = String::new();
    BufReader::new((&stream).take(MAX_REQUEST_BYTES)).read_line(&mut line)?;
    let response = match parse_request(&line) {
        Err(response) => response,
        // `shortcuts list` can take a second; don't stall the main loop for it.
        // Walks another app's window; keep it off the main loop too.
        Ok(Request::ProbeMute { process }) => match crate::ax::pid_of(&process) {
            Some(pid) => {
                let probe = crate::ax::probe_with(pid, true);
                ok(json!({
                    "pid": pid, "muted": probe.muted, "label": probe.label,
                    "source": probe.source, "nodes": probe.nodes, "seen": probe.seen,
                }))
            }
            None => error(format!("{process} isn't running")),
        },
        Ok(Request::ListShortcuts) => ok(json!({ "shortcuts": crate::effects::shortcut_names() })),
        Ok(request) => {
            let (reply, answer) = mpsc::channel();
            if sink.send(wrap(Call { request, reply })).is_err() {
                error("bridge is shutting down")
            } else {
                answer
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap_or_else(|_| error("bridge didn't answer"))
            }
        }
    };
    let mut stream = stream;
    writeln!(stream, "{response}")?;
    stream.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_requests() {
        assert_eq!(parse_request(r#"{"op":"status"}"#), Ok(Request::Status));
        assert_eq!(
            parse_request(r#"{"op":"set_settings","settings":{"flip":true}}"#),
            Ok(Request::SetSettings {
                settings: SettingsPatch {
                    flip: Some(true),
                    ..Default::default()
                }
            })
        );
        let config = serde_json::to_string(&Config::default()).unwrap();
        assert_eq!(
            parse_request(&format!(r#"{{"op":"set_config","config":{config}}}"#)),
            Ok(Request::SetConfig {
                config: Config::default()
            })
        );
        assert!(parse_request(r#"{"op":"rm"}"#).is_err());
    }

    #[test]
    fn serves_one_request_per_connection_with_owner_only_permissions() {
        let dir = std::env::temp_dir().join(format!("deskscreen-ipc-{}", std::process::id()));
        let (sink, calls) = mpsc::channel::<Call>();
        serve(&dir, sink, |call| call).unwrap();
        let path = dir.join(SOCKET_NAME);
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );

        let answer = thread::spawn(move || {
            let call = calls.recv().unwrap();
            assert_eq!(call.request, Request::Status);
            call.reply.send(ok(json!({"connected": false}))).unwrap();
        });
        let mut stream = UnixStream::connect(&path).unwrap();
        writeln!(stream, r#"{{"op":"status"}}"#).unwrap();
        let mut response = String::new();
        BufReader::new(&stream).read_line(&mut response).unwrap();
        answer.join().unwrap();
        let value: Value = serde_json::from_str(&response).unwrap();
        assert_eq!(value, json!({"ok": true, "data": {"connected": false}}));

        let mut stream = UnixStream::connect(&path).unwrap();
        writeln!(stream, "garbage").unwrap();
        let mut response = String::new();
        BufReader::new(&stream).read_line(&mut response).unwrap();
        assert!(response.contains(r#""ok":false"#));
        fs::remove_dir_all(dir).unwrap();
    }
}
