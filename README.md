# deskscreen

A desk display for the Mac (Windows is coming), on a Guition ESP32-S3-4848S040 (4", 480×480, touch).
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
- **Settings**: flip the screen 180°, choose how to change pages and which
  conditions turn the screen off, and open the config app on the Mac. Saved on
  the board.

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

## Install

You need the screen (Guition ESP32-S3-4848S040) on a **data** USB cable and a Mac.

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
3. **Installs Deskscreen** (`scripts/install.sh`): builds and signs
   **Deskscreen.app**, puts it in `~/Applications`, starts it and makes it
   start at login (switch that off on its Status page).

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

```sh
scripts/uninstall.sh          # the app and its login item; keeps your configuration
scripts/uninstall.sh --all    # also config, images, stats and logs
```

Logs: `~/Library/Logs/deskscreen/deskscreen.log`. Configuration:
`~/Library/Application Support/deskscreen/config.toml`.

## Behaviour

- **Idle:** paused for 10 minutes (or nothing playing) → "Nothing playing".
- **Offline:** no message from the Mac for 6 s → "offline" badge, buttons greyed out.
- **Backlight off:** when idle, when the Mac's display sleeps, or 30 s after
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

Fonts: Be Vietnam Pro (SIL OFL 1.1, `firmware/fonts/src/OFL.txt`), regenerate
with `firmware/fonts/generate.sh`.
