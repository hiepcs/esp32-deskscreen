//! Start at login: a value under HKCU\…\Run that opens Deskscreen in the
//! background (tray only).

use std::io;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;

use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_SZ, RRF_RT_REG_SZ, RegCloseKey, RegDeleteKeyValueW,
    RegGetValueW, RegOpenKeyExW, RegSetValueExW,
};
use windows::core::HSTRING;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE: &str = "Deskscreen";

/// `"C:\…\Deskscreen.exe" --background`
pub fn command_line(exe: &std::path::Path) -> String {
    format!("\"{}\" --background", exe.display())
}

fn read_value() -> Option<String> {
    let mut buffer = [0u16; 1024];
    let mut size = (buffer.len() * 2) as u32;
    // SAFETY: the buffer and its size in bytes are passed together.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(RUN_KEY),
            &HSTRING::from(VALUE),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
        .ok()
        .ok()?;
    }
    let chars = (size as usize / 2).saturating_sub(1);
    Some(String::from_utf16_lossy(&buffer[..chars]))
}

fn write_value(data: &str) -> io::Result<()> {
    let wide: Vec<u16> = data.encode_utf16().chain([0]).collect();
    // SAFETY: the key is closed below; the data outlives the call.
    unsafe {
        let mut key = HKEY::default();
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(RUN_KEY),
            None,
            KEY_SET_VALUE,
            &mut key,
        )
        .ok()
        .map_err(io::Error::other)?;
        let bytes = std::slice::from_raw_parts(wide.as_ptr().cast::<u8>(), wide.len() * 2);
        let result = RegSetValueExW(key, &HSTRING::from(VALUE), None, REG_SZ, Some(bytes));
        let _ = RegCloseKey(key);
        result.ok().map_err(io::Error::other)
    }
}

fn delete_value() -> io::Result<()> {
    // SAFETY: plain registry call.
    let result = unsafe {
        RegDeleteKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(RUN_KEY),
            &HSTRING::from(VALUE),
        )
    };
    // ERROR_FILE_NOT_FOUND: already gone.
    if result.is_ok() || result.0 == 2 {
        Ok(())
    } else {
        Err(io::Error::other(result.to_hresult().message()))
    }
}

pub fn starts_at_login() -> bool {
    std::env::current_exe()
        .is_ok_and(|exe| read_value().is_some_and(|v| v.eq_ignore_ascii_case(&command_line(&exe))))
}

pub fn set_starts_at_login(on: bool) -> io::Result<()> {
    if on {
        write_value(&command_line(&std::env::current_exe()?))
    } else {
        delete_value()
    }
}

/// Starts at login, and starts now in the background.
pub fn install_service() -> io::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    set_starts_at_login(true)?;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    Command::new(&exe)
        .arg("--background")
        .creation_flags(DETACHED_PROCESS)
        .spawn()?;
    Ok(super::log_file())
}

pub fn uninstall_service() -> io::Result<()> {
    delete_value()
}

#[cfg(test)]
mod tests {
    #[test]
    fn quotes_the_program() {
        assert_eq!(
            super::command_line(std::path::Path::new(
                r"C:\Program Files\Deskscreen\Deskscreen.exe"
            )),
            r#""C:\Program Files\Deskscreen\Deskscreen.exe" --background"#
        );
    }
}
