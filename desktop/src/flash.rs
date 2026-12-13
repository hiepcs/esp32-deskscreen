//! Updating the screen's firmware over USB (espflash), with the firmware that
//! was built into this app (see build.rs).

use std::borrow::Cow;
use std::sync::{Arc, Mutex};

use espflash::connection::{Connection, ResetAfterOperation, ResetBeforeOperation};
use espflash::flasher::Flasher;
use espflash::image_format::Segment;
use espflash::target::{Chip, ProgressCallbacks};
use serialport::{FlowControl, SerialPortType, UsbPortInfo};

/// The firmware images, flashed at the ESP32-S3 Arduino layout's addresses.
const BOOTLOADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/bootloader.bin"));
const PARTITIONS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/partitions.bin"));
const BOOT_APP0: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/boot_app0.bin"));
const APP: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/firmware.bin"));
/// Waveshare ESP32-P4-86-Panel, merged images written at 0x0: chips before
/// revision 3 and from revision 3 need different builds.
const P4_86: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/p4-86.bin"));
const P4_86_R3: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/p4-86-r3.bin"));

/// The firmware version built into this app ("" when built without it).
pub const BUNDLED_VERSION: &str = env!("DESKSCREEN_FIRMWARE_VERSION");

pub fn bundled() -> bool {
    (!APP.is_empty() || !P4_86.is_empty() || !P4_86_R3.is_empty())
        && !BUNDLED_VERSION.is_empty()
}

/// A firmware image dropped into `<support dir>/firmware/` replaces the
/// bundled one (for trying a firmware build without rebuilding the app).
fn image_override(name: &str, bundled: &'static [u8]) -> &'static [u8] {
    let path = crate::platform::support_dir().join("firmware").join(name);
    match std::fs::read(&path) {
        Ok(data) if !data.is_empty() => {
            crate::log!("screen update: using {}", path.display());
            Box::leak(data.into_boxed_slice())
        }
        _ => bundled,
    }
}

/// The images for the chip found on the screen, by chip and revision.
fn images_for(chip: Chip, major_revision: u32) -> Result<Vec<Segment<'static>>, String> {
    let images: Vec<(u32, &'static [u8])> = match chip {
        Chip::Esp32s3 => vec![
            (0x0, BOOTLOADER),
            (0x8000, PARTITIONS),
            (0xE000, BOOT_APP0),
            (0x1_0000, APP),
        ],
        Chip::Esp32p4 if major_revision >= 3 => vec![(0x0, image_override("p4-86-r3.bin", P4_86_R3))],
        Chip::Esp32p4 => vec![(0x0, image_override("p4-86.bin", P4_86))],
        other => return Err(format!("this screen's chip ({other}) isn't supported")),
    };
    if images.iter().any(|(_, data)| data.is_empty()) {
        return Err(format!(
            "this build of Deskscreen has no firmware for this screen ({chip}, revision {major_revision})"
        ));
    }
    Ok(images
        .into_iter()
        .map(|(addr, data)| Segment {
            addr,
            data: Cow::Borrowed(data),
        })
        .collect())
}

/// `0.2.0` < `0.3.0`; anything unparsable counts as older.
pub fn is_older(device: &str, bundled: &str) -> bool {
    let parse = |v: &str| -> Option<Vec<u32>> {
        v.trim()
            .trim_start_matches('v')
            .split('.')
            .map(|p| p.parse().ok())
            .collect()
    };
    match (parse(device), parse(bundled)) {
        (Some(d), Some(b)) => d < b,
        (None, Some(_)) => true,
        _ => false,
    }
}

