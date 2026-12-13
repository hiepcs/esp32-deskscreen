//! Finding, opening and framing the CH340 serial link.

use std::io::{self, Read};
use std::time::Duration;

use serialport::{SerialPort, SerialPortInfo, SerialPortType};

use crate::protocol::MAX_LINE_BYTES;

/// 921600 is garbled by macOS's AppleUSBCHCOM driver; 1 Mbaud divides
/// exactly on both the CH340 (12 MHz) and the ESP32-S3 UART (80 MHz).
pub const BAUD: u32 = 1_000_000;
/// WCH's vendor id. Boards ship with either bridge: CH340 (`7523`) or the
/// newer CH343 (`55d3`, "USB-Enhanced-SERIAL CH343" on Windows).
const WCH_VENDOR_ID: u16 = 0x1a86;
const WCH_PRODUCT_IDS: [u16; 2] = [0x7523, 0x55d3];

/// The single CH340/CH343 callout device, if exactly one is attached.
pub fn choose_port(ports: &[SerialPortInfo]) -> Result<Option<String>, Vec<String>> {
    let candidates: Vec<String> = ports
        .iter()
        .filter(|port| {
            matches!(&port.port_type, SerialPortType::UsbPort(usb)
                if usb.vid == WCH_VENDOR_ID && WCH_PRODUCT_IDS.contains(&usb.pid))
                && (!cfg!(target_os = "macos") || port.port_name.starts_with("/dev/cu."))
        })
        .map(|port| port.port_name.clone())
        .collect();
    match candidates.len() {
        0 => Ok(None),
        1 => Ok(candidates.into_iter().next()),
        _ => Err(candidates),
    }
}

pub fn discover() -> Result<Option<String>, String> {
    let ports = serialport::available_ports().map_err(|error| error.to_string())?;
    choose_port(&ports).map_err(|many| format!("several CH340/CH343 devices found: {many:?}"))
}

/// Open the port and reset the board into its app, so it always starts from a
/// known state and announces itself with `ready`. On this board RTS drives EN
/// and DTR drives GPIO0 (low = bootloader), so DTR must stay released.
pub fn open(path: &str) -> serialport::Result<Box<dyn SerialPort>> {
    let mut port = serialport::new(path, BAUD)
        .timeout(Duration::from_millis(200))
        .dtr_on_open(false)
        .open()?;
    port.write_data_terminal_ready(false)?;
    port.write_request_to_send(true)?;
    std::thread::sleep(Duration::from_millis(100));
    port.write_request_to_send(false)?;
    let _ = port.clear(serialport::ClearBuffer::All);
    Ok(port)
}

/// Splits a byte stream into lines, dropping any line over the protocol limit.
pub struct LineReader<R> {
    inner: R,
    pending: Vec<u8>,
    discarding: bool,
}

pub enum ReadOutcome {
    Line(Vec<u8>),
    /// A line was too long and was dropped.
    Oversized,
    /// Nothing complete yet (timeout or partial line).
    Nothing,
}

impl<R: Read> LineReader<R> {
    pub fn new(inner: R) -> Self {
        Self {
            inner,
            pending: Vec::new(),
            discarding: false,
        }
    }

    pub fn read_line(&mut self) -> io::Result<ReadOutcome> {
        if let Some(outcome) = self.take_line() {
            return Ok(outcome);
        }
        let mut chunk = [0_u8; 1024];
        let read = match self.inner.read(&mut chunk) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "serial closed",
                ));
            }
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::TimedOut => {
                return Ok(ReadOutcome::Nothing);
            }
            Err(error) => return Err(error),
        };
        self.pending.extend_from_slice(&chunk[..read]);
        Ok(self.take_line().unwrap_or(ReadOutcome::Nothing))
    }

    fn take_line(&mut self) -> Option<ReadOutcome> {
        loop {
            let Some(newline) = self.pending.iter().position(|b| *b == b'\n') else {
                if self.pending.len() > MAX_LINE_BYTES {
                    self.pending.clear();
                    if !self.discarding {
                        self.discarding = true;
                        return Some(ReadOutcome::Oversized);
                    }
                }
                return None;
            };
            let mut line: Vec<u8> = self.pending.drain(..=newline).collect();
            if std::mem::take(&mut self.discarding) {
                continue;
            }
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            if line.is_empty() {
                continue;
            }
            if line.len() > MAX_LINE_BYTES {
                return Some(ReadOutcome::Oversized);
            }
            return Some(ReadOutcome::Line(line));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serialport::UsbPortInfo;

    fn usb(name: &str, vid: u16, pid: u16) -> SerialPortInfo {
        SerialPortInfo {
            port_name: name.into(),
            port_type: SerialPortType::UsbPort(UsbPortInfo {
                vid,
                pid,
                serial_number: None,
                manufacturer: None,
                product: None,
            }),
        }
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn picks_the_ch340_callout_device() {
        let ports = vec![
            usb("/dev/tty.usbserial-20110", 0x1a86, 0x7523),
            usb("/dev/cu.usbserial-20110", 0x1a86, 0x7523),
            usb("/dev/cu.other", 0x1234, 0x5678),
        ];
        assert_eq!(
            choose_port(&ports),
            Ok(Some("/dev/cu.usbserial-20110".into()))
        );
        assert_eq!(choose_port(&[]), Ok(None));
    }

    #[test]
    #[cfg(windows)]
    fn picks_the_ch340_com_port() {
        let ports = vec![usb("COM1", 0x1234, 0x5678), usb("COM5", 0x1a86, 0x7523)];
        assert_eq!(choose_port(&ports), Ok(Some("COM5".into())));
    }

    #[test]
    fn accepts_a_ch343_bridge() {
        let name = if cfg!(target_os = "macos") { "/dev/cu.wchusbserial1" } else { "COM4" };
        let ports = vec![usb(name, 0x1a86, 0x55d3), usb("COM1", 0x1234, 0x5678)];
        assert_eq!(choose_port(&ports), Ok(Some(name.into())));
    }

    #[test]
    fn refuses_to_guess_between_two_boards() {
        let ports = vec![
            usb("/dev/cu.usbserial-1", 0x1a86, 0x7523),
            usb("/dev/cu.usbserial-2", 0x1a86, 0x7523),
        ];
        assert!(choose_port(&ports).is_err());
    }

    fn lines(input: &[u8]) -> Vec<Option<Vec<u8>>> {
        let mut reader = LineReader::new(input);
        let mut out = Vec::new();
        loop {
            match reader.read_line() {
                Ok(ReadOutcome::Line(line)) => out.push(Some(line)),
                Ok(ReadOutcome::Oversized) => out.push(None),
                Ok(ReadOutcome::Nothing) => {}
                Err(_) => return out,
            }
        }
    }

    #[test]
    fn splits_lines_and_strips_crlf() {
        assert_eq!(
            lines(b"a\r\nbc\n\npartial"),
            vec![Some(b"a".to_vec()), Some(b"bc".to_vec())]
        );
    }

    #[test]
    fn drops_oversized_lines_and_recovers() {
        let mut input = vec![b'x'; MAX_LINE_BYTES * 3];
        input.extend_from_slice(b"\nok\n");
        assert_eq!(lines(&input), vec![None, Some(b"ok".to_vec())]);
    }
}
