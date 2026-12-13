use std::path::{Path, PathBuf};

fn main() {
    slint_build::compile("ui/main.slint").expect("Slint UI compiles");
    bundle_firmware();

    // Icon and version info in Deskscreen.exe (needs the Windows SDK's rc.exe,
    // so only when building on Windows).
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") && cfg!(windows) {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("assets/AppIcon.ico");
        resource.set("ProductName", "Deskscreen");
        resource.set("FileDescription", "Deskscreen");
        resource.compile().expect("Windows resources compile");
    }
}

/// Copies the screen's firmware into the build so the app can flash it.
/// From `DESKSCREEN_FIRMWARE_DIR`, or PlatformIO's build folder. Without it
/// the app builds fine, just without "Update screen".
fn bundle_firmware() {
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let dir = std::env::var_os("DESKSCREEN_FIRMWARE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("firmware/.pio/build/deskscreen"));
    let boot_app0 = std::env::var_os("HOME").map(|home| {
        PathBuf::from(home).join(
            ".platformio/packages/framework-arduinoespressif32/tools/partitions/boot_app0.bin",
        )
    });
    let files = [
        ("bootloader.bin", Some(dir.join("bootloader.bin"))),
        ("partitions.bin", Some(dir.join("partitions.bin"))),
        ("firmware.bin", Some(dir.join("firmware.bin"))),
        (
            "boot_app0.bin",
            Some(dir.join("boot_app0.bin"))
                .filter(|p| p.exists())
                .or(boot_app0),
        ),
    ];
    let complete = files
        .iter()
        .all(|(_, path)| path.as_ref().is_some_and(|p| p.exists()));
    for (name, path) in &files {
        let data = match path {
            Some(path) if complete => std::fs::read(path).unwrap(),
            _ => Vec::new(),
        };
        std::fs::write(out.join(name), data).unwrap();
        if let Some(path) = path {
            println!("cargo:rerun-if-changed={}", path.display());
        }
    }
    // Waveshare ESP32-P4-86-Panel: one merged image each for chips before
    // revision 3 and from revision 3 (written at 0x0).
    for (name, env, build) in [
        ("p4-86.bin", "DESKSCREEN_FIRMWARE_P4_86", "p4-86"),
        ("p4-86-r3.bin", "DESKSCREEN_FIRMWARE_P4_86_R3", "p4-86-r3"),
    ] {
        let path = std::env::var_os(env).map(PathBuf::from).unwrap_or_else(|| {
            root.join("firmware/.pio/build")
                .join(build)
                .join("firmware.factory.bin")
        });
        let data = std::fs::read(&path).unwrap_or_default();
        std::fs::write(out.join(name), data).unwrap();
        println!("cargo:rerun-if-changed={}", path.display());
        println!("cargo:rerun-if-env-changed={env}");
    }
    let source = root.join("firmware/src/main.cpp");
    println!("cargo:rerun-if-changed={}", source.display());
    println!("cargo:rerun-if-env-changed=DESKSCREEN_FIRMWARE_DIR");
    let version = if complete {
        std::fs::read_to_string(&source)
            .ok()
            .and_then(|text| {
                let line = text.lines().find(|l| l.contains("kFirmwareVersion ="))?;
                Some(line.split('"').nth(1)?.to_owned())
            })
            .unwrap_or_default()
    } else {
        println!(
            "cargo:warning=no firmware found in {} (build it with `pio run` for Update screen)",
            dir.display()
        );
        String::new()
    };
    println!("cargo:rustc-env=DESKSCREEN_FIRMWARE_VERSION={version}");
}
