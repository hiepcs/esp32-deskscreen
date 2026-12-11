# deskscreen serial protocol, version 1

Newline-delimited JSON over the CH340 USB serial port at **1,000,000 baud** (921600 is garbled by macOS’s built-in CH340 driver), 8N1.
Each message is a single JSON object on its own line, terminated by `\n`.
Every message carries `"t"` (type) and `"v"` (protocol version, currently `1`).

Lines longer than **6144 bytes** are invalid and are discarded by both sides.

Message types are namespaced by page where they belong to one: `np.*` is the
Music page. Messages without a namespace (`ready`, `ping`, `display`) belong to
the screen shell. A receiver ignores message types it does not know, so new
pages can add messages without breaking older peers.

## Device → host

| `t` | Fields | Meaning |
| --- | --- | --- |
| `ready` | `fw` (string) | Sent on boot and every second until the first host line arrives, and again after the device goes offline. The host replies by resending its full state. |
| `cmd` | `action` | A button was pressed. `action` is one of `toggle`, `next`, `prev`, `vol_up`, `vol_down`. |
| `np.art_ack` | `id`, `ofs`, `ok` (bool) | One `np.art` chunk was processed. `ok: false` = rejected (bad base64, gap, too large). |
| `log` | `msg` | Diagnostic text (e.g. `art_decode_failed`, `uart_errors …`). |
| `debug.row` | `y`, `d` | Reply to `debug.snap`: base64 of one framebuffer row, 480 little-endian RGB565 pixels. |
| `qa.press` | `index`, `layout` | A Quick actions slot was tapped on grid `layout`. A press for an older grid only makes the host resend the current one. |
| `qa.home` | — | Show the top grid (Back held, or the page left from inside a folder). |
| `qa.icon_ack` | `index`, `id`, `ok` | One `qa.icon` was processed (`ok: true` also for a stale id). |
| `focus.event` | `event`, `round`, `next_min` | Timer change: `focus_start`, `focus_end` (completed), `break_start`, `break_end`, `stopped` (stopped, or focus skipped), `paused` / `resumed` (focus sessions only). `round` = completed focus sessions this cycle; `next_min` = length of the phase that follows. |
| `settings` | `flip`, `nav_tabs`, `nav_dots`, `nav_hold`, `off_sleep`, `off_offline`, `lock`, `night` (bools); `bright`, `night_bright` (%); `night_from`, `night_to` (minutes after midnight); `idle` (`clock` \| `photos` \| `off`); `saver_off` (minutes, 0 = never) | The device's stored settings. Sent right after every `ready` and after every change. Firmware before 0.3 sends `off_idle` instead of `idle` and none of the newer keys. |
| `saver` | `on`, `mode` | The screensaver appeared (`on: true`) or went away; `mode` is the `idle` setting. While it shows in `photos` mode the host sends `saver.photo`. |
| `saver.photo_ack` | `id`, `ofs`, `ok` | One `saver.photo` chunk was processed (like `np.art_ack`). |
| `app.open` | — | "Open config on Mac" was tapped on the Settings page. |

## Host → device

