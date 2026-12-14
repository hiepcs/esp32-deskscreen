// Waveshare ESP32-P4-86-Panel (ETH-2RO / WIFI6-Touch-LCD-4B): 4" 720×720
// ST7703 MIPI-DSI panel, GT911 touch. Implementation in
// src/boards/waveshare_p4_86.cpp.
//
// The pages are laid out for 480×480, so this board draws them at 480×480
// and the PPA (the P4's 2D engine) scales each strip 1.5× onto the 720×720
// panel (touch is scaled back down).
// A native 720×720 layout can replace this later.

#pragma once

namespace board {

constexpr const char* kId = "waveshare-p4-86";
constexpr int kWidth = 480;   // logical; the panel is 720×720
constexpr int kHeight = 480;
constexpr int kDrawRows = 60;  // even: areas are rounded to even edges
// Two strips in internal RAM: LVGL draws one while the PPA scales the other
// onto the panel.
constexpr int kDrawBuffers = 2;
constexpr uint32_t kDrawBufferCaps = MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT;
constexpr bool kAsyncDraw = true;
// 1.5× is exact for even sizes: keep areas on even edges.
constexpr bool kRoundAreas = true;
constexpr uint32_t kRefreshMs = 16;

}  // namespace board
