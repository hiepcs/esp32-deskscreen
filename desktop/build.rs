fn main() {
    slint_build::compile("ui/main.slint").expect("Slint UI compiles");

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
