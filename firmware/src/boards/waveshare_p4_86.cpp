// Waveshare ESP32-P4-86-Panel. Panel parameters and the ST7703 init sequence
// are the ones ESPHome's mipi_dsi "WAVESHARE-P4-86-PANEL" model uses (from
// Espressif's esp_lcd_st7703 component); pins from Waveshare's wiki.

#if defined(BOARD_WAVESHARE_P4_86)

#include <Arduino.h>
#include <TAMC_GT911.h>
#include <Wire.h>

#include "board.h"
#include "driver/ppa.h"
#include "esp_lcd_mipi_dsi.h"
#include "esp_lcd_panel_io.h"
#include "esp_lcd_panel_ops.h"
#include "esp_ldo_regulator.h"

namespace board {
namespace {

constexpr int kPanel = 720;  // physical pixels, square
constexpr int kResetPin = 27;
constexpr int kBacklightEnablePin = 33;
constexpr int kBacklightPin = 26;  // PWM, active low
constexpr uint32_t kBacklightHz = 20000;
constexpr int kTouchSda = 7;
constexpr int kTouchScl = 8;

// The MIPI D-PHY is powered from on-chip LDO channel 3 at 2.5 V.
constexpr int kPhyLdoChannel = 3;
constexpr int kPhyLdoMillivolts = 2500;

esp_lcd_dsi_bus_handle_t dsi_bus = nullptr;
esp_lcd_panel_io_handle_t panel_io = nullptr;
esp_lcd_panel_handle_t panel = nullptr;
esp_ldo_channel_handle_t phy_ldo = nullptr;
uint16_t* scaled = nullptr;  // one strip at panel scale (CPU fallback)
uint16_t* frame = nullptr;   // the panel's framebuffer, 720×720 RGB565
ppa_client_handle_t ppa = nullptr;
void (*draw_done)() = nullptr;

bool on_ppa_done(ppa_client_handle_t, ppa_event_data_t*, void*) {
  if (draw_done != nullptr) draw_done();
  return false;
}
TAMC_GT911 touch(kTouchSda, kTouchScl, -1, -1, kPanel, kPanel);
bool touch_ok = false;

struct Command {
  uint8_t cmd;
  uint8_t len;
  uint8_t data[64];
};

// ST7703, 720×720, 2 lanes. Sleep out / display on are sent after it.
const Command kInit[] = {
    {0xB9, 3, {0xF1, 0x12, 0x83}},
    {0xB1, 5, {0x00, 0x00, 0x00, 0xDA, 0x80}},
    {0xB2, 3, {0x3C, 0x12, 0x30}},
    {0xB3, 10, {0x10, 0x10, 0x28, 0x28, 0x03, 0xFF, 0x00, 0x00, 0x00, 0x00}},
    {0xB4, 1, {0x80}},
    {0xB5, 2, {0x0A, 0x0A}},
    {0xB6, 2, {0x97, 0x97}},
    {0xB8, 4, {0x26, 0x22, 0xF0, 0x13}},
    {0xBA, 27, {0x31, 0x81, 0x0F, 0xF9, 0x0E, 0x06, 0x20, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
                0x44, 0x25, 0x00, 0x90, 0x0A, 0x00, 0x00, 0x01, 0x4F, 0x01, 0x00, 0x00, 0x37}},
    {0xBC, 1, {0x47}},
    {0xBF, 3, {0x02, 0x11, 0x00}},
    {0xC0, 9, {0x73, 0x73, 0x50, 0x50, 0x00, 0x00, 0x12, 0x70, 0x00}},
    {0xC1, 12, {0x25, 0x00, 0x32, 0x32, 0x77, 0xE4, 0xFF, 0xFF, 0xCC, 0xCC, 0x77, 0x77}},
    {0xC6, 6, {0x82, 0x00, 0xBF, 0xFF, 0x00, 0xFF}},
    {0xC7, 6, {0xB8, 0x00, 0x0A, 0x10, 0x01, 0x09}},
    {0xC8, 4, {0x10, 0x40, 0x1E, 0x02}},
    {0xCC, 1, {0x0B}},
    {0xE0, 34, {0x00, 0x0B, 0x10, 0x2C, 0x3D, 0x3F, 0x42, 0x3A, 0x07, 0x0D, 0x0F, 0x13, 0x15, 0x13,
                0x14, 0x0F, 0x16, 0x00, 0x0B, 0x10, 0x2C, 0x3D, 0x3F, 0x42, 0x3A, 0x07, 0x0D, 0x0F,
                0x13, 0x15, 0x13, 0x14, 0x0F, 0x16}},
    {0xE3, 14, {0x07, 0x07, 0x0B, 0x0B, 0x0B, 0x0B, 0x00, 0x00, 0x00, 0x00, 0xFF, 0x00, 0xC0, 0x10}},
    {0xE9, 63, {0xC8, 0x10, 0x0A, 0x00, 0x00, 0x80, 0x81, 0x12, 0x31, 0x23, 0x4F, 0x86, 0xA0, 0x00,
                0x47, 0x08, 0x00, 0x00, 0x0C, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x00, 0x00, 0x00,
                0x98, 0x02, 0x8B, 0xAF, 0x46, 0x02, 0x88, 0x88, 0x88, 0x88, 0x88, 0x98, 0x13, 0x8B,
                0xAF, 0x57, 0x13, 0x88, 0x88, 0x88, 0x88, 0x88, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
                0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00}},
    {0xEA, 61, {0x97, 0x0C, 0x09, 0x09, 0x09, 0x78, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x9F, 0x31,
                0x8B, 0xA8, 0x31, 0x75, 0x88, 0x88, 0x88, 0x88, 0x88, 0x9F, 0x20, 0x8B, 0xA8, 0x20,
                0x64, 0x88, 0x88, 0x88, 0x88, 0x88, 0x23, 0x00, 0x00, 0x02, 0x71, 0x00, 0x00, 0x00,
                0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x40, 0x80,
                0x81, 0x00, 0x00, 0x00, 0x00}},
    {0xEF, 3, {0xFF, 0xFF, 0x01}},
};

// Logical (480) → panel (720) range: [scaled_start(a), scaled_start(b)).
int scaled_start(int logical) { return (3 * logical + 1) / 2; }

void begin_display() {
  esp_ldo_channel_config_t ldo_config = {};
  ldo_config.chan_id = kPhyLdoChannel;
  ldo_config.voltage_mv = kPhyLdoMillivolts;
  ESP_ERROR_CHECK(esp_ldo_acquire_channel(&ldo_config, &phy_ldo));

  esp_lcd_dsi_bus_config_t bus_config = {};
  bus_config.bus_id = 0;
  bus_config.num_data_lanes = 2;
  bus_config.phy_clk_src = MIPI_DSI_PHY_CLK_SRC_DEFAULT;
  bus_config.lane_bit_rate_mbps = 480;
  ESP_ERROR_CHECK(esp_lcd_new_dsi_bus(&bus_config, &dsi_bus));

  esp_lcd_dbi_io_config_t dbi_config = {};
  dbi_config.virtual_channel = 0;
  dbi_config.lcd_cmd_bits = 8;
  dbi_config.lcd_param_bits = 8;
  ESP_ERROR_CHECK(esp_lcd_new_panel_io_dbi(dsi_bus, &dbi_config, &panel_io));

  esp_lcd_dpi_panel_config_t dpi_config = {};
  dpi_config.virtual_channel = 0;
  dpi_config.dpi_clk_src = MIPI_DSI_DPI_CLK_SRC_DEFAULT;
  dpi_config.dpi_clock_freq_mhz = 38;
  dpi_config.pixel_format = LCD_COLOR_PIXEL_FORMAT_RGB565;
  dpi_config.num_fbs = 1;
  dpi_config.video_timing.h_size = kPanel;
  dpi_config.video_timing.v_size = kPanel;
  dpi_config.video_timing.hsync_pulse_width = 20;
  dpi_config.video_timing.hsync_back_porch = 50;
  dpi_config.video_timing.hsync_front_porch = 50;
  dpi_config.video_timing.vsync_pulse_width = 4;
  dpi_config.video_timing.vsync_back_porch = 20;
  dpi_config.video_timing.vsync_front_porch = 20;
  ESP_ERROR_CHECK(esp_lcd_new_panel_dpi(dsi_bus, &dpi_config, &panel));

  pinMode(kResetPin, OUTPUT);
  digitalWrite(kResetPin, HIGH);
  delay(5);
  digitalWrite(kResetPin, LOW);
  delay(5);
  digitalWrite(kResetPin, HIGH);
  delay(120);

  ESP_ERROR_CHECK(esp_lcd_panel_init(panel));
  for (const Command& c : kInit) {
    esp_lcd_panel_io_tx_param(panel_io, c.cmd, c.data, c.len);
  }
  esp_lcd_panel_io_tx_param(panel_io, 0x11, nullptr, 0);  // sleep out
  delay(120);
  esp_lcd_panel_io_tx_param(panel_io, 0x29, nullptr, 0);  // display on
  delay(20);

  // Start black.
  void* fb = nullptr;
  if (esp_lcd_dpi_panel_get_frame_buffer(panel, 1, &fb) == ESP_OK && fb != nullptr) {
    memset(fb, 0, kPanel * kPanel * sizeof(uint16_t));
    esp_lcd_panel_draw_bitmap(panel, 0, 0, kPanel, kPanel, fb);
    frame = static_cast<uint16_t*>(fb);
  }

  // Scaling goes to the PPA, straight into the framebuffer.
  ppa_client_config_t ppa_config = {};
  ppa_config.oper_type = PPA_OPERATION_SRM;
  ppa_config.max_pending_trans_num = 1;
  if (frame != nullptr && ppa_register_client(&ppa_config, &ppa) == ESP_OK) {
    ppa_event_callbacks_t callbacks = {};
    callbacks.on_trans_done = on_ppa_done;
    if (ppa_client_register_event_callbacks(ppa, &callbacks) != ESP_OK) {
      ppa_unregister_client(ppa);
      ppa = nullptr;
    }
  } else {
    ppa = nullptr;
  }
  scaled = static_cast<uint16_t*>(heap_caps_malloc(
      size_t(kPanel) * (scaled_start(kDrawRows) + 4) * sizeof(uint16_t), MALLOC_CAP_SPIRAM));
}

void begin_touch() {
  Wire.begin(kTouchSda, kTouchScl);
  for (uint8_t address : {GT911_ADDR1, GT911_ADDR2}) {
    Wire.beginTransmission(address);
    if (Wire.endTransmission() == 0) {
      touch.begin(address);
      // The GT911 sits the same way round as the panel: use its raw
      // coordinates (the library's ROTATION_NORMAL mirrors both axes).
      touch.setRotation(ROTATION_INVERTED);
      touch_ok = true;
      return;
    }
  }
}

}  // namespace

void begin() {
  pinMode(kBacklightEnablePin, OUTPUT);
  digitalWrite(kBacklightEnablePin, HIGH);
  ledcAttach(kBacklightPin, kBacklightHz, 8);
  set_backlight_duty(0);
  begin_display();
  begin_touch();
}

void set_backlight_duty(int duty) { ledcWrite(kBacklightPin, 255 - duty); }

void set_draw_done(void (*done)()) { draw_done = done; }

void round_area(int& x1, int& y1, int& x2, int& y2) {
  x1 &= ~1;
  y1 &= ~1;
  x2 |= 1;
  y2 |= 1;
}

namespace {

void draw_with_cpu(int x, int y, const uint16_t* pixels, int w, int h) {
  if (panel == nullptr || scaled == nullptr) return;
  const int x0 = scaled_start(x), x1 = scaled_start(x + w);
  const int y0 = scaled_start(y), y1 = scaled_start(y + h);
  const int sw = x1 - x0;
  for (int dy = y0; dy < y1; ++dy) {
    const uint16_t* src_row = pixels + (2 * dy / 3 - y) * w;
    uint16_t* dst = scaled + (dy - y0) * sw;
    for (int dx = x0; dx < x1; ++dx) *dst++ = src_row[2 * dx / 3 - x];
  }
  esp_lcd_panel_draw_bitmap(panel, x0, y0, x1, y1, scaled);
}

}  // namespace

void draw(int x, int y, const uint16_t* pixels, int w, int h) {
  if (ppa != nullptr) {
    ppa_srm_oper_config_t op = {};
    op.in.buffer = pixels;
    op.in.pic_w = w;
    op.in.pic_h = h;
    op.in.block_w = w;
    op.in.block_h = h;
    op.in.srm_cm = PPA_SRM_COLOR_MODE_RGB565;
    op.out.buffer = frame;
    op.out.buffer_size = kPanel * kPanel * sizeof(uint16_t);
    op.out.pic_w = kPanel;
    op.out.pic_h = kPanel;
    op.out.block_offset_x = scaled_start(x);
    op.out.block_offset_y = scaled_start(y);
    op.out.srm_cm = PPA_SRM_COLOR_MODE_RGB565;
    op.rotation_angle = PPA_SRM_ROTATION_ANGLE_0;
    op.scale_x = 1.5f;
    op.scale_y = 1.5f;
    op.mode = PPA_TRANS_MODE_NON_BLOCKING;
    if (ppa_do_scale_rotate_mirror(ppa, &op) == ESP_OK) return;  // on_ppa_done
  }
  draw_with_cpu(x, y, pixels, w, h);
  if (draw_done != nullptr) draw_done();
}

// debug.snap expects kWidth × kHeight; the panel framebuffer is 720×720.
const uint16_t* framebuffer() { return nullptr; }

Touch read_touch() {
  Touch reading;
  if (!touch_ok) return reading;
  touch.read();
  reading.down = touch.isTouched;
  reading.x = touch.points[0].x * kWidth / kPanel;
  reading.y = touch.points[0].y * kHeight / kPanel;
  return reading;
}

bool i2c_probe(uint8_t address) {
  Wire.beginTransmission(address);
  return Wire.endTransmission() == 0;
}

}  // namespace board

#endif  // BOARD_WAVESHARE_P4_86
