// The board layer: everything that differs between supported screens.
//
// main.cpp and the pages only talk to the hardware through this file. Each
// board has a header with its constants (include/boards/<board>.h) and an
// implementation (src/boards/<board>.cpp), chosen with -DBOARD_<NAME> in
// platformio.ini. To add a board: copy both files, fill them in, add an env.
//
// Coordinates are logical panel pixels (0..kWidth-1, 0..kHeight-1) in the
// board's normal orientation; the 180° "Flip" setting is applied by main.cpp
// on top of that, the same way on every board.

#pragma once

#include <cstddef>
#include <cstdint>

#include <esp_heap_caps.h>

#if defined(BOARD_GUITION_4848S040)
#include "boards/guition_4848s040.h"
#elif defined(BOARD_WAVESHARE_P4_86)
#include "boards/waveshare_p4_86.h"
#else
#error "No board selected: add -DBOARD_<NAME> to build_flags (see include/board.h)"
#endif

namespace board {

// Sent to the computer in `ready` (protocol/README.md) once the protocol
// carries it; also names the firmware files for "Update screen".
// constexpr const char* kId;      in the board header
// constexpr int kWidth, kHeight;  panel size in pixels
// constexpr int kDrawRows;        rows per LVGL draw strip
// constexpr int kDrawBuffers;     1, or 2 so LVGL draws one strip while the
//                                 board puts the other on the panel
// constexpr uint32_t kDrawBufferCaps;  heap_caps for the draw buffers
// constexpr bool kAsyncDraw;      draw() returns before the pixels are on the
//                                 panel; the board calls the set_draw_done()
//                                 function (maybe from an interrupt) when they
//                                 are, and the buffer stays untouched till then
// constexpr bool kRoundAreas;     redraw areas go through round_area()
// constexpr uint32_t kRefreshMs;  LVGL redraw and touch read period

// Backlight off, display and touch initialised, screen black.
void begin();

// Backlight PWM duty, 0 (off) to 255 (full).
void set_backlight_duty(int duty);

// Copies a w×h block of RGB565 pixels to the panel at (x, y).
void draw(int x, int y, const uint16_t* pixels, int w, int h);

// With kAsyncDraw: called once each draw() has reached the panel.
void set_draw_done(void (*done)());

// With kRoundAreas: widens a redraw area (inclusive edges) to what draw()
// handles best.
void round_area(int& x1, int& y1, int& x2, int& y2);

// The whole panel as RGB565, kWidth × kHeight, for debug.snap; nullptr if the
// board has no readable framebuffer.
const uint16_t* framebuffer();

// One touch reading: whether a finger is down and where, in panel pixels.
struct Touch {
  bool down = false;
  int x = 0;
  int y = 0;
};
Touch read_touch();

// Whether a device ACKs at `address` on the touch I²C bus (debug.i2c).
bool i2c_probe(uint8_t address);

}  // namespace board
