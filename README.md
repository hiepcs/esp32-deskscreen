# deskscreen

A desk display for the Mac, on a Guition ESP32-S3-4848S040 (4", 480×480, touch).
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

**Deskscreen.app** (in `~/Applications`) configures it all: the button grid
(icons, labels, colours, what they run, drag to reorder; **+** → *App…* picks
an app from /Applications), timer lengths, the screen settings, and the
bridge's status. Changes reach the screen immediately.

```
firmware/   ESP32 firmware (PlatformIO, LVGL 8.4): page shell and pages
bridge/     deskscreen-bridge, the Mac side (Rust): Now Playing, actions, config, socket API
app/        Deskscreen.app (SwiftUI, built without Xcode): configuration UI
assets/     Material Symbols icon subset shared by all three
protocol/   newline-JSON serial protocol + socket API + shared fixtures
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
   Xcode Command Line Tools, Rust, PlatformIO, Python 3, and optionally Pillow
   for the app icon.
2. **Flashes the screen** (`scripts/flash.sh`): finds its USB port by itself and
   pauses the bridge while flashing (the bridge keeps the port open). About a
   minute; skipped if no screen is plugged in.
3. **Installs the Mac side** (`scripts/install.sh`): builds, signs and installs
   `deskscreen-bridge` as a login service, and **Deskscreen.app** into
   `~/Applications`.

Then open **Deskscreen** (Spotlight or `~/Applications`) to set up your buttons.
For hotkey buttons, grant Accessibility once: Deskscreen → Status →
*Grant Accessibility…*, then switch on **deskscreen-bridge** in System Settings →
Privacy & Security → Accessibility. The bridge is signed with a local
certificate (made once by `scripts/signing.sh setup`), so the permission
survives updates.

### Updating

```sh
git pull
scripts/flash.sh      # only if firmware/ changed
scripts/install.sh    # bridge + app (a running Deskscreen.app is restarted)
```

### Uninstalling

```sh
scripts/uninstall.sh          # bridge + app; keeps your configuration
scripts/uninstall.sh --all    # also config, images, stats and logs
```

Logs: `~/Library/Logs/deskscreen/bridge.log`. Configuration:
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
cargo test                      # bridge: protocol, session, controller, config, socket, art…
(cd app && swift test)          # app: models match the bridge's JSON
app/.build/release/Deskscreen --snapshot /tmp/shots   # render the app's sections to PNGs
cd firmware && pio test -e native   # device logic: backlight, art assembly, base64, time
deskscreen-bridge snapshot out.png  # what the panel shows right now (bridge running)
deskscreen-bridge tap 240 394       # simulate a touch (this one is play/pause)
deskscreen-bridge swipe 400 200 60 200   # simulate a drag (a flick: next page)
deskscreen-bridge hold 240 240      # simulate a 1 s press (opens the page picker)
```

To add a page: write a `build_<page>(lv_obj_t* tile)` in `firmware/src/main.cpp`,
add it to `kPages`, and give its messages their own `t` prefix (`np.*` is Music).

To add a setting: add a row to `kSettings` (NVS key, title, detail), a field to
`Settings`, and a case in `setting_value()`. Settings are on/off for now.

Read `docs/hardware.md` before touching display or serial settings.

Fonts: Be Vietnam Pro (SIL OFL 1.1, `firmware/fonts/src/OFL.txt`), regenerate
with `firmware/fonts/generate.sh`.
