# deskscreen

A desk display for your Mac or Windows PC, on a 4" square ESP32 touch screen
(see [Supported screens](#supported-screens)).
The screen is a set of pages you swipe between, in this order (change it in
`kPages` in `firmware/src/main.cpp`):

- **Quick actions**: a 3×3 grid of buttons that act on the Mac (Stream Deck style):
  **folders** of more buttons (nested; slot 1 is Back, hold it for the top grid),
  **hotkeys** (record a shortcut, optionally sent to a chosen app),
  **multi-actions** (steps in order, with waits), **Mic mute** for the whole Mac or just one call app (Slack huddle, Zoom, Teams,
  Chime, or any app + shortcut; the state is read from the app's window), **live values** (a command's
  output shown large, refreshed every N s), **custom images and emoji**, opening
  an app (pick it in the app; the button can show the app's real icon), a URL or folder, mic mute (shows state), lock, display
  sleep, play/pause (shows ⏸ while playing), next track, the focus timer
  (jumps to the Focus page), a Shortcut, or a shell command. ✓ / ✗ shows
  whether it worked.
- **Focus**: a Pomodoro timer (25/5, a long break after 4 rounds, 15/25/50
  choices) that runs on the screen. The Mac notifies you when a session or a
  break ends, counts sessions per day, and can run one of your Shortcuts when
  focus starts/resumes and another when it pauses/ends/stops (chosen in the app).
- **Music**: what's playing on the Mac (Octave, Music, Spotify, a browser…),
  with album art, progress, previous / play-pause / next and system volume.
- **Settings**: brightness (and dimmer at night), flip the screen 180°, the
  screensaver (a clock or your photos when idle), how to change pages and which
  conditions turn the screen off. Saved on the board.

**Deskscreen** (one app, in the menu bar as a 3×3 grid of dots) feeds the
screen and configures it all: the button grid (icons, labels, colours, what
they run, order; **+** adds a button), timer lengths, the screen settings and
its status. Changes reach the screen immediately. Closing the window keeps it
running in the menu bar; quit it from there. It starts at login.

```
firmware/   ESP32 firmware (PlatformIO, LVGL 8.4): page shell and pages
desktop/    Deskscreen, the computer side (Rust + Slint UI): Now Playing, actions,
            config, window and tray; platform code in src/platform/{macos,windows}
assets/     Material Symbols icon subset and key names shared by both
protocol/   newline-JSON serial protocol + shared fixtures
docs/       hardware notes and qualification records
```

## Supported screens

| Screen | Chip | Panel | USB to the computer | Status |
| --- | --- | --- | --- | --- |
| Guition ESP32-S3-4848S040 | ESP32-S3 | 4", 480×480, ST7701 RGB, GT911 touch | CH340 or CH343 | Supported (the original board) |
| Waveshare ESP32-P4-86-Panel-ETH-2RO | ESP32-P4 | 4", 720×720, ST7703 MIPI-DSI, GT911 touch | CH343 | Supported (tested on a rev 1 chip) |
| Waveshare ESP32-P4-WIFI6-Touch-LCD-4B | ESP32-P4 | same main board as the ETH-2RO | CH343 | Should work, not tested |

*Update screen* recognises the board from its chip and writes the matching
firmware. ESP32-P4 chips before revision 3 and from revision 3 need
different builds; both are included and picked by the chip's revision (rev 3
is built but not yet tried on hardware). On the P4 panel the pages are drawn
at 480×480 and scaled 1.5× for now.

Use the USB-C port that carries data: boards with two USB-C ports have one
for power only, and nothing shows up on the computer with that one.

## Install

You need one of the [supported screens](#supported-screens) on a **data** USB cable.

**Mac** (Terminal):

```sh
curl -fsSL https://github.com/hiepcs/esp32-deskscreen/releases/latest/download/install.sh | bash
```

**Windows** (PowerShell):

```powershell
irm https://github.com/hiepcs/esp32-deskscreen/releases/latest/download/install.ps1 | iex
```

Or download from [Releases](https://github.com/hiepcs/esp32-deskscreen/releases):
`Deskscreen-X.dmg` (drag to Applications, then right-click → Open the first
time) or `Deskscreen-Setup.exe` (SmartScreen: *More info → Run anyway*; the
builds aren't signed by Apple or Microsoft). Then **update the screen** from the
app: Status → *Update screen* (about a minute over USB; the app also offers it
when the screen's firmware is older). Windows may need the WCH driver (CH341SER for a
CH340, CH343SER for a CH343) if the screen doesn't show up as a COM port. The app tells you when a newer
release is out and, with *Check for updates* on (Status page), downloads it
in the background and offers **Restart now** (or installs it by itself while
the computer is locked or idle, with *Install automatically*; that also updates
the screen while it shows the screensaver). Downloads are checked against the
release's `SHA256SUMS` before installing.

On Windows, Shortcuts buttons aren't available (use a command: PowerShell),
and call-app mute sends the app's shortcut without showing whether you're muted.

### From source (Mac)

```sh
git clone https://github.com/hiepcs/esp32-deskscreen.git
cd esp32-deskscreen
scripts/setup.sh
```

`scripts/setup.sh` does everything:

1. **Checks the tools** (`scripts/check.sh`) and tells you how to install any
   that are missing: Homebrew, `media-control` (`brew install media-control`),
   Xcode Command Line Tools, Rust, PlatformIO and Python 3.
2. **Flashes the screen** (`scripts/flash.sh`): finds its USB port by itself and
   pauses Deskscreen while flashing (it keeps the port open). About a
   minute; skipped if no screen is plugged in.
3. **Installs Deskscreen** (`scripts/install.sh`): builds the firmware and
   **Deskscreen.app** (which carries the firmware for *Update screen*), signs
   it, puts it in `~/Applications`, starts it and makes it start at login
   (switch that off on its Status page).

Then click the dots in the menu bar (or open Deskscreen from Spotlight) to set
up your buttons. For hotkey buttons and call-app mute, grant Accessibility
once: Deskscreen → Status → *Grant Accessibility…*, then switch on
**Deskscreen** in System Settings → Privacy & Security → Accessibility. The
app is signed with a local certificate (made once by `scripts/signing.sh
setup`), so the permission survives updates.

### Updating

```sh
git pull
scripts/flash.sh      # only if firmware/ changed
scripts/install.sh    # rebuilds and restarts Deskscreen
```

### Uninstalling

Mac:

```sh
scripts/uninstall.sh          # the app and its login item; keeps your configuration
scripts/uninstall.sh --all    # also config, images, stats and logs
```

Windows: Settings → Apps → Deskscreen → Uninstall (keeps `%APPDATA%\deskscreen`).

Logs: `~/Library/Logs/deskscreen/deskscreen.log` (Windows:
`%APPDATA%\deskscreen\logs\deskscreen.log`). Configuration:
`~/Library/Application Support/deskscreen/config.toml` (Windows:
`%APPDATA%\deskscreen\config.toml`).

### Making a release

Bump `version` in `desktop/Cargo.toml` (and `kFirmwareVersion` in
`firmware/src/main.cpp` if the firmware changed), commit, then:

```sh
git tag v0.3.0 && git push origin v0.3.0
```

GitHub Actions (`.github/workflows/release.yml`) builds the firmware, the Mac
app (Apple Silicon + Intel, `.dmg` and zip) and the Windows installer, and
publishes them with `install.sh` / `install.ps1` as a Release. Every push to
`main` also builds them (`build.yml`); download them from the run's Artifacts.

## Behaviour

- **Idle:** paused for 10 minutes (or nothing playing) → the screensaver: a
  big clock (moving a little each minute) or your photos with a small clock,
  for an hour (or as set), then dark. Add and remove the photos on the app's
  Screen page (they're copied into `screensaver/` next to the config), or
  point it at a folder of yours; one every minute (or as set).
  A tap brings back the page; that tap doesn't press anything.
- **Locked:** while the computer is locked, the screen covers its controls
  ("Computer locked") and the computer ignores presses, so nobody can use the
  buttons at an empty desk. The screensaver and alerts still show. Switch it
  off with Settings → *Lock with the computer*.
- **Brightness:** 10–100 % (Settings or the app), and a night level between
  two times (22:00–07:00 at 20 % by default, by the computer's clock).
- **Offline:** no message from the computer for 6 s → "offline" badge, buttons greyed out.
- **Backlight off:** when the computer's display sleeps, or 30 s after
  going offline. Each rule can be switched off in Settings. A touch wakes the
  screen for 30 s; that first touch doesn't press anything.
- **Flip:** the board has no motion sensor (I²C scan finds only the GT911
  touch controller), so turning the screen upside down is a setting.
- **Changing pages:** a quick sideways flick anywhere (always on), plus three
  options in Settings or the app: a **tab bar** of page icons along the bottom
  (pages shrink slightly to make room), **tappable page dots** (when the tab
  bar is off), and **hold anywhere** for a 2×2 page picker. All on by default.
- The screen reopens on the last page you were on.
- Text is reduced to the font's characters: Latin + Vietnamese. Others become `?`.

## Development

`config.toml` is edited by the app; hand edits are picked up within 2 s. Focus
session counts are in `stats.json` and custom button images in `images/` next to it.

```sh
cargo test                          # desktop: protocol, session, controller, config, art, UI helpers…
cargo check --target x86_64-pc-windows-msvc --all-targets   # the Windows build still compiles
cargo run -p deskscreen             # the app from source (quit the installed one first)
cargo run -p deskscreen -- ui-snapshot /tmp/shots   # render each page of the window to PNGs
cd firmware && pio test -e native   # device logic: backlight, art assembly, base64, time
D=~/Applications/Deskscreen.app/Contents/MacOS/Deskscreen
$D snapshot out.png                 # what the panel shows right now (Deskscreen running)
$D tap 240 394                      # simulate a touch (this one is play/pause)
$D swipe 400 200 60 200             # simulate a drag (a flick: next page)
$D hold 240 240                     # simulate a 1 s press (opens the page picker)
```

To add a page: write a `build_<page>(lv_obj_t* tile)` in `firmware/src/main.cpp`,
add it to `kPages`, and give its messages their own `t` prefix (`np.*` is Music).

To add a setting: add a row to `kSettings` (NVS key, title, detail), a field to
`Settings`, and a case in `setting_value()`. Settings are on/off for now.

Read `docs/hardware.md` before touching display or serial settings.

Hardware is behind `firmware/include/board.h`: panel size, drawing, touch,
backlight and the I²C probe. Each board has `include/boards/<board>.h`
(constants) and `src/boards/<board>.cpp` (drivers), picked with
`-DBOARD_<NAME>` in `platformio.ini`. To add a board, copy the Guition pair,
fill it in and add an env; then add its image to `flash.rs` (chosen by chip),
`build.rs` and the firmware job in `.github/workflows/build.yml`.

```sh
cd firmware
pio run -e deskscreen               # Guition ESP32-S3-4848S040
pio run -e p4-86                    # Waveshare ESP32-P4-86-Panel, chip before rev 3
pio run -e p4-86-r3                 # … chip rev 3 (one env per command)
```

To try a P4 build without rebuilding the app, put its
`.pio/build/p4-86/firmware.factory.bin` in `<support dir>/firmware/p4-86.bin`
(or `p4-86-r3.bin`) and use *Update screen*.

Fonts: Be Vietnam Pro (SIL OFL 1.1, `firmware/fonts/src/OFL.txt`), regenerate
with `firmware/fonts/generate.sh`.

## License

MIT, see [LICENSE](LICENSE). Bundled third-party pieces keep their own
licenses: Be Vietnam Pro (SIL OFL 1.1, `firmware/fonts/src/OFL.txt`) and
Material Symbols (Apache 2.0, `assets/icons/LICENSE`). Dependencies (LVGL,
Arduino_GFX, Slint, …) are under their own licenses; Slint is used under its
royalty-free license for desktop apps.
