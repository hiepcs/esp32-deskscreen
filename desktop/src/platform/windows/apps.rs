//! Apps and windows: opening things, finding a running app's window, focus,
//! and app icons.

use std::path::{Path, PathBuf};

use image::RgbaImage;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, SIZE};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits,
    GetObjectW, HBITMAP, HGDIOBJ, ReleaseDC,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
    ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GWL_EXSTYLE, GetForegroundWindow, GetWindow, GetWindowLongW,
    GetWindowTextLengthW, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible,
    SW_RESTORE, SW_SHOWNORMAL, SetForegroundWindow, ShowWindow, WS_EX_TOOLWINDOW,
};
use windows::core::{BOOL, HSTRING, PCWSTR, PWSTR};

use crate::log;

fn wide(text: &str) -> HSTRING {
    HSTRING::from(text)
}

/// `~\…` and `%VAR%` expanded.
pub fn expand(target: &str) -> String {
    let mut out = target.trim().to_owned();
    if let Some(rest) = out.strip_prefix("~\\").or_else(|| out.strip_prefix("~/"))
        && let Some(home) = std::env::var_os("USERPROFILE")
    {
        out = format!("{}\\{rest}", home.to_string_lossy());
    }
    while let Some(start) = out.find('%') {
        let Some(len) = out[start + 1..].find('%') else {
            break;
        };
        let name = &out[start + 1..start + 1 + len];
        let Some(value) = std::env::var_os(name) else {
            break;
        };
        out = format!(
            "{}{}{}",
            &out[..start],
            value.to_string_lossy(),
            &out[start + 2 + len..]
        );
    }
    out
}

/// `https://…`, `mailto:…`, `ms-teams:`, `zoommtg://…` (but not `C:\…`).
pub fn is_uri(target: &str) -> bool {
    let Some((scheme, _)) = target.split_once(':') else {
        return false;
    };
    scheme.len() > 1
        && scheme
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// The name a target is known by: `C:\…\Zoom.exe` → `zoom`, `Slack` → `slack`.
pub fn app_stem(target: &str) -> String {
    let t = target.trim().trim_end_matches(['\\', '/']);
    let file = t.rsplit(['\\', '/']).next().unwrap_or(t);
    let stem = match file.rsplit_once('.') {
        Some((stem, ext))
            if ["exe", "lnk", "url", "appref-ms"].contains(&ext.to_ascii_lowercase().as_str()) =>
        {
            stem
        }
        _ => file,
    };
    stem.to_lowercase()
}

/// Visible top-level app windows, front to back, with their process ids.
fn app_windows() -> Vec<(HWND, u32)> {
    unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: lparam is the &mut Vec passed below, alive for EnumWindows.
        unsafe {
            let list = &mut *(lparam.0 as *mut Vec<(HWND, u32)>);
            let tool = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0;
            let owned = GetWindow(hwnd, GW_OWNER).is_ok_and(|owner| !owner.is_invalid());
            if IsWindowVisible(hwnd).as_bool() && !tool && !owned && GetWindowTextLengthW(hwnd) > 0
            {
                let mut pid = 0;
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                list.push((hwnd, pid));
            }
            BOOL(1)
        }
    }
    let mut list: Vec<(HWND, u32)> = Vec::new();
    // SAFETY: the callback only touches `list`.
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut list as *mut _ as isize));
    }
    list
}

/// The executable of a process.
pub fn process_path(pid: u32) -> Option<PathBuf> {
    // SAFETY: the handle is closed below; the buffer outlives the call.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = [0u16; 1024];
        let mut len = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        ok.ok()?;
        Some(PathBuf::from(String::from_utf16_lossy(
            &buffer[..len as usize],
        )))
    }
}

/// The front-most window of a running app, by name or path (`zoom`, `C:\…\Zoom.exe`).
fn find_window(target: &str) -> Option<HWND> {
    let stem = app_stem(target);
    if stem.is_empty() {
        return None;
    }
    app_windows().into_iter().find_map(|(hwnd, pid)| {
        let path = process_path(pid)?;
        (app_stem(&path.to_string_lossy()) == stem).then_some(hwnd)
    })
}

/// Brings a window to the front (Windows only allows that right after input,
/// hence the Alt tap).
fn focus(hwnd: HWND) -> bool {
    // SAFETY: plain window calls on a handle that may have gone stale (they fail).
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return false;
        }
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        super::input::tap_alt();
        SetForegroundWindow(hwnd).as_bool()
    }
}

fn start_menu_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(appdata) = std::env::var_os("APPDATA") {
        dirs.push(PathBuf::from(appdata).join(r"Microsoft\Windows\Start Menu\Programs"));
    }
    if let Some(data) = std::env::var_os("ProgramData") {
        dirs.push(PathBuf::from(data).join(r"Microsoft\Windows\Start Menu\Programs"));
    }
    dirs
}

fn shortcuts_in(dir: &Path, depth: u8, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if depth > 0 {
                shortcuts_in(&path, depth - 1, out);
            }
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
        {
            out.push(path);
        }
    }
}

/// Start menu shortcuts, for the app picker and for opening apps by name.
pub fn start_menu_shortcuts() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for dir in start_menu_dirs() {
        shortcuts_in(&dir, 3, &mut out);
    }
    out
}

/// An app name → its Start menu shortcut (exact name first, then a prefix).
pub fn resolve_app(name: &str) -> Option<PathBuf> {
    let stem = app_stem(name);
    if stem.is_empty() {
        return None;
    }
    let shortcuts = start_menu_shortcuts();
    let name_of = |p: &PathBuf| {
        p.file_stem()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    };
    shortcuts
        .iter()
        .find(|p| name_of(p) == stem)
        .or_else(|| shortcuts.iter().find(|p| name_of(p).starts_with(&stem)))
        .cloned()
}

