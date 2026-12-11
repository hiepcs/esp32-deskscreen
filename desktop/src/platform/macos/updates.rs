//! Installing a downloaded update: swap Deskscreen.app for the new one, sign
//! it like install.sh does (so Accessibility stays granted) and restart.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::log;

const IDENTITY: &str = "Deskscreen Local Signing";
const BUNDLE_ID: &str = "dev.buihie.deskscreen";

fn run(command: &mut Command) -> Result<(), String> {
    let output = command
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
    }
}

/// The .app this process runs from.
pub fn running_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    exe.ancestors()
        .find(|p| p.extension().is_some_and(|e| e == "app"))
        .map(Path::to_path_buf)
}

fn keychain() -> PathBuf {
    super::home().join("Library/Keychains/login.keychain-db")
}

fn has_identity() -> bool {
    Command::new("/usr/bin/security")
        .args(["find-identity", "-p", "codesigning"])
        .arg(keychain())
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains(&format!("\"{IDENTITY}\"")))
}

/// The certificate install.sh makes, if it isn't there yet.
fn ensure_identity(work: &Path) -> Result<(), String> {
    if has_identity() {
        return Ok(());
    }
    let key = work.join("key.pem");
    let cert = work.join("cert.pem");
    let p12 = work.join("id.p12");
    run(Command::new("/usr/bin/openssl")
        .args([
            "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "3650",
        ])
        .arg("-subj")
        .arg(format!("/CN={IDENTITY}"))
        .arg("-keyout")
        .arg(&key)
        .arg("-out")
        .arg(&cert)
        .args([
            "-addext",
            "keyUsage=critical,digitalSignature",
            "-addext",
            "extendedKeyUsage=critical,codeSigning",
            "-addext",
            "basicConstraints=critical,CA:false",
        ]))?;
    run(Command::new("/usr/bin/openssl")
        .args(["pkcs12", "-export", "-inkey"])
        .arg(&key)
        .arg("-in")
        .arg(&cert)
        .args(["-name", IDENTITY, "-passout", "pass:deskscreen", "-out"])
        .arg(&p12))?;
    run(Command::new("/usr/bin/security")
        .arg("import")
        .arg(&p12)
        .arg("-k")
        .arg(keychain())
        .args(["-P", "deskscreen", "-T", "/usr/bin/codesign"]))
}

fn sign(app: &Path, work: &Path) {
    let signed = ensure_identity(work).and_then(|()| {
        run(Command::new("/usr/bin/codesign")
            .args(["--force", "--sign", IDENTITY, "--identifier", BUNDLE_ID])
            .arg(app))
    });
    if let Err(error) = signed {
        log!("update: signing with \"{IDENTITY}\" failed ({error}); signing ad hoc");
        let _ = run(Command::new("/usr/bin/codesign")
            .args(["--force", "--sign", "-", "--identifier", BUNDLE_ID])
            .arg(app));
    }
}

unsafe extern "C" {
    #[link_name = "getuid"]
    fn libc_getuid() -> u32;
}

/// Installs the downloaded `Deskscreen-macos.zip` over the running app and
/// arranges for the new version to start once this one exits. Returns the
/// exit code this process should leave with.
pub fn install_update(zip: &Path) -> Result<i32, String> {
    let bundle = running_bundle().ok_or("Deskscreen isn't running from Deskscreen.app")?;
    let work = zip.parent().ok_or("no staging folder")?.join("install");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    run(Command::new("/usr/bin/ditto")
        .args(["-x", "-k"])
        .arg(zip)
        .arg(&work))?;
    let new = work.join("Deskscreen.app");
    if !new.join("Contents/MacOS/Deskscreen").exists() {
        return Err("the download doesn't contain Deskscreen.app".into());
    }
    let _ = run(Command::new("/usr/bin/xattr")
        .args(["-dr", "com.apple.quarantine"])
        .arg(&new));
    sign(&new, &work);

    // Swap the bundles, keeping the old one until the new one is in place.
    let old = work.join("previous.app");
    std::fs::rename(&bundle, &old)
        .map_err(|e| format!("can't replace {}: {e}", bundle.display()))?;
    if let Err(error) = std::fs::rename(&new, &bundle) {
        let _ = std::fs::rename(&old, &bundle);
        return Err(format!("can't put the new version in place: {error}"));
    }
    log!("update: installed {}", bundle.display());

    // Start the new version after this one has gone. Under the login item,
    // leaving with a failure code makes launchd start it again (KeepAlive);
    // a helper wouldn't survive, launchd ends the job's processes with it.
    if launched_by_agent() {
        return Ok(75); // EX_TEMPFAIL
    }
    // Opened from Finder: a helper in its own process group opens it again.
    use std::os::unix::process::CommandExt;
    Command::new("/bin/sh")
        .args([
            "-c",
            &format!(
                "sleep 1; /usr/bin/open -g {:?} --args --background",
                bundle.display().to_string()
            ),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(0)
}

/// This process is the login item's (launchd sets XPC_SERVICE_NAME to its label).
fn launched_by_agent() -> bool {
    std::env::var("XPC_SERVICE_NAME").is_ok_and(|name| name == super::LABEL) || agent_pid_is_us()
}

fn agent_pid_is_us() -> bool {
    let uid = unsafe { libc_getuid() };
    Command::new("/bin/launchctl")
        .arg("print")
        .arg(format!("gui/{uid}/{}", super::LABEL))
        .output()
        .is_ok_and(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .any(|l| l.trim() == format!("pid = {}", std::process::id()))
        })
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceSecondsSinceLastEventType(state: i32, event_type: u32) -> f64;
}

/// Seconds since the last keyboard / mouse input.
pub fn idle_seconds() -> u64 {
    // kCGEventSourceStateCombinedSessionState, kCGAnyInputEventType
    let secs = unsafe { CGEventSourceSecondsSinceLastEventType(0, u32::MAX) };
    if secs.is_finite() && secs > 0.0 {
        secs as u64
    } else {
        0
    }
}