| `t` | Fields | Meaning |
| --- | --- | --- |
| `ping` | — | Heartbeat, sent every 2 s. The device shows the offline badge after 6 s without any host line. |
| `display` | `asleep` (bool) | Whether the computer's main display is asleep. |
| `lock` | `locked` (bool) | Whether the computer is locked. With the `lock` setting on, the device covers its controls until it's unlocked (and the host ignores presses meanwhile). |
| `time` | `sec`, `h24`, `date` | The computer's local time: seconds after midnight, 24-hour clock or not, and the date to show. Sent after `ready` and every minute. |
| `saver.photo` | `id`, `len`, `ofs`, `d` | One chunk of a 480×480 baseline JPEG (≤ 96 KB) for the photo screensaver, flow-controlled like `np.art`. |
| `np.track` | see below | Current Now Playing state. Sent on change and with every `ready`. |
| `np.vol` | `level` (0–100 or `null`), `muted` (bool) | System output volume. `null` when the output device has no software volume. |
| `np.art` | `id`, `len`, `ofs`, `d` | One chunk of baseline JPEG album art (≤ 96 KB total). `d` is base64 of at most 3072 raw bytes. Chunks are sent in order; the image is complete when `ofs + decoded(d).len == len`. |
| `qa.layout` | `id`, `buttons[]`: `icon`, `icon_active`, `icon_id`, `label`, `color`, `toggle`, `active_color`, `live`, `back` | The Quick actions grid, ≤ 9 buttons in order. `icon` is one Material Symbols glyph (UTF-8, `assets/icons/icons.tsv`); `icon_active` replaces it while a toggle is active (may be empty); `active_color` replaces `color` while a toggle is active (0 = keep it); `live` shows `qa.value` text instead of the icon; `back` marks a folder's Back slot (always slot 0 in a folder); a non-zero `icon_id` means "show the `qa.icon` with this id" (the glyph is the placeholder until it arrives); `color` is 0xRRGGBB. |
| `qa.value` | `layout`, `index`, `text` | A live value button's text (≤ 12 characters). |
| `qa.icon` | `index`, `id`, `d` | A picture for one button (app icon or custom image): base64 of a 64×64 baseline JPEG (≤ 3.6 KB) already composited on the button colour. Flow-controlled like art. |
| `qa.state` | `layout`, `index`, `active` | Live state of a toggle button: mic muted, or something playing (Play/Pause). |
| `qa.result` | `layout`, `index`, `ok` | Outcome of a non-toggle press; the device flashes ✓ / ✗. |
| `focus.config` | `focus_min`, `choices[]`, `short_min`, `long_min`, `rounds` | Timer lengths. They apply from the next phase. |
| `focus.stats` | `today` | Completed focus sessions today (Mac local date). |
| `focus.cmd` | `action`: `toggle` \| `stop` | Start/pause/resume, or stop, the device's timer; the device also shows the Focus page. |
| `settings.set` | any of the `settings` keys | Change device settings; the device persists them and answers with `settings`. |
| `debug.snap` | — | Debug: stream the framebuffer back as 480 `debug.row` lines (~6 s). |
| `debug.tap` | `x`, `y`, optional `ms` | Debug: a synthetic touch at screen coordinates, 120 ms unless `ms` is given. |
| `debug.swipe` | `x1`, `y1`, `x2`, `y2` | Debug: a synthetic 250 ms drag. |
| `debug.touchlog` | `on` | Debug: log `touch dur=… move=… gaps=… held=… step=…` for every real press. |
| `debug.i2c` | — | Debug: device replies with a `log` listing I²C addresses that respond. |

### `np.track`

| Field | Type | Meaning |
| --- | --- | --- |
| `state` | `"playing"` \| `"paused"` \| `"idle"` | `idle` means nothing has played for 10 minutes (or nothing ever played). Other fields are empty when idle. |
| `title`, `artist`, `album`, `app` | string | Already reduced to the device font's character set. May be empty. |
| `dur_ms` | integer | Track duration; `0` when unknown (live streams). |
| `pos_ms` | integer | Playback position at the moment the message was sent. The device advances it locally while `state` is `playing`. |
| `art` | integer | Artwork id. `0` = no artwork. When it changes, `np.art` chunks with the same id follow. |

## Bulk data flow control (album art, app icons)

Only one `np.art` chunk, `qa.icon` or `saver.photo` chunk is in flight at a time: the host sends the
next after the matching `np.art_ack` / `qa.icon_ack`. Icons queue behind art. The device acks after its next LVGL render
pass, so a chunk never arrives while a large redraw is running. On `ok: false`
or no ack within 1.5 s the host restarts the image from offset 0, up to 3
times. A newer image replaces one still being sent; `ready` discards any
transfer in progress.

Without this, bursts lose bytes: see `docs/hardware.md`.

## Examples

See `fixtures/` — every line there is a valid message, and the desktop app's tests
parse and re-encode each one.

## Focus timer ownership

The device runs the timer, so it keeps going while the Mac is away. The Mac
reacts to `focus.event`: it runs the configured start / end Shortcuts
(`on_start_shortcut` on focus start or resume, `on_end_shortcut` on pause, end,
stop or skip, never twice in a row), sends notifications and counts sessions per day (`stats.json`), sending the count back
as `focus.stats`.

## Folders

Navigation lives in the desktop app: it keeps the folder path and sends the device
only the grid on screen. Inside a folder, slot 0 is Back. `layout` ids keep
presses, states, values and results from landing on a grid that has changed.
