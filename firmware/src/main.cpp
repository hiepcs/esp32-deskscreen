// deskscreen firmware: a swipeable page shell on the Guition ESP32-S3-4848S040.
// Pages: Music (Now Playing). Protocol: protocol/README.md.

#include <array>
#include <string>
#include <vector>

#include <Arduino.h>
#include <Arduino_GFX_Library.h>
#include <ArduinoJson.h>
#include <Preferences.h>
#include <TAMC_GT911.h>
#include <Wire.h>
#include <lvgl.h>

#include "DeskCore.h"
#include "src/extra/libs/sjpg/tjpgd.h"

LV_FONT_DECLARE(font_title_28);
LV_FONT_DECLARE(font_body_18);
LV_FONT_DECLARE(font_small_14);

namespace {

constexpr const char* kFirmwareVersion = "0.1.0";
constexpr uint32_t kBaud = 1000000;
constexpr size_t kMaxLineBytes = 6144;
constexpr size_t kSerialRxBuffer = 32768;
constexpr uint8_t kRxFifoThreshold = 32;
constexpr int kWidth = 480;
constexpr int kHeight = 480;
constexpr int kBacklightPin = 38;
constexpr int kTouchSda = 19;
constexpr int kTouchScl = 45;
constexpr int kArtSize = 240;
// Each flush ends in a cache write-back of the strip, which stalls the UART
// interrupt; small strips keep each stall well under the FIFO slack.
constexpr int kDrawRows = 40;

// ---- Colours ---------------------------------------------------------------
constexpr uint32_t kBg = 0x101214;
constexpr uint32_t kSurface = 0x1C1F23;
constexpr uint32_t kInk = 0xF2F3F5;
constexpr uint32_t kMuted = 0x9BA1A8;
constexpr uint32_t kFaint = 0x3A3F45;
constexpr uint32_t kNeg = 0xE5484D;

// ---- Hardware (settings from docs/hardware.md — do not change casually) ----
Arduino_ESP32RGBPanel* panel_bus = new Arduino_ESP32RGBPanel(
    39, 48, 47, 18, 17, 16, 21, 11, 12, 13, 14, 0, 8, 20, 3, 46, 9, 10, 4,
    5, 6, 7, 15);
std::array<uint8_t, sizeof(st7701_type1_init_operations)> init_operations{};
Arduino_ST7701_RGBPanel* gfx = nullptr;
TAMC_GT911 touch(kTouchSda, kTouchScl, -1, -1, kWidth, kHeight);

lv_disp_draw_buf_t draw_buffer;
lv_disp_drv_t display_driver;
lv_indev_drv_t input_driver;

// ---- State -----------------------------------------------------------------
desk::Backlight backlight;
desk::ProgressClock progress;
desk::ArtAssembler art_assembler;
desk::Playback playback = desk::Playback::unknown;
uint32_t wanted_art_id = 0;
uint32_t shown_art_id = 0;
bool was_connected = false;
bool backlight_applied = false;
bool backlight_known = false;
bool swallowing_touch = false;
// debug.tap: a synthetic press, held until this time.
uint32_t injected_tap_until_ms = 0;
lv_point_t injected_tap_point{};
uint32_t last_ready_ms = 0;
std::string serial_line;
// UART receive errors, counted in the driver's event task, reported from loop.
volatile uint32_t uart_errors[6] = {0, 0, 0, 0, 0, 0};
uint32_t reported_uart_errors = 0;
bool discarding_line = false;
Preferences prefs;
DynamicJsonDocument doc(4096);

// Two PSRAM buffers so a new cover is decoded off-screen, then swapped in.
std::array<uint16_t*, 2> art_pixels{};
std::array<lv_img_dsc_t, 2> art_dsc{};
int art_front = 0;

// ---- Widgets ---------------------------------------------------------------
lv_obj_t* tileview = nullptr;
lv_obj_t* dots = nullptr;
lv_obj_t* offline_badge = nullptr;

struct MusicPage {
  lv_obj_t* playing_view;
  lv_obj_t* idle_view;
  lv_obj_t* app;
  lv_obj_t* art_placeholder;
  lv_obj_t* art;
  lv_obj_t* title;
  lv_obj_t* subtitle;
  lv_obj_t* bar;
  lv_obj_t* elapsed;
  lv_obj_t* total;
  lv_obj_t* prev;
  lv_obj_t* play;
  lv_obj_t* play_icon;
  lv_obj_t* next;
  lv_obj_t* vol_down;
  lv_obj_t* vol_up;
  lv_obj_t* vol_icon;
  lv_obj_t* vol_label;
} music{};

// ---- Pages -----------------------------------------------------------------
void build_music_page(lv_obj_t* tile);

struct Page {
  const char* id;
  void (*build)(lv_obj_t* tile);
};
// Add pages here; each becomes one horizontal tile, in this order.
constexpr std::array<Page, 1> kPages{{{"music", build_music_page}}};
std::array<lv_obj_t*, kPages.size()> tiles{};

// ---- Serial out ------------------------------------------------------------
void send_line(const char* type, const char* key = nullptr,
               const char* value = nullptr) {
  StaticJsonDocument<256> out;
  out["t"] = type;
  out["v"] = 1;
  if (key != nullptr) out[key] = value;
  serializeJson(out, Serial);
  Serial.write('\n');
}

void send_ready() { send_line("ready", "fw", kFirmwareVersion); }
void send_command(const char* action) { send_line("cmd", "action", action); }
void send_log(const char* message) { send_line("log", "msg", message); }

// ---- Display ---------------------------------------------------------------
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

void flush_display(lv_disp_drv_t* display, const lv_area_t* area,
                   lv_color_t* colors) {
  const uint32_t w = area->x2 - area->x1 + 1;
  const uint32_t h = area->y2 - area->y1 + 1;
  gfx->draw16bitRGBBitmap(area->x1, area->y1,
                          reinterpret_cast<uint16_t*>(&colors->full), w, h);
  lv_disp_flush_ready(display);
}

void read_touch(lv_indev_drv_t*, lv_indev_data_t* data) {
  if (static_cast<int32_t>(injected_tap_until_ms - millis()) > 0) {
    data->state = LV_INDEV_STATE_PRESSED;
    data->point = injected_tap_point;
    return;
  }
  touch.read();
  if (!touch.isTouched) {
    swallowing_touch = false;
    data->state = LV_INDEV_STATE_RELEASED;
    return;
  }
  // A touch on a dark screen only wakes it.
  if (backlight.touch(millis())) swallowing_touch = true;
  if (swallowing_touch) {
    data->state = LV_INDEV_STATE_RELEASED;
    return;
  }
  data->state = LV_INDEV_STATE_PRESSED;
  data->point.x = kWidth - 1 - touch.points[0].x;
  data->point.y = kHeight - 1 - touch.points[0].y;
}

void update_backlight() {
  const bool on = backlight.on(millis());
  if (backlight_known && on == backlight_applied) return;
  // PWM breaks serial on this stack, so it's strictly on/off.
  digitalWrite(kBacklightPin, on ? HIGH : LOW);
  backlight_applied = on;
  backlight_known = true;
}

// ---- Album art -------------------------------------------------------------
struct JpegSource {
  const uint8_t* data;
  size_t size;
  size_t offset;
  uint16_t* target;
  uint16_t width;
};

size_t jpeg_input(JDEC* jd, uint8_t* buffer, size_t count) {
  auto* source = static_cast<JpegSource*>(jd->device);
  const size_t available = source->size - source->offset;
  if (count > available) count = available;
  if (buffer != nullptr) memcpy(buffer, source->data + source->offset, count);
  source->offset += count;
  return count;
}

int jpeg_output(JDEC* jd, void* bitmap, JRECT* rect) {
  auto* source = static_cast<JpegSource*>(jd->device);
  const auto* rgb = static_cast<const uint8_t*>(bitmap);
  for (int y = rect->top; y <= rect->bottom; ++y) {
    if (y >= kArtSize) {
      rgb += (rect->right - rect->left + 1) * 3;
      continue;
    }
    for (int x = rect->left; x <= rect->right; ++x, rgb += 3) {
      if (x >= kArtSize) continue;
      source->target[y * source->width + x] =
          ((rgb[0] & 0xF8) << 8) | ((rgb[1] & 0xFC) << 3) | (rgb[2] >> 3);
    }
  }
  return 1;
}

void show_art_placeholder() {
  lv_obj_add_flag(music.art, LV_OBJ_FLAG_HIDDEN);
  shown_art_id = 0;
}

bool decode_art(const std::vector<uint8_t>& jpeg) {
  static uint8_t pool[4096];
  const int back = 1 - art_front;
  JpegSource source{jpeg.data(), jpeg.size(), 0, art_pixels[back], kArtSize};
  JDEC decoder;
  if (jd_prepare(&decoder, jpeg_input, pool, sizeof(pool), &source) != JDR_OK) {
    return false;
  }
  uint8_t scale = 0;
  while (scale < 3 && (decoder.width >> scale) > kArtSize) ++scale;
  const uint16_t w = decoder.width >> scale;
  const uint16_t h = decoder.height >> scale;
  if (w == 0 || h == 0 || w > kArtSize || h > kArtSize) return false;
  source.width = w;
  if (jd_decomp(&decoder, jpeg_output, scale) != JDR_OK) return false;

  lv_img_dsc_t& dsc = art_dsc[back];
  dsc.header.always_zero = 0;
  dsc.header.cf = LV_IMG_CF_TRUE_COLOR;
  dsc.header.w = w;
  dsc.header.h = h;
  dsc.data_size = static_cast<uint32_t>(w) * h * 2;
  dsc.data = reinterpret_cast<const uint8_t*>(art_pixels[back]);
  lv_img_cache_invalidate_src(&dsc);
  lv_img_set_src(music.art, &dsc);
  lv_obj_align(music.art, LV_ALIGN_TOP_MID, 0, 12 + (kArtSize - h) / 2);
  lv_obj_clear_flag(music.art, LV_OBJ_FLAG_HIDDEN);
  art_front = back;
  return true;
}

// ---- UI helpers ------------------------------------------------------------
lv_obj_t* make_label(lv_obj_t* parent, const lv_font_t* font, uint32_t color,
                     const char* text = "") {
  lv_obj_t* label = lv_label_create(parent);
  lv_obj_set_style_text_font(label, font, 0);
  lv_obj_set_style_text_color(label, lv_color_hex(color), 0);
  lv_label_set_text(label, text);
  return label;
}

lv_obj_t* make_plain(lv_obj_t* parent) {
  lv_obj_t* obj = lv_obj_create(parent);
  lv_obj_remove_style_all(obj);
  lv_obj_clear_flag(obj, LV_OBJ_FLAG_SCROLLABLE);
  return obj;
}

lv_obj_t* make_icon_button(lv_obj_t* parent, int w, int h, const char* symbol,
                           const lv_font_t* font, uint32_t bg, uint32_t ink,
                           lv_opa_t bg_opa, lv_event_cb_t on_click,
                           lv_obj_t** icon_out = nullptr) {
  lv_obj_t* button = lv_btn_create(parent);
  lv_obj_remove_style_all(button);
  lv_obj_set_size(button, w, h);
  lv_obj_set_style_radius(button, LV_RADIUS_CIRCLE, 0);
  lv_obj_set_style_bg_color(button, lv_color_hex(bg), 0);
  lv_obj_set_style_bg_opa(button, bg_opa, 0);
  lv_obj_set_style_bg_color(button, lv_color_hex(kFaint), LV_STATE_PRESSED);
  lv_obj_set_style_bg_opa(button, LV_OPA_COVER, LV_STATE_PRESSED);
  lv_obj_set_style_opa(button, LV_OPA_40, LV_STATE_DISABLED);
  lv_obj_set_ext_click_area(button, 8);
  lv_obj_add_event_cb(button, on_click, LV_EVENT_CLICKED, nullptr);
  lv_obj_t* icon = make_label(button, font, ink, symbol);
  lv_obj_center(icon);
  if (icon_out != nullptr) *icon_out = icon;
  return button;
}

void set_play_icon(bool playing) {
  lv_label_set_text(music.play_icon, playing ? LV_SYMBOL_PAUSE : LV_SYMBOL_PLAY);
  // The play triangle looks off-centre without a nudge.
  lv_obj_align(music.play_icon, LV_ALIGN_CENTER, playing ? 0 : 3, 0);
}

void set_controls_enabled(bool enabled) {
  for (lv_obj_t* button : {music.prev, music.play, music.next, music.vol_down,
                           music.vol_up}) {
    if (enabled) {
      lv_obj_clear_state(button, LV_STATE_DISABLED);
    } else {
      lv_obj_add_state(button, LV_STATE_DISABLED);
    }
  }
}

// ---- Music page ------------------------------------------------------------
void on_prev(lv_event_t*) { send_command("prev"); }
void on_next(lv_event_t*) { send_command("next"); }
void on_vol_down(lv_event_t*) { send_command("vol_down"); }
void on_vol_up(lv_event_t*) { send_command("vol_up"); }
void on_play(lv_event_t*) {
  send_command("toggle");
  // Optimistic: flip now, the next np.track confirms or corrects it.
  const bool now_playing = playback != desk::Playback::playing;
  playback = now_playing ? desk::Playback::playing : desk::Playback::paused;
  progress.set(progress.position(millis()), progress.duration(), now_playing,
               millis());
  set_play_icon(now_playing);
}

void build_music_page(lv_obj_t* tile) {
  // Layout (y): art 12–252, title 256, subtitle 298, progress 334,
  // transport 362–426, volume 430–458, page dots 468.
  music.playing_view = make_plain(tile);
  lv_obj_set_size(music.playing_view, kWidth, 426);

  music.art_placeholder = make_plain(music.playing_view);
  lv_obj_set_size(music.art_placeholder, kArtSize, kArtSize);
  lv_obj_align(music.art_placeholder, LV_ALIGN_TOP_MID, 0, 12);
  lv_obj_set_style_bg_color(music.art_placeholder, lv_color_hex(kSurface), 0);
  lv_obj_set_style_bg_opa(music.art_placeholder, LV_OPA_COVER, 0);
  lv_obj_set_style_radius(music.art_placeholder, 12, 0);
  lv_obj_center(make_label(music.art_placeholder, &lv_font_montserrat_48,
                           kFaint, LV_SYMBOL_AUDIO));

  music.art = lv_img_create(music.playing_view);
  lv_obj_align(music.art, LV_ALIGN_TOP_MID, 0, 12);
  lv_obj_add_flag(music.art, LV_OBJ_FLAG_HIDDEN);

  music.app = make_label(music.playing_view, &font_small_14, kMuted);
  lv_obj_set_width(music.app, 100);
  lv_label_set_long_mode(music.app, LV_LABEL_LONG_DOT);
  lv_obj_set_pos(music.app, 12, 12);

  music.title = make_label(music.playing_view, &font_title_28, kInk);
  lv_obj_set_width(music.title, 440);
  lv_obj_set_style_text_align(music.title, LV_TEXT_ALIGN_CENTER, 0);
  lv_label_set_long_mode(music.title, LV_LABEL_LONG_SCROLL_CIRCULAR);
  lv_obj_align(music.title, LV_ALIGN_TOP_MID, 0, 256);

  music.subtitle = make_label(music.playing_view, &font_body_18, kMuted);
  lv_obj_set_width(music.subtitle, 440);
  lv_obj_set_style_text_align(music.subtitle, LV_TEXT_ALIGN_CENTER, 0);
  lv_label_set_long_mode(music.subtitle, LV_LABEL_LONG_DOT);
  lv_obj_align(music.subtitle, LV_ALIGN_TOP_MID, 0, 298);

  music.elapsed = make_label(music.playing_view, &font_small_14, kMuted, "0:00");
  lv_obj_set_width(music.elapsed, 56);
  lv_obj_set_style_text_align(music.elapsed, LV_TEXT_ALIGN_RIGHT, 0);
  lv_obj_set_pos(music.elapsed, 20, 334);

  music.total = make_label(music.playing_view, &font_small_14, kMuted, "0:00");
  lv_obj_set_width(music.total, 56);
  lv_obj_set_pos(music.total, kWidth - 20 - 56, 334);

  music.bar = lv_bar_create(music.playing_view);
  lv_obj_set_size(music.bar, kWidth - 2 * (20 + 56 + 12), 4);
  lv_obj_align(music.bar, LV_ALIGN_TOP_MID, 0, 343);
  lv_bar_set_range(music.bar, 0, 1000);
  lv_obj_set_style_bg_color(music.bar, lv_color_hex(kFaint), LV_PART_MAIN);
  lv_obj_set_style_bg_color(music.bar, lv_color_hex(kInk), LV_PART_INDICATOR);
  lv_obj_set_style_anim_time(music.bar, 0, 0);

  music.prev = make_icon_button(music.playing_view, 64, 64, LV_SYMBOL_PREV,
                                &lv_font_montserrat_28, kBg, kInk,
                                LV_OPA_TRANSP, on_prev);
  lv_obj_align(music.prev, LV_ALIGN_TOP_MID, -112, 362);
  music.play = make_icon_button(music.playing_view, 64, 64, LV_SYMBOL_PLAY,
                                &lv_font_montserrat_28, kInk, kBg, LV_OPA_COVER,
                                on_play, &music.play_icon);
  lv_obj_set_style_bg_color(music.play, lv_color_hex(kMuted), LV_STATE_PRESSED);
  lv_obj_align(music.play, LV_ALIGN_TOP_MID, 0, 362);
  music.next = make_icon_button(music.playing_view, 64, 64, LV_SYMBOL_NEXT,
                                &lv_font_montserrat_28, kBg, kInk,
                                LV_OPA_TRANSP, on_next);
  lv_obj_align(music.next, LV_ALIGN_TOP_MID, 112, 362);

  music.idle_view = make_plain(tile);
  lv_obj_set_size(music.idle_view, kWidth, 426);
  lv_obj_t* idle_icon = make_label(music.idle_view, &lv_font_montserrat_48,
                                   kFaint, LV_SYMBOL_AUDIO);
  lv_obj_align(idle_icon, LV_ALIGN_CENTER, 0, -50);
  lv_obj_t* idle_text =
      make_label(music.idle_view, &font_title_28, kMuted, "Nothing playing");
  lv_obj_align(idle_text, LV_ALIGN_CENTER, 0, 10);
  lv_obj_add_flag(music.idle_view, LV_OBJ_FLAG_HIDDEN);

  // Volume row, shared by both views.
  music.vol_down = make_icon_button(tile, 64, 34, LV_SYMBOL_MINUS,
                                    &lv_font_montserrat_20, kSurface, kInk,
                                    LV_OPA_COVER, on_vol_down);
  lv_obj_align(music.vol_down, LV_ALIGN_TOP_MID, -104, 427);
  music.vol_up = make_icon_button(tile, 64, 34, LV_SYMBOL_PLUS,
                                  &lv_font_montserrat_20, kSurface, kInk,
                                  LV_OPA_COVER, on_vol_up);
  lv_obj_align(music.vol_up, LV_ALIGN_TOP_MID, 104, 427);
  music.vol_icon = make_label(tile, &lv_font_montserrat_20, kMuted,
                              LV_SYMBOL_VOLUME_MAX);
  lv_obj_align(music.vol_icon, LV_ALIGN_TOP_MID, -30, 433);
  music.vol_label = make_label(tile, &font_body_18, kInk, "—");
  lv_obj_set_width(music.vol_label, 64);
  lv_obj_align(music.vol_label, LV_ALIGN_TOP_MID, 18, 430);
}

void render_progress() {
  if (playback == desk::Playback::idle) return;
  const uint32_t now = millis();
  const uint32_t position = progress.position(now);
  const uint32_t duration = progress.duration();
  lv_label_set_text(music.elapsed, desk::format_time(position).c_str());
  if (duration > 0) {
    lv_label_set_text(music.total, desk::format_time(duration).c_str());
    lv_bar_set_value(music.bar,
                     static_cast<int32_t>(uint64_t(position) * 1000 / duration),
                     LV_ANIM_OFF);
  } else {
    lv_label_set_text(music.total, "—");
    lv_bar_set_value(music.bar, 0, LV_ANIM_OFF);
  }
}

void set_text_if_changed(lv_obj_t* label, const char* text) {
  if (strcmp(lv_label_get_text(label), text) != 0) lv_label_set_text(label, text);
}

void apply_track(JsonObjectConst track) {
  playback = desk::parse_playback(track["state"] | "");
  backlight.set_playback(playback);
  const bool idle = playback == desk::Playback::idle;
  if (idle) {
    lv_obj_add_flag(music.playing_view, LV_OBJ_FLAG_HIDDEN);
    lv_obj_clear_flag(music.idle_view, LV_OBJ_FLAG_HIDDEN);
    wanted_art_id = 0;
    show_art_placeholder();
    return;
  }
  lv_obj_clear_flag(music.playing_view, LV_OBJ_FLAG_HIDDEN);
  lv_obj_add_flag(music.idle_view, LV_OBJ_FLAG_HIDDEN);

  set_text_if_changed(music.title, track["title"] | "");
  set_text_if_changed(music.app, track["app"] | "");
  std::string subtitle = track["artist"] | "";
  const char* album = track["album"] | "";
  if (album[0] != '\0') {
    if (!subtitle.empty()) subtitle += "  ·  ";
    subtitle += album;
  }
  set_text_if_changed(music.subtitle, subtitle.c_str());

  const bool playing = playback == desk::Playback::playing;
  set_play_icon(playing);
  progress.set(track["pos_ms"] | 0u, track["dur_ms"] | 0u, playing, millis());
  render_progress();

  wanted_art_id = track["art"] | 0u;
  // Keep the old cover until the new one is decoded; drop it if there's none.
  if (wanted_art_id == 0) show_art_placeholder();
}

void apply_volume(JsonObjectConst volume) {
  const bool muted = volume["muted"] | false;
  if (volume["level"].isNull()) {
    lv_label_set_text(music.vol_label, "—");
  } else {
    lv_label_set_text_fmt(music.vol_label, "%d%%", volume["level"].as<int>());
  }
  lv_label_set_text(music.vol_icon, muted ? LV_SYMBOL_MUTE : LV_SYMBOL_VOLUME_MAX);
}

// Acks wait for the next LVGL pass: the device drops a few incoming bytes when
// a large redraw overlaps reception, so the next chunk is only requested once
// the redraw that this chunk (or a preceding track) caused is done.
struct PendingAck {
  bool pending = false;
  uint32_t id = 0;
  uint32_t offset = 0;
  bool ok = false;
} pending_ack;

void send_art_ack(uint32_t id, uint32_t offset, bool ok) {
  pending_ack.pending = true;
  pending_ack.id = id;
  pending_ack.offset = offset;
  pending_ack.ok = ok;
}

void flush_art_ack() {
  if (!pending_ack.pending) return;
  pending_ack.pending = false;
  StaticJsonDocument<128> out;
  out["t"] = "np.art_ack";
  out["v"] = 1;
  out["id"] = pending_ack.id;
  out["ofs"] = pending_ack.offset;
  out["ok"] = pending_ack.ok;
  serializeJson(out, Serial);
  Serial.write('\n');
}

// Each chunk is acked once processed; the host sends the next only then.
void apply_art_chunk(JsonObjectConst chunk) {
  const uint32_t id = chunk["id"] | 0u;
  const uint32_t offset = chunk["ofs"] | 0u;
  const char* data = chunk["d"] | "";
  std::vector<uint8_t> bytes;
  if (!desk::base64_decode(data, strlen(data), bytes)) {
    const size_t n = strlen(data);
    size_t bad = 0;
    while (bad < n && (isalnum((unsigned char)data[bad]) || data[bad] == '+' ||
                       data[bad] == '/' || data[bad] == '=')) {
      ++bad;
    }
    char detail[96];
    snprintf(detail, sizeof(detail), "art_bad_base64 len=%u bad_at=%u char=%d",
             (unsigned)n, (unsigned)bad, bad < n ? (int)(unsigned char)data[bad] : -1);
    send_log(detail);
    send_art_ack(id, offset, false);
    return;
  }
  const auto result =
      art_assembler.accept(id, chunk["len"] | 0u, offset, bytes);
  if (result == desk::ArtAssembler::Result::rejected) {
    send_log("art_chunk_rejected");
    send_art_ack(id, offset, false);
    return;
  }
  if (result == desk::ArtAssembler::Result::complete && id == wanted_art_id &&
      id != shown_art_id) {
    if (decode_art(art_assembler.data())) {
      shown_art_id = id;
    } else {
      send_log("art_decode_failed");
      show_art_placeholder();
    }
  }
  send_art_ack(id, offset, true);
}

// ---- Shell -----------------------------------------------------------------
void render_dots() {
  const lv_obj_t* active = lv_tileview_get_tile_act(tileview);
  for (size_t i = 0; i < tiles.size(); ++i) {
    lv_obj_t* dot = lv_obj_get_child(dots, static_cast<int32_t>(i));
    const bool current = tiles[i] == active;
    lv_obj_set_style_bg_color(dot, lv_color_hex(current ? kInk : kFaint), 0);
    lv_obj_set_width(dot, current ? 18 : 6);
  }
}

String saved_page;

// Flash writes stall the UART interrupt long enough to drop incoming bytes at
// 1 Mbaud, so only write when the page really changed.
void on_page_changed(lv_event_t*) {
  const lv_obj_t* active = lv_tileview_get_tile_act(tileview);
  for (size_t i = 0; i < tiles.size(); ++i) {
    if (tiles[i] == active && saved_page != kPages[i].id) {
      saved_page = kPages[i].id;
      prefs.putString("page", saved_page);
    }
  }
  render_dots();
}

void build_shell() {
  lv_obj_t* screen = lv_scr_act();
  lv_obj_set_style_bg_color(screen, lv_color_hex(kBg), 0);

  tileview = lv_tileview_create(screen);
  lv_obj_set_style_bg_color(tileview, lv_color_hex(kBg), 0);
  lv_obj_set_scrollbar_mode(tileview, LV_SCROLLBAR_MODE_OFF);
  for (size_t i = 0; i < kPages.size(); ++i) {
    tiles[i] = lv_tileview_add_tile(tileview, static_cast<uint8_t>(i), 0,
                                    LV_DIR_LEFT | LV_DIR_RIGHT);
    lv_obj_clear_flag(tiles[i], LV_OBJ_FLAG_SCROLLABLE);
    kPages[i].build(tiles[i]);
  }
  lv_obj_add_event_cb(tileview, on_page_changed, LV_EVENT_VALUE_CHANGED, nullptr);

  dots = make_plain(lv_layer_top());
  lv_obj_set_size(dots, LV_SIZE_CONTENT, 6);
  lv_obj_set_flex_flow(dots, LV_FLEX_FLOW_ROW);
  lv_obj_set_style_pad_column(dots, 6, 0);
  lv_obj_align(dots, LV_ALIGN_BOTTOM_MID, 0, -6);
  for (size_t i = 0; i < kPages.size(); ++i) {
    lv_obj_t* dot = make_plain(dots);
    lv_obj_set_size(dot, 6, 6);
    lv_obj_set_style_radius(dot, 3, 0);
    lv_obj_set_style_bg_opa(dot, LV_OPA_COVER, 0);
  }

  offline_badge = make_plain(lv_layer_top());
  lv_obj_set_size(offline_badge, LV_SIZE_CONTENT, LV_SIZE_CONTENT);
  lv_obj_set_style_bg_color(offline_badge, lv_color_hex(kNeg), 0);
  lv_obj_set_style_bg_opa(offline_badge, LV_OPA_COVER, 0);
  lv_obj_set_style_radius(offline_badge, 10, 0);
  lv_obj_set_style_pad_hor(offline_badge, 10, 0);
  lv_obj_set_style_pad_ver(offline_badge, 2, 0);
  make_label(offline_badge, &font_small_14, kInk, "offline");
  lv_obj_align(offline_badge, LV_ALIGN_TOP_RIGHT, -12, 12);

  saved_page =
      prefs.isKey("page") ? prefs.getString("page") : String(kPages[0].id);
  for (size_t i = 0; i < kPages.size(); ++i) {
    if (saved_page == kPages[i].id) {
      lv_obj_set_tile(tileview, tiles[i], LV_ANIM_OFF);
    }
  }
  render_dots();
}

void apply_connection(bool connected) {
  if (connected) {
    lv_obj_add_flag(offline_badge, LV_OBJ_FLAG_HIDDEN);
  } else {
    lv_obj_clear_flag(offline_badge, LV_OBJ_FLAG_HIDDEN);
  }
  set_controls_enabled(connected);
}

// ---- Debug -----------------------------------------------------------------
// debug.snap: stream the framebuffer back, one base64 RGB565 row per line.
void send_snapshot() {
  lv_refr_now(nullptr);
  const uint16_t* framebuffer = gfx->getFramebuffer();
  std::string line;
  line.reserve(1400);
  for (int y = 0; y < kHeight; ++y) {
    line = "{\"t\":\"debug.row\",\"v\":1,\"y\":";
    line += std::to_string(y);
    line += ",\"d\":\"";
    desk::base64_encode(
        reinterpret_cast<const uint8_t*>(framebuffer + y * kWidth),
        kWidth * sizeof(uint16_t), line);
    line += "\"}\n";
    Serial.write(reinterpret_cast<const uint8_t*>(line.data()), line.size());
  }
}

// ---- Serial in -------------------------------------------------------------
void handle_line(std::string& line) {
  // Mutable input lets ArduinoJson point into the buffer instead of copying.
  if (deserializeJson(doc, &line[0], line.size()) != DeserializationError::Ok) {
    return;
  }
  if ((doc["v"] | 0) != 1) return;
  backlight.host_line(millis());
  const char* type = doc["t"] | "";
  JsonObjectConst message = doc.as<JsonObjectConst>();
  if (strcmp(type, "np.track") == 0) {
    apply_track(message);
  } else if (strcmp(type, "np.art") == 0) {
    apply_art_chunk(message);
  } else if (strcmp(type, "np.vol") == 0) {
    apply_volume(message);
  } else if (strcmp(type, "display") == 0) {
    backlight.set_display_asleep(doc["asleep"] | false);
  } else if (strcmp(type, "debug.snap") == 0) {
    send_snapshot();
  } else if (strcmp(type, "debug.i2c") == 0) {
    // Lists every address that ACKs on the touch I²C bus (SDA 19 / SCL 45).
    std::string found = "i2c";
    for (uint8_t address = 0x08; address < 0x78; ++address) {
      Wire.beginTransmission(address);
      if (Wire.endTransmission() == 0) {
        char hex[8];
        snprintf(hex, sizeof(hex), " 0x%02X", address);
        found += hex;
      }
    }
    send_log(found.c_str());
  } else if (strcmp(type, "debug.tap") == 0) {
    injected_tap_point.x = doc["x"] | 0;
    injected_tap_point.y = doc["y"] | 0;
    injected_tap_until_ms = millis() + 120;
  }
  // "ping" and unknown types only refresh the connection.
}

void report_uart_errors() {
  uint32_t total = 0;
  for (uint32_t count : uart_errors) total += count;
  if (total == reported_uart_errors) return;
  reported_uart_errors = total;
  char detail[96];
  snprintf(detail, sizeof(detail),
           "uart_errors break=%u buffer_full=%u fifo_ovf=%u frame=%u parity=%u",
           (unsigned)uart_errors[1], (unsigned)uart_errors[2],
           (unsigned)uart_errors[3], (unsigned)uart_errors[4],
           (unsigned)uart_errors[5]);
  send_log(detail);
}

void receive_serial() {
  // Bounded per loop so a long art transfer can't starve the UI.
  for (int budget = 8192; budget > 0 && Serial.available() > 0; --budget) {
    const char c = static_cast<char>(Serial.read());
    if (c == '\n') {
      if (!discarding_line && !serial_line.empty()) handle_line(serial_line);
      serial_line.clear();
      discarding_line = false;
    } else if (c != '\r' && !discarding_line) {
      if (serial_line.size() >= kMaxLineBytes) {
        serial_line.clear();
        discarding_line = true;
      } else {
        serial_line.push_back(c);
      }
    }
  }
}

// The UART interrupt is installed on the core that calls Serial.begin. Doing
// that from core 0 keeps it away from LVGL drawing on core 1, which otherwise
// delays it past the RX FIFO's slack at 1 Mbaud and drops bytes.
void start_serial_on_core0() {
  static SemaphoreHandle_t started = xSemaphoreCreateBinary();
  xTaskCreatePinnedToCore(
      [](void*) {
        Serial.setRxBufferSize(kSerialRxBuffer);
        // Interrupt when the 128-byte FIFO holds 32 bytes (default 112).
        Serial.begin(kBaud, SERIAL_8N1, -1, -1, false, 20000UL,
                     kRxFifoThreshold);
        Serial.onReceiveError([](hardwareSerial_error_t error) {
          if (error < 6) ++uart_errors[error];
        });
        xSemaphoreGive(started);
        vTaskDelete(nullptr);
      },
      "serial_init", 4096, nullptr, 5, nullptr, 0);
  xSemaphoreTake(started, portMAX_DELAY);
}

}  // namespace