fn shell_execute(file: &str) -> bool {
    // SAFETY: the strings outlive the call.
    let result = unsafe {
        ShellExecuteW(
            None,
            &wide("open"),
            &wide(file),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    let ok = result.0 as isize > 32;
    if !ok {
        log!("open {file}: failed ({})", result.0 as isize);
    }
    ok
}

/// Opens a URL, file, folder or app. An app that's already running is
/// brought to the front instead of started again.
pub fn open(target: &str) -> bool {
    let target = expand(target);
    if target.is_empty() {
        return false;
    }
    if is_uri(&target) {
        return shell_execute(&target);
    }
    let path = Path::new(&target);
    let app_like = !path.exists()
        || path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("exe") || e.eq_ignore_ascii_case("lnk"));
    if app_like && let Some(hwnd) = find_window(&target) {
        return focus(hwnd);
    }
    if path.exists() {
        return shell_execute(&target);
    }
    match resolve_app(&target) {
        Some(shortcut) => shell_execute(&shortcut.to_string_lossy()),
        // Names Windows knows itself ("notepad", "chrome").
        None => shell_execute(&target),
    }
}

/// The window in front, to return to later.
pub fn frontmost_app() -> Option<String> {
    // SAFETY: no arguments.
    let hwnd = unsafe { GetForegroundWindow() };
    (!hwnd.is_invalid()).then(|| format!("hwnd:{}", hwnd.0 as isize))
}

pub fn activate_app(id: &str) {
    if let Some(value) = id
        .strip_prefix("hwnd:")
        .and_then(|v| v.parse::<isize>().ok())
    {
        focus(HWND(value as *mut core::ffi::c_void));
    }
}

/// The file an app target stands for (for its icon).
fn icon_file(target: &str) -> Option<PathBuf> {
    let target = expand(target);
    if target.is_empty() || is_uri(&target) {
        return None;
    }
    let path = PathBuf::from(&target);
    if path.exists() {
        return Some(path);
    }
    resolve_app(&target).or_else(|| {
        let stem = app_stem(&target);
        app_windows().into_iter().find_map(|(_, pid)| {
            let path = process_path(pid)?;
            (app_stem(&path.to_string_lossy()) == stem).then_some(path)
        })
    })
}

/// The shell's icon for an app (128 px).
pub fn app_icon(target: &str) -> Option<RgbaImage> {
    let file = icon_file(target)?;
    super::com_init();
    // SAFETY: COM + GDI calls; the bitmap is deleted below.
    unsafe {
        let factory: IShellItemImageFactory =
            SHCreateItemFromParsingName(&wide(&file.to_string_lossy()), None).ok()?;
        let bitmap = factory
            .GetImage(
                SIZE { cx: 128, cy: 128 },
                SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK,
            )
            .ok()?;
        let image = bitmap_to_rgba(bitmap);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        image
    }
}

/// A 32-bit (premultiplied) bitmap → straight RGBA.
unsafe fn bitmap_to_rgba(bitmap: HBITMAP) -> Option<RgbaImage> {
    // SAFETY: the caller owns `bitmap`; buffers are sized from its header.
    unsafe {
        let mut info = BITMAP::default();
        if GetObjectW(
            HGDIOBJ(bitmap.0),
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut info as *mut _ as *mut _),
        ) == 0
        {
            return None;
        }
        let (width, height) = (info.bmWidth, info.bmHeight.abs());
        let mut header = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // top-down rows
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u8; (width * height * 4) as usize];
        let dc = GetDC(None);
        let rows = GetDIBits(
            dc,
            bitmap,
            0,
            height as u32,
            Some(pixels.as_mut_ptr().cast()),
            &mut header,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, dc);
        if rows == 0 {
            return None;
        }
        let has_alpha = pixels.chunks_exact(4).any(|p| p[3] != 0);
        for p in pixels.chunks_exact_mut(4) {
            let (b, g, r, a) = (p[0], p[1], p[2], if has_alpha { p[3] } else { 255 });
            let unpremultiply = |c: u8| {
                if a == 0 {
                    0
                } else {
                    ((u32::from(c) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8
                }
            };
            p.copy_from_slice(&[unpremultiply(r), unpremultiply(g), unpremultiply(b), a]);
        }
        RgbaImage::from_raw(width as u32, height as u32, pixels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_uris_from_paths() {
        assert!(is_uri("https://example.com"));
        assert!(is_uri("ms-teams:"));
        assert!(is_uri("zoommtg://zoom.us/join"));
        assert!(!is_uri(r"C:\Program Files\Zoom\Zoom.exe"));
        assert!(!is_uri("Slack"));
    }

    #[test]
    fn app_names_from_targets() {
        assert_eq!(app_stem(r"C:\Program Files\Zoom\bin\Zoom.exe"), "zoom");
        assert_eq!(app_stem(r"C:\Users\me\Desktop\Slack.lnk"), "slack");
        assert_eq!(app_stem("Visual Studio Code"), "visual studio code");
        assert_eq!(app_stem("notepad"), "notepad");
    }

    #[test]
    fn expands_home_and_variables() {
        // SAFETY: test-only, single-threaded use of this variable.
        unsafe { std::env::set_var("DESKSCREEN_TEST_DIR", r"C:\x") };
        assert_eq!(expand(r"%DESKSCREEN_TEST_DIR%\y"), r"C:\x\y");
    }
}
