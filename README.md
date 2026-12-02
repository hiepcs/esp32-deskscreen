# deskscreen

A desk display for the Mac, on a Guition ESP32-S3-4848S040 (4", 480×480, touch).
The screen is a set of pages you swipe between. The first page is **Music**:
what's playing on the Mac (Octave, Music, Spotify, a browser…), with album art,
progress, previous / play-pause / next and system volume.

```
firmware/   ESP32 firmware (PlatformIO, LVGL 8.4) — page shell + Music page
bridge/     deskscreen-bridge, the Mac side (Rust) — Now Playing → screen, buttons → Mac
protocol/   newline-JSON serial protocol + shared fixtures
docs/       hardware notes and qualification records
```

## Requirements

- `brew install media-control`. Reads Now Playing (art included) and sends
  play/next/prev; macOS 15.4+ no longer lets ordinary apps do this.
- Rust 1.85+, PlatformIO (`pio`).

## Install

```sh
cd firmware && pio run -e deskscreen -t upload --upload-port /dev/cu.usbserial-XXXX
cd .. && cargo build --release
./target/release/deskscreen-bridge install    # LaunchAgent, starts at login
```

Logs: `~/Library/Logs/deskscreen/bridge.log`. Remove with
`deskscreen-bridge uninstall`.

## Behaviour

- **Idle:** paused for 10 minutes (or nothing playing) → "Nothing playing".
- **Offline:** no message from the Mac for 6 s → "offline" badge, buttons greyed out.
- **Backlight off:** when idle, when the Mac's display sleeps, or 30 s after
  going offline. A touch wakes it for 30 s; that first touch doesn't press anything.
- Text is reduced to the font's characters: Latin + Vietnamese. Others become `?`.

## Development

```sh
cargo test                      # bridge: protocol, session rules, text, art, outbox
cd firmware && pio test -e native   # device logic: backlight, art assembly, base64, time
deskscreen-bridge snapshot out.png  # what the panel shows right now (bridge running)
deskscreen-bridge tap 240 394       # simulate a touch (this one is play/pause)
```

To add a page: write a `build_<page>(lv_obj_t* tile)` in `firmware/src/main.cpp`,
add it to `kPages`, and give its messages their own `t` prefix (`np.*` is Music).

Read `docs/hardware.md` before touching display or serial settings.

Fonts: Be Vietnam Pro (SIL OFL 1.1, `firmware/fonts/src/OFL.txt`), regenerate
with `firmware/fonts/generate.sh`.
