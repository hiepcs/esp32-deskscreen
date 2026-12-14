// Guition ESP32-S3-4848S040: 4" 480×480 ST7701 RGB panel, GT911 touch.
// Settings in docs/hardware.md; implementation in src/boards/guition_4848s040.cpp.

#pragma once

namespace board {

constexpr const char* kId = "guition-4848s040";
constexpr int kWidth = 480;
constexpr int kHeight = 480;
// Each flush ends in a cache write-back of the strip, which stalls the UART
// interrupt; small strips keep each stall well under the FIFO slack.
constexpr int kDrawRows = 40;
constexpr int kDrawBuffers = 1;
// LVGL draws the strip in internal RAM (main.cpp falls back to PSRAM): PSRAM
// is slow and shared with the RGB panel's scan-out, and the strip is copied
// into the PSRAM framebuffer anyway.
constexpr uint32_t kDrawBufferCaps = MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT;
constexpr bool kAsyncDraw = false;
constexpr bool kRoundAreas = false;
constexpr uint32_t kRefreshMs = 16;

}  // namespace board
