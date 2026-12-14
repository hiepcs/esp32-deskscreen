# Guition ESP32-S3-4848S040: what deskscreen relies on

The display settings were proven by the earlier herdr-panel project (see the
Chorus note "Guition ESP32-S3-4848S040 — What Herdr Panel Knows About the
Board"). The serial findings below are new to deskscreen.

## Board

| Area | Value |
| --- | --- |
| SoC | ESP32-S3 rev 0.2, 16 MB QIO flash, octal PSRAM |
| Panel | 480×480 IPS, ST7701, 16-bit parallel RGB565 |
| Touch | GT911 on I²C SDA 19 / SCL 45, rotated 180° (`x = 479 - x`, `y = 479 - y`) |
| Backlight | GPIO38, LEDC PWM at 20 kHz, 8 bit (fine with the serial setup since 0.3; an older stack lost serial with PWM) |
| Motion sensor | None. The I²C bus (`debug.i2c`) answers only at 0x14 and 0x5D, both the GT911 |
| USB | CH340 (`1a86:7523`), handled by macOS's built-in `AppleUSBCHCOM` driver; some boards have a CH343 (`1a86:55d3`) instead. Of the two USB-C ports, only the one wired to the bridge carries data |

## Display: do not change these

- Init sequence: Arduino_GFX `st7701_type1_init_operations` with `0xCD=0x08`
  patched to `0xCD=0x00` **inside** the sequence, then `invertDisplay(false)`.
- `LV_COLOR_16_SWAP=0`, `useBigEndian=false` and `draw16bitRGBBitmap()` go together.
- PCLK 10 MHz; H timing 1/10/8/50, V timing 1/10/8/20.
- Normal (non-subpixel) 4 bpp fonts.
- Pinned stack: espressif32 6.5.0 (Arduino 2.0.14), Arduino_GFX 1.2.9, LVGL 8.4.0.
- Swipes (0.4.3): LVGL draws 160-row strips in internal RAM (PSRAM as
  fallback); `board::draw` copies them into the PSRAM framebuffer with
  `memcpy` (Arduino_GFX copies a pixel at a time) and writes the cache back
  40 rows at a time, which is what keeps the UART safe (see Serial link, 3);
  `-O2`; LVGL redraws every 16 ms. Measured over 8 page swipes: 81 → 130
  frames, 64 → 33 ms per full-screen frame (about 15 → 30 fps), of which
  ~14 ms is the copy into PSRAM (bandwidth-bound) and ~19 ms drawing.
  LVGL's own heap in internal RAM made no difference, so it stays in PSRAM.
  If serial errors come back (`uart_errors`), try smaller strips first.
- Touch: the GT911 often has no fresh sample when read, even with a finger
  down. A release only counts after 90 ms without a sample (`TouchDebounce`,
  timed rather than counted, so it holds at the 16 ms read period too).

## Serial link: learned the hard way

1. **Use 1,000,000 baud, not 921600.** At 921600 macOS's `AppleUSBCHCOM` produces
   garbage in both directions. 1 Mbaud divides exactly on the CH340 (12 MHz / 12)
   and on the ESP32-S3 UART (80 MHz / 80) and is clean.
2. **Opening the port must not leave the board stuck.** RTS drives EN and DTR
   drives GPIO0. The bridge opens with DTR released and pulses RTS, so the board
   reboots cleanly into the app and sends `ready`.
3. **Run the UART interrupt on core 0.** `Serial.begin` installs the interrupt
   on the calling core. On core 1, next to LVGL drawing, it was delayed past the
   RX FIFO's slack and incoming bytes were silently lost: 7–31 bytes missing
   from 4 KB lines during big redraws (`uart_errors … fifo_ovf`). The firmware
   calls `Serial.begin` from a short-lived task pinned to core 0, with the
   FIFO-full threshold lowered from 112 to 32.
4. **Flow-control bulk data anyway.** Album art goes one 3 KB chunk at a time,
   each acked after the device's next render pass (`protocol/README.md`).
   Stress test: 600 chunks / 20 images with forced redraws, 0 failures.
5. **No flash writes during normal running.** NVS writes stall the CPU cache.
   The saved page is written only when it really changes.
6. Boot ROM and Arduino core log lines (`ESP-ROM…`, `[E][…]`) share the serial
   port. The bridge ignores any line that doesn't start with `{`.

## Flip (180°)

`flush_display` reverses each LVGL block in place, which rotates it 180°, and
draws it at the mirrored position. Touch normally mirrors both axes because
the GT911 is mounted rotated; when flipped it uses the raw coordinates.
Injected `debug.tap`/`debug.swipe` points are logical and bypass this mapping.

## Flashing

```sh
launchctl bootout gui/$(id -u) ~/Library/LaunchAgents/dev.buihie.deskscreen.bridge.plist
cd firmware && pio run -e deskscreen -t upload --upload-port /dev/cu.usbserial-XXXX
launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/dev.buihie.deskscreen.bridge.plist
```

Uploads run at 115200 (about 50 s).
