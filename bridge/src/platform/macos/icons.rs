//! App icons, rendered by NSWorkspace through `osascript` (JXA).

use std::process::Command;

use image::RgbaImage;

const RENDER_SCRIPT: &str = r#"
function run(argv) {
  ObjC.import('AppKit');
  const target = argv[0], out = argv[1], size = 128;
  const ws = $.NSWorkspace.sharedWorkspace;
  let path = target;
  if (!target.endsWith('.app')) {
    const found = ws.fullPathForApplication(target);
    if (!found || found.isNil()) return 'notfound';
    path = found.js;
  }
  if (!$.NSFileManager.defaultManager.fileExistsAtPath(path)) return 'notfound';
  const img = ws.iconForFile(path);
  const rep = $.NSBitmapImageRep.alloc.initWithBitmapDataPlanesPixelsWidePixelsHighBitsPerSampleSamplesPerPixelHasAlphaIsPlanarColorSpaceNameBytesPerRowBitsPerPixel(
    null, size, size, 8, 4, true, false, $.NSDeviceRGBColorSpace, 0, 0);
  $.NSGraphicsContext.saveGraphicsState;
  $.NSGraphicsContext.setCurrentContext($.NSGraphicsContext.graphicsContextWithBitmapImageRep(rep));
  img.drawInRectFromRectOperationFraction($.NSMakeRect(0, 0, size, size), $.NSZeroRect, $.NSCompositingOperationCopy, 1);
  $.NSGraphicsContext.restoreGraphicsState;
  const png = rep.representationUsingTypeProperties($.NSBitmapImageFileTypePNG, $());
  return png.writeToFileAtomically($(out), true) ? 'ok' : 'failed';
}
"#;

/// Asks macOS for the icon of the app an `open` target names (an app name or
/// an .app path). `None` if it isn't an app.
pub fn app_icon(target: &str) -> Option<RgbaImage> {
    let target = target.trim();
    if target.is_empty() || target.contains("://") {
        return None;
    }
    let expanded = match (target.strip_prefix("~/"), std::env::var("HOME")) {
        (Some(rest), Ok(home)) => format!("{home}/{rest}"),
        _ => target.to_owned(),
    };
    if expanded.starts_with('/') && !expanded.ends_with(".app") {
        return None; // a folder or file, not an app
    }
    // Unique per render: several icons render at once on separate threads.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let out = std::env::temp_dir().join(format!("deskscreen-icon-{}-{n}.png", std::process::id()));
    let status = Command::new("/usr/bin/osascript")
        .args(["-l", "JavaScript", "-e", RENDER_SCRIPT, &expanded])
        .arg(&out)
        .output()
        .ok()?;
    let rendered = String::from_utf8_lossy(&status.stdout).trim() == "ok";
    let image = rendered.then(|| image::open(&out).ok()).flatten();
    let _ = std::fs::remove_file(&out);
    Some(image?.to_rgba8())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_and_folders_are_not_apps() {
        assert!(app_icon("https://example.com").is_none());
        assert!(app_icon("~/Downloads").is_none());
        assert!(app_icon("").is_none());
    }

    #[test]
    fn renders_a_system_app_and_parallel_renders_dont_mix() {
        let apps = [
            "/System/Applications/Calculator.app",
            "/System/Applications/Notes.app",
        ];
        let handles: Vec<_> = apps
            .into_iter()
            .map(|app| std::thread::spawn(move || app_icon(app).expect("icon")))
            .collect();
        let icons: Vec<RgbaImage> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        assert_eq!(icons[0].dimensions(), (128, 128));
        assert_ne!(icons[0].as_raw(), icons[1].as_raw());
        assert!(app_icon("No Such App Anywhere").is_none());
    }
}
