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

## Host → device

| `t` | Fields | Meaning |
| --- | --- | --- |
| `ping` | — | Heartbeat, sent every 2 s. The device shows the offline badge after 6 s without any host line. |
| `display` | `asleep` (bool) | Whether the Mac's main display is asleep. |
| `np.track` | see below | Current Now Playing state. Sent on change and with every `ready`. |
| `np.vol` | `level` (0–100 or `null`), `muted` (bool) | System output volume. `null` when the output device has no software volume. |
| `np.art` | `id`, `len`, `ofs`, `d` | One chunk of baseline JPEG album art (≤ 96 KB total). `d` is base64 of at most 3072 raw bytes. Chunks are sent in order; the image is complete when `ofs + decoded(d).len == len`. |
| `debug.snap` | — | Debug: stream the framebuffer back as 480 `debug.row` lines (~6 s). |
| `debug.tap` | `x`, `y` | Debug: a synthetic 120 ms touch at screen coordinates. |
| `debug.swipe` | `x1`, `y1`, `x2`, `y2` | Debug: a synthetic 250 ms drag. |
| `debug.i2c` | — | Debug: device replies with a `log` listing I²C addresses that respond. |

### `np.track`

| Field | Type | Meaning |
| --- | --- | --- |
| `state` | `"playing"` \| `"paused"` \| `"idle"` | `idle` means nothing has played for 10 minutes (or nothing ever played). Other fields are empty when idle. |
| `title`, `artist`, `album`, `app` | string | Already reduced to the device font's character set. May be empty. |
| `dur_ms` | integer | Track duration; `0` when unknown (live streams). |
| `pos_ms` | integer | Playback position at the moment the message was sent. The device advances it locally while `state` is `playing`. |
| `art` | integer | Artwork id. `0` = no artwork. When it changes, `np.art` chunks with the same id follow. |

## Album art flow control

Only one `np.art` chunk is in flight at a time: the host sends the next chunk
after the matching `np.art_ack`. The device acks after its next LVGL render
pass, so a chunk never arrives while a large redraw is running. On `ok: false`
or no ack within 1.5 s the host restarts the image from offset 0, up to 3
times. A newer image replaces one still being sent; `ready` discards any
transfer in progress.

Without this, bursts lose bytes: see `docs/hardware.md`.

## Examples

See `fixtures/` — every line there is a valid message, and the bridge's tests
parse and re-encode each one.
