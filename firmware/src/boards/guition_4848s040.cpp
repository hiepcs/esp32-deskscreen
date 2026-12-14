// Guition ESP32-S3-4848S040. Settings from docs/hardware.md: do not change
// them casually, each one was found the hard way.

#if defined(BOARD_GUITION_4848S040)

#include <array>
#include <cstring>

#include <Arduino.h>
#include <esp32s3/rom/cache.h>
#include <Arduino_GFX_Library.h>
#include <TAMC_GT911.h>
#include <Wire.h>

#include "board.h"

namespace board {
namespace {

constexpr int kBacklightPin = 38;
constexpr int kTouchSda = 19;
constexpr int kTouchScl = 45;
// LEDC PWM at 20 kHz (inaudible), 8 bit.
constexpr uint8_t kBacklightChannel = 0;
constexpr uint32_t kBacklightHz = 20000;

Arduino_ESP32RGBPanel* panel_bus = new Arduino_ESP32RGBPanel(
    39, 48, 47, 18, 17, 16, 21, 11, 12, 13, 14, 0, 8, 20, 3, 46, 9, 10, 4,
    5, 6, 7, 15);
std::array<uint8_t, sizeof(st7701_type1_init_operations)> init_operations{};
Arduino_ST7701_RGBPanel* gfx = nullptr;
TAMC_GT911 touch(kTouchSda, kTouchScl, -1, -1, kWidth, kHeight);

void prepare_display() {
  for (size_t i = 0; i < init_operations.size(); ++i) {
    init_operations[i] = st7701_type1_init_operations[i];
  }
  // 0xCD=0x00 (Guition type9) must be inside the init sequence.
  for (size_t i = 0; i + 2 < init_operations.size(); ++i) {
    if (init_operations[i] == WRITE_C8_D8 && init_operations[i + 1] == 0xCD &&
        init_operations[i + 2] == 0x08) {
      init_operations[i + 2] = 0x00;
      break;
    }
  }
  gfx = new Arduino_ST7701_RGBPanel(panel_bus, GFX_NOT_DEFINED, 0, false,
                                    kWidth, kHeight, init_operations.data(),
                                    init_operations.size(), true, 10, 8, 50,
                                    10, 8, 20);
}

}  // namespace

void begin() {
  ledcSetup(kBacklightChannel, kBacklightHz, 8);
  ledcAttachPin(kBacklightPin, kBacklightChannel);
  ledcWrite(kBacklightChannel, 0);
  prepare_display();
  gfx->begin(10000000);  // 10 MHz PCLK; higher shifts the image.
  gfx->invertDisplay(false);
  gfx->fillScreen(BLACK);

  Wire.begin(kTouchSda, kTouchScl);
  touch.begin();
  touch.setRotation(ROTATION_NORMAL);
}

void set_backlight_duty(int duty) { ledcWrite(kBacklightChannel, duty); }

// Copies a strip into the PSRAM framebuffer. Arduino_GFX's
// draw16bitRGBBitmap copies one pixel at a time; memcpy moves words, which
// cut a full-screen redraw's copy from ~17 ms to a few. LVGL's areas are
// always on screen, so there's no clipping to do.
void draw(int x, int y, const uint16_t* pixels, int w, int h) {
  uint16_t* framebuffer = gfx->getFramebuffer();
  uint16_t* row = framebuffer + y * kWidth + x;
  if (x == 0 && w == kWidth) {
    memcpy(row, pixels, size_t(w) * h * sizeof(uint16_t));
  } else {
    for (int j = 0; j < h; ++j) {
      memcpy(row + j * kWidth, pixels + j * w, size_t(w) * sizeof(uint16_t));
    }
  }
  // The panel scans the framebuffer out of PSRAM: push the new rows past the
  // cache, 40 rows at a time (a long write-back stalls the UART interrupt).
  for (int done = 0; done < h; done += 40) {
    const int rows = h - done < 40 ? h - done : 40;
    Cache_WriteBack_Addr(uint32_t(framebuffer + (y + done) * kWidth), kWidth * rows * sizeof(uint16_t));
  }
}

const uint16_t* framebuffer() { return gfx->getFramebuffer(); }

void set_draw_done(void (*)()) {}
void round_area(int&, int&, int&, int&) {}

Touch read_touch() {
  touch.read();
  Touch reading;
  reading.down = touch.isTouched;
  // The GT911 is mounted rotated 180° relative to the panel.
  reading.x = kWidth - 1 - touch.points[0].x;
  reading.y = kHeight - 1 - touch.points[0].y;
  return reading;
}

bool i2c_probe(uint8_t address) {
  Wire.beginTransmission(address);
  return Wire.endTransmission() == 0;
}

}  // namespace board

#endif  // BOARD_GUITION_4848S040