void setup() {
  start_serial_on_core0();
  serial_line.reserve(kMaxLineBytes);
  prefs.begin("deskscreen", false);

  pinMode(kBacklightPin, OUTPUT);
  digitalWrite(kBacklightPin, LOW);
  prepare_display();
  gfx->begin(10000000);  // 10 MHz PCLK; higher shifts the image.
  gfx->invertDisplay(false);
  gfx->fillScreen(BLACK);

  lv_init();
  auto* pixels = static_cast<lv_color_t*>(
      heap_caps_malloc(kWidth * kDrawRows * sizeof(lv_color_t), MALLOC_CAP_SPIRAM));
  for (auto& buffer : art_pixels) {
    buffer = static_cast<uint16_t*>(heap_caps_malloc(
        kArtSize * kArtSize * sizeof(uint16_t), MALLOC_CAP_SPIRAM));
  }
  if (pixels == nullptr || art_pixels[0] == nullptr || art_pixels[1] == nullptr) {
    send_log("display_memory");
    return;
  }
  lv_disp_draw_buf_init(&draw_buffer, pixels, nullptr, kWidth * kDrawRows);
  lv_disp_drv_init(&display_driver);
  display_driver.hor_res = kWidth;
  display_driver.ver_res = kHeight;
  display_driver.flush_cb = flush_display;
  display_driver.draw_buf = &draw_buffer;
  lv_disp_drv_register(&display_driver);

  Wire.begin(kTouchSda, kTouchScl);
  touch.begin();
  touch.setRotation(ROTATION_NORMAL);
  lv_indev_drv_init(&input_driver);
  input_driver.type = LV_INDEV_TYPE_POINTER;
  input_driver.read_cb = read_touch;
  lv_indev_drv_register(&input_driver);

  build_shell();
  apply_connection(false);
  lv_timer_handler();
  update_backlight();
  send_ready();
  last_ready_ms = millis();
}

void loop() {
  receive_serial();
  report_uart_errors();
  const uint32_t now = millis();
  const bool connected = backlight.connected(now);
  if (connected != was_connected) {
    apply_connection(connected);
    was_connected = connected;
  }
  if (!connected && now - last_ready_ms >= 1000) {
    send_ready();
    last_ready_ms = now;
  }
  static uint32_t last_progress_ms = 0;
  if (now - last_progress_ms >= 250) {
    render_progress();
    last_progress_ms = now;
  }
  update_backlight();
  lv_timer_handler();
  flush_art_ack();
  delay(2);
}
