// Waveshare ESP32-P4-86-Panel (ETH-2RO / WIFI6-Touch-LCD-4B): 4" 720×720
// ST7703 MIPI-DSI panel, GT911 touch. Implementation in
// src/boards/waveshare_p4_86.cpp.
//
// The pages are laid out for 480×480, so this board draws them at 480×480
// and scales each strip 1.5× onto the 720×720 panel (and touch back down).
// A native 720×720 layout can replace this later.

#pragma once

namespace board {

constexpr const char* kId = "waveshare-p4-86";
constexpr int kWidth = 480;   // logical; the panel is 720×720
constexpr int kHeight = 480;
constexpr int kDrawRows = 40;

}  // namespace board