/// Whether the screen should be offered an update.
pub fn update_available(device_firmware: &str) -> bool {
    bundled() && is_older(device_firmware, BUNDLED_VERSION)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Progress {
    Connecting,
    /// 0.0–1.0 over all the images.
    Writing(f32),
    Restarting,
    Done,
    Failed(String),
}

pub type Shared = Arc<Mutex<Option<Progress>>>;

struct Reporter {
    shared: Shared,
    /// Sizes of the images, in the order they are written.
    sizes: Vec<usize>,
    /// Bytes of the images already written, and the total.
    done_before: usize,
    total: usize,
    current_total: usize,
}

impl Reporter {
    fn set(&self, progress: Progress) {
        *self.shared.lock().unwrap_or_else(|p| p.into_inner()) = Some(progress);
    }
}

impl ProgressCallbacks for Reporter {
    fn init(&mut self, _addr: u32, total: usize) {
        self.current_total = total;
    }

    fn update(&mut self, current: usize) {
        // `current` counts compressed blocks; scale it to this image's share.
        let share = if self.current_total == 0 {
            0.0
        } else {
            current as f32 / self.current_total as f32
        };
        let image = self.segment_size();
        let done = self.done_before as f32 + share * image as f32;
        self.set(Progress::Writing((done / self.total as f32).min(1.0)));
    }

    fn verifying(&mut self) {}

    fn finish(&mut self, _skipped: bool) {
        self.done_before += self.segment_size();
        self.set(Progress::Writing(
            (self.done_before as f32 / self.total as f32).min(1.0),
        ));
    }
}

impl Reporter {
    fn segment_size(&self) -> usize {
        // Images go in order; the next unfinished one is the current one.
        let mut sum = 0;
        for &size in &self.sizes {
            if self.done_before < sum + size {
                return size;
            }
            sum += size;
        }
        0
    }
}

fn usb_info(port: &str) -> UsbPortInfo {
    serialport::available_ports()
        .ok()
        .and_then(|ports| ports.into_iter().find(|p| p.port_name == port))
        .and_then(|p| match p.port_type {
            SerialPortType::UsbPort(info) => Some(info),
            _ => None,
        })
        .unwrap_or(UsbPortInfo {
            vid: 0,
            pid: 0,
            serial_number: None,
            manufacturer: None,
            product: None,
        })
}

/// Writes the bundled firmware to the screen on `port` (which nothing else
/// may have open) and restarts it. Reports through `shared`.
pub fn flash(port: &str, shared: &Shared) -> Result<(), String> {
    if !bundled() {
        return Err("this build of Deskscreen has no firmware inside".into());
    }
    let set = |progress| *shared.lock().unwrap_or_else(|p| p.into_inner()) = Some(progress);
    set(Progress::Connecting);
    let serial = serialport::new(port, 115_200)
        .flow_control(FlowControl::None)
        .open_native()
        .map_err(|e| format!("couldn't open {port}: {e}"))?;
    let connection = Connection::new(
        serial,
        usb_info(port),
        ResetAfterOperation::HardReset,
        ResetBeforeOperation::DefaultReset,
        115_200,
    );
    // Which screen this is follows from its chip (ESP32-S3: Guition 4848S040,
    // ESP32-P4: Waveshare 86 Panel).
    let mut flasher = Flasher::connect(connection, true, true, true, None, None)
        .map_err(|e| format!("couldn't reach the screen's bootloader: {e}"))?;
    let chip = flasher.chip();
    let major_revision = chip.major_version(flasher.connection()).unwrap_or(0);
    crate::log!("screen update: {chip}, revision {major_revision}");
    let segments = images_for(chip, major_revision)?;
    let mut reporter = Reporter {
        shared: shared.clone(),
        sizes: segments.iter().map(|s| s.data.len()).collect(),
        done_before: 0,
        total: segments.iter().map(|s| s.data.len()).sum(),
        current_total: 0,
    };
    flasher
        .write_bins_to_flash(&segments, &mut reporter)
        .map_err(|e| format!("writing failed: {e}"))?;
    reporter.set(Progress::Restarting);
    flasher
        .connection()
        .reset_after(true, chip)
        .map_err(|e| format!("couldn't restart the screen: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions() {
        assert!(is_older("0.2.0", "0.3.0"));
        assert!(is_older("0.9.9", "0.10.0"));
        assert!(!is_older("0.3.0", "0.3.0"));
        assert!(!is_older("0.4.0", "0.3.0"));
        assert!(is_older("dev", "0.3.0"));
        assert!(!is_older("0.3.0", ""));
    }
}
