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
LV_FONT_DECLARE(font_icons_44);
LV_FONT_DECLARE(font_icons_24);
LV_FONT_DECLARE(font_digits_72);
LV_FONT_DECLARE(font_clock_128);

namespace {

constexpr const char* kFirmwareVersion = "0.3.1";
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
constexpr uint32_t kFocusTone = 0xE5674D;
constexpr uint32_t kBreakTone = 0x3BB38A;
constexpr uint32_t kPos = 0x3BB38A;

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
bool swallowing_touch = false;
// debug.tap / debug.swipe: a synthetic press moving from `from` to `to`.
struct InjectedGesture {
  uint32_t start_ms = 0;
  uint32_t duration_ms = 0;
  lv_point_t from{};
  lv_point_t to{};
} injected;

// Taps, flicks and holds (DeskCore). LVGL still "clicks" a drag that had
// nothing to scroll, so click handlers check is_tap().
desk::Gesture gesture;
desk::TouchDebounce touch_debounce;
// Set by the input driver, handled in loop.
int pending_page_step = 0;
bool pending_picker = false;
bool touch_log = false;  // debug.touchlog: log a summary of every real press
bool hold_to_pick_enabled();  // the nav_hold setting, defined with Settings
void send_log(const char* message);

bool on_back_button(desk::Point point);

void track_press(const lv_indev_data_t* data, bool real) {
  const bool pressed = data->state == LV_INDEV_STATE_PRESSED;
  // Holding a folder's Back button always works, even with the picker off.
  static bool was_pressed = false;
  static bool started_on_back = false;
  if (pressed && !was_pressed) {
    started_on_back = on_back_button({data->point.x, data->point.y});
  }
  was_pressed = pressed;
  const desk::Gesture::Events events =
      gesture.update(pressed, {data->point.x, data->point.y}, millis(),
                     hold_to_pick_enabled() || started_on_back);
  if (events.hold) {
    pending_picker = true;
    if (touch_log) send_log("touch hold");
  }
  if (events.page_step != 0) pending_page_step = events.page_step;
  if (events.released && touch_log) {
    char line[112];
    snprintf(line, sizeof(line),
             "touch dur=%ums move=%dpx gaps=%u held=%d step=%d hold_on=%d real=%d",
             unsigned(gesture.duration_ms()), gesture.max_move(),
             unsigned(touch_debounce.gaps()), gesture.held() ? 1 : 0, events.page_step,
             hold_to_pick_enabled() ? 1 : 0, real ? 1 : 0);
    send_log(line);
  }
}

// True if the click that just fired was a real tap.
bool is_tap() { return gesture.is_tap(); }
uint32_t last_ready_ms = 0;
std::string serial_line;
// UART receive errors, counted in the driver's event task, reported from loop.
volatile uint32_t uart_errors[6] = {0, 0, 0, 0, 0, 0};
uint32_t reported_uart_errors = 0;
bool discarding_line = false;
Preferences prefs;

// ---- Settings (persisted in NVS namespace "deskscreen") --------------------
struct Settings {
  bool flip = false;
  // Ways to change page besides flicking, which is always on.
  bool nav_tabs = true;
  bool nav_dots = true;
  bool nav_hold = true;
  // The screen's controls lock while the computer is locked.
  bool lock = true;
  desk::BacklightRules backlight;
  desk::BrightnessRules brightness;
} settings;

enum class SettingId {
  flip, brightness, night, lock, idle, nav_tabs, nav_dots, nav_hold, off_sleep, off_offline
};
// toggle: on/off switch; stepper: – value +; choice: tap to cycle.
enum class SettingKind { toggle, stepper, choice };

struct SettingDef {
  SettingId id;
  SettingKind kind;
  const char* key;  // NVS key and protocol field, max 15 chars
  const char* group;  // heading shown above the first row of each group
  const char* title;
  const char* detail;
};

// Add settings here; each becomes a row on the Settings page.
constexpr std::array<SettingDef, 10> kSettings{{
    {SettingId::flip, SettingKind::toggle, "flip", "Display", "Flip screen",
     "Turn the picture upside down"},
    {SettingId::brightness, SettingKind::stepper, "bright", "Display", "Brightness", ""},
    {SettingId::night, SettingKind::toggle, "night", "Display", "Dim at night", ""},
    {SettingId::lock, SettingKind::toggle, "lock", "Display", "Lock with the computer",
     "Buttons wait until it's unlocked"},
    {SettingId::idle, SettingKind::choice, "idle", "When idle", "Screensaver",
     "After 10 minutes with nothing playing"},
    {SettingId::nav_tabs, SettingKind::toggle, "nav_tabs", "Changing pages", "Tab bar",
     "Page icons along the bottom"},
    {SettingId::nav_dots, SettingKind::toggle, "nav_dots", "Changing pages", "Tap page dots",
     "When the tab bar is off"},
    {SettingId::nav_hold, SettingKind::toggle, "nav_hold", "Changing pages",
     "Hold for page picker", "Press anywhere for a moment"},
    {SettingId::off_sleep, SettingKind::toggle, "off_sleep", "Screen off",
     "With the computer's display", "When its display goes to sleep"},
    {SettingId::off_offline, SettingKind::toggle, "off_offline", "Screen off", "When offline",
     "30 seconds after losing the computer"},
}};

// The on/off settings (toggle rows).
bool* toggle_value(SettingId id) {
  switch (id) {
    case SettingId::flip: return &settings.flip;
    case SettingId::night: return &settings.brightness.dim_at_night;
    case SettingId::lock: return &settings.lock;
    case SettingId::nav_tabs: return &settings.nav_tabs;
    case SettingId::nav_dots: return &settings.nav_dots;
    case SettingId::nav_hold: return &settings.nav_hold;
    case SettingId::off_sleep: return &settings.backlight.off_when_display_asleep;
    case SettingId::off_offline: return &settings.backlight.off_when_offline;
    default: return nullptr;
  }
}

bool hold_to_pick_enabled() { return settings.nav_hold; }

// Settings without a row of their own, changed from the computer.
constexpr const char* kSaverOffKey = "saver_off";
constexpr const char* kNightBrightKey = "night_bright";
constexpr const char* kNightFromKey = "night_from";
constexpr const char* kNightToKey = "night_to";
constexpr uint8_t kBrightnessStep = 10;

uint8_t clamp_percent(int value, int low) {
  return uint8_t(value < low ? low : value > 100 ? 100 : value);
}

void load_settings() {
  for (const SettingDef& def : kSettings) {
    if (bool* value = toggle_value(def.id)) {
      if (prefs.isKey(def.key)) *value = prefs.getBool(def.key, *value);
    }
  }
  auto& b = settings.brightness;
  b.day_percent = clamp_percent(prefs.getUChar("bright", b.day_percent), 10);
  b.night_percent = clamp_percent(prefs.getUChar(kNightBrightKey, b.night_percent), 5);
  b.night_from_min = prefs.getUShort(kNightFromKey, b.night_from_min) % 1440;
  b.night_to_min = prefs.getUShort(kNightToKey, b.night_to_min) % 1440;
  auto& l = settings.backlight;
  l.idle = static_cast<desk::IdleMode>(prefs.getUChar("idle", uint8_t(l.idle)) % 3);
  l.saver_off_min = prefs.getUShort(kSaverOffKey, l.saver_off_min);
}
DynamicJsonDocument doc(4096);

// Two PSRAM buffers so a new cover is decoded off-screen, then swapped in.
std::array<uint16_t*, 2> art_pixels{};
std::array<lv_img_dsc_t, 2> art_dsc{};
int art_front = 0;
uint16_t shown_art_h = kArtSize;  // height of the decoded cover
void place_art();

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
void build_actions_page(lv_obj_t* tile);
void build_focus_page(lv_obj_t* tile);
void build_settings_page(lv_obj_t* tile);

struct Page {
  const char* id;    // saved as the last-open page
  const char* name;  // page picker label
  const char* icon;  // Material Symbols glyph for the tab bar and picker
  void (*build)(lv_obj_t* tile);
};
// Add or reorder pages here: tiles, tabs, dots and the picker follow this order.
constexpr std::array<Page, 4> kPages{{
    {"actions", "Quick actions", "\xEE\xA6\xB0", build_actions_page},  // grid_view
    {"focus", "Focus", "\xEE\x90\xA5", build_focus_page},              // timer
    {"music", "Music", "\xEE\x90\x85", build_music_page},              // music_note
    {"settings", "Settings", "\xEE\xA2\xB8", build_settings_page},     // settings
}};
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
  auto* pixels = reinterpret_cast<uint16_t*>(&colors->full);
  if (settings.flip) {
    // Reversing the block rotates it 180°; it then lands mirrored on screen.
    desk::rotate_block_180(pixels, w * h);
    gfx->draw16bitRGBBitmap(desk::Flip::rect_origin(area->x2, kWidth),
                            desk::Flip::rect_origin(area->y2, kHeight), pixels,
                            w, h);
  } else {
    gfx->draw16bitRGBBitmap(area->x1, area->y1, pixels, w, h);
  }
  lv_disp_flush_ready(display);
}

void read_touch_raw(lv_indev_drv_t*, lv_indev_data_t* data) {
  const uint32_t since = millis() - injected.start_ms;
  if (injected.duration_ms > 0 && since < injected.duration_ms) {
    // Like a real touch: one on a dark screen or the screensaver only wakes it.
    static uint32_t checked_start = 0;
    static bool injected_swallowed = false;
    if (checked_start != injected.start_ms) {
      checked_start = injected.start_ms;
      injected_swallowed = backlight.touch(millis());
    }
    if (injected_swallowed) {
      data->state = LV_INDEV_STATE_RELEASED;
      return;
    }
    data->state = LV_INDEV_STATE_PRESSED;
    data->point.x = injected.from.x + (injected.to.x - injected.from.x) *
                                          int32_t(since) / int32_t(injected.duration_ms);
    data->point.y = injected.from.y + (injected.to.y - injected.from.y) *
                                          int32_t(since) / int32_t(injected.duration_ms);
    return;
  }
  touch.read();
  desk::Point raw{touch.points[0].x, touch.points[0].y};
  if (!touch_debounce.feed(touch.isTouched, raw)) {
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
  // The GT911 is mounted rotated 180° relative to the panel, so the normal
  // orientation mirrors both axes and the flipped one uses raw coordinates.
  const int x = raw.x;
  const int y = raw.y;
  data->point.x = settings.flip ? x : desk::Flip::point(x, kWidth);
  data->point.y = settings.flip ? y : desk::Flip::point(y, kHeight);
}

void read_touch(lv_indev_drv_t* driver, lv_indev_data_t* data) {
  const bool injected_now = injected.duration_ms > 0 &&
                            millis() - injected.start_ms < injected.duration_ms;
  read_touch_raw(driver, data);
  track_press(data, !injected_now);
}

// Backlight: LEDC PWM at 20 kHz (inaudible). Brightness follows the state
// (pages / screensaver / off) and the time of day.
constexpr uint8_t kBacklightChannel = 0;
constexpr uint32_t kBacklightHz = 20000;
int applied_duty = -1;
desk::ScreenState applied_state = desk::ScreenState::on;
desk::LocalClock local_clock;
void show_saver(bool show);

void update_backlight() {
  const uint32_t now = millis();
  const desk::ScreenState state = backlight.state(now);
  if (state != applied_state || applied_duty < 0) {
    show_saver(state == desk::ScreenState::saver);
    applied_state = state;
  }
  const uint8_t percent =
      desk::brightness_percent(state, settings.brightness, local_clock.minute_of_day(now));
  const int duty = desk::pwm_duty(percent);
  if (duty == applied_duty) return;
  ledcWrite(kBacklightChannel, duty);
  applied_duty = duty;
}

// ---- Album art -------------------------------------------------------------
struct JpegSource {
  const uint8_t* data;
  size_t size;
  size_t offset;
  uint16_t* target;
  uint16_t width;   // decoded width = row stride in `target`
  uint16_t limit;   // target is limit × limit pixels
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
    if (y >= source->limit) {
      rgb += (rect->right - rect->left + 1) * 3;
      continue;
    }
    for (int x = rect->left; x <= rect->right; ++x, rgb += 3) {
      if (x >= source->limit) continue;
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

// Decodes a baseline JPEG into `target` (limit × limit RGB565), scaling down
// by powers of two if needed, and describes it in `dsc`.
bool decode_jpeg(const uint8_t* data, size_t size, uint16_t* target, uint16_t limit,
                 lv_img_dsc_t& dsc) {
  static uint8_t pool[4096];
  JpegSource source{data, size, 0, target, limit, limit};
  JDEC decoder;
  if (jd_prepare(&decoder, jpeg_input, pool, sizeof(pool), &source) != JDR_OK) {
    return false;
  }
  uint8_t scale = 0;
  while (scale < 3 && (decoder.width >> scale) > limit) ++scale;
  const uint16_t w = decoder.width >> scale;
  const uint16_t h = decoder.height >> scale;
  if (w == 0 || h == 0 || w > limit || h > limit) return false;
  source.width = w;
  if (jd_decomp(&decoder, jpeg_output, scale) != JDR_OK) return false;
  dsc.header.always_zero = 0;
  dsc.header.cf = LV_IMG_CF_TRUE_COLOR;
  dsc.header.w = w;
  dsc.header.h = h;
  dsc.data_size = static_cast<uint32_t>(w) * h * 2;
  dsc.data = reinterpret_cast<const uint8_t*>(target);
  lv_img_cache_invalidate_src(&dsc);
  return true;
}

bool decode_art(const std::vector<uint8_t>& jpeg) {
  const int back = 1 - art_front;
  lv_img_dsc_t& dsc = art_dsc[back];
  if (!decode_jpeg(jpeg.data(), jpeg.size(), art_pixels[back], kArtSize, dsc)) {
    return false;
  }
  const uint16_t h = dsc.header.h;
  lv_img_set_src(music.art, &dsc);
  shown_art_h = h;
  place_art();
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
void on_prev(lv_event_t*) { if (is_tap()) send_command("prev"); }
void on_next(lv_event_t*) { if (is_tap()) send_command("next"); }
void on_vol_down(lv_event_t*) { if (is_tap()) send_command("vol_down"); }
void on_vol_up(lv_event_t*) { if (is_tap()) send_command("vol_up"); }
void on_play(lv_event_t*) {
  if (!is_tap()) return;
  send_command("toggle");
  // Optimistic: flip now, the next np.track confirms or corrects it.
  const bool now_playing = playback != desk::Playback::playing;
  playback = now_playing ? desk::Playback::playing : desk::Playback::paused;
  progress.set(progress.position(millis()), progress.duration(), now_playing,
               millis());
  set_play_icon(now_playing);
}

// Vertical positions for the two layouts: full height, or above the tab bar.
struct MusicLayout {
  int art_y, art_box, title_y, subtitle_y, progress_y, transport_y, volume_y;
};
constexpr MusicLayout kMusicFull{12, 240, 256, 298, 334, 362, 427};
constexpr MusicLayout kMusicTabs{10, 210, 226, 266, 300, 326, 394};
const MusicLayout* music_layout = &kMusicFull;

void place_art() {
  // The image object keeps its decoded size; zoom scales it around its centre.
  const MusicLayout& l = *music_layout;
  lv_img_set_zoom(music.art, uint16_t(256 * l.art_box / kArtSize));
  lv_obj_align(music.art, LV_ALIGN_TOP_MID, 0, l.art_y + l.art_box / 2 - shown_art_h / 2);
}

void layout_music(bool tabs) {
  music_layout = tabs ? &kMusicTabs : &kMusicFull;
  const MusicLayout& l = *music_layout;
  const int view_h = l.transport_y + 64;
  lv_obj_set_size(music.playing_view, kWidth, view_h);
  lv_obj_set_size(music.idle_view, kWidth, view_h);
  lv_obj_set_size(music.art_placeholder, l.art_box, l.art_box);
  lv_obj_align(music.art_placeholder, LV_ALIGN_TOP_MID, 0, l.art_y);
  place_art();
  lv_obj_align(music.title, LV_ALIGN_TOP_MID, 0, l.title_y);
  lv_obj_align(music.subtitle, LV_ALIGN_TOP_MID, 0, l.subtitle_y);
  lv_obj_set_pos(music.elapsed, 20, l.progress_y);
  lv_obj_set_pos(music.total, kWidth - 20 - 56, l.progress_y);
  lv_obj_align(music.bar, LV_ALIGN_TOP_MID, 0, l.progress_y + 9);
  lv_obj_align(music.prev, LV_ALIGN_TOP_MID, -112, l.transport_y);
  lv_obj_align(music.play, LV_ALIGN_TOP_MID, 0, l.transport_y);
  lv_obj_align(music.next, LV_ALIGN_TOP_MID, 112, l.transport_y);
  lv_obj_align(music.vol_down, LV_ALIGN_TOP_MID, -104, l.volume_y);
  lv_obj_align(music.vol_up, LV_ALIGN_TOP_MID, 104, l.volume_y);
  lv_obj_align(music.vol_icon, LV_ALIGN_TOP_MID, -30, l.volume_y + 6);
  lv_obj_align(music.vol_label, LV_ALIGN_TOP_MID, 18, l.volume_y + 3);
}

void build_music_page(lv_obj_t* tile) {
  // Positions are set by layout_music().
  music.playing_view = make_plain(tile);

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
  backlight.set_playback(playback, millis());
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
// The host has one bulk message (art chunk or icon) in flight at a time.
enum class AckKind : uint8_t { art, icon, photo };
struct PendingAck {
  bool pending = false;
  AckKind kind = AckKind::art;
  uint32_t id = 0;
  uint32_t offset = 0;  // art, photo: chunk offset; icon: button index
  bool ok = false;
} pending_ack;

void send_art_ack(uint32_t id, uint32_t offset, bool ok, AckKind kind = AckKind::art) {
  pending_ack.pending = true;
  pending_ack.kind = kind;
  pending_ack.id = id;
  pending_ack.offset = offset;
  pending_ack.ok = ok;
}

void send_icon_ack(uint32_t index, uint32_t id, bool ok) {
  pending_ack.pending = true;
  pending_ack.kind = AckKind::icon;
  pending_ack.id = id;
  pending_ack.offset = index;
  pending_ack.ok = ok;
}

void flush_art_ack() {
  if (!pending_ack.pending) return;
  pending_ack.pending = false;
  StaticJsonDocument<128> out;
  const bool icon = pending_ack.kind == AckKind::icon;
  out["t"] = icon ? "qa.icon_ack" : pending_ack.kind == AckKind::photo ? "saver.photo_ack" : "np.art_ack";
  out["v"] = 1;
  out["id"] = pending_ack.id;
  out[icon ? "index" : "ofs"] = pending_ack.offset;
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

// ---- Quick actions page ----------------------------------------------------
// Glyphs for the result flash, from the Material Symbols subset.
constexpr const char* kIconCheck = "\xEE\x99\xA8";  // U+E668 check
constexpr const char* kIconClose = "\xEE\x97\x8D";  // U+E5CD close
constexpr size_t kMaxActions = 9;
constexpr uint32_t kResultFlashMs = 900;

struct ActionSlot {
  lv_obj_t* button = nullptr;
  lv_obj_t* icon = nullptr;
  lv_obj_t* label = nullptr;
  lv_obj_t* flash = nullptr;
  uint32_t color = 0;
  uint32_t active_color = 0;  // background while active; 0 = keep `color`
  std::string glyph;
  std::string glyph_active;
  // App icon: shown while `icon_id` (from the layout) matches the decoded one.
  lv_obj_t* app_icon = nullptr;
  uint16_t* app_pixels = nullptr;
  lv_img_dsc_t app_dsc{};
  uint32_t icon_id = 0;
  uint32_t shown_icon_id = 0;
  lv_obj_t* value = nullptr;  // live value text, shown instead of the icon
  bool live = false;
  bool back = false;  // a folder's Back button (hold: top grid)
  bool toggle = false;
  bool active = false;
  uint32_t flash_until_ms = 0;
};
std::array<ActionSlot, kMaxActions> action_slots{};
lv_obj_t* actions_empty = nullptr;
bool actions_enabled = false;
uint32_t actions_layout = 0;  // id of the qa.layout on screen
bool actions_in_folder = false;

// Per-slot messages carry the layout they were meant for; drop stale ones.
bool for_current_layout(JsonObjectConst message) {
  const uint32_t layout = message["layout"] | 0u;
  return layout == 0 || layout == actions_layout;
}

constexpr int kAppIconSize = 64;

void style_action_slot(ActionSlot& slot) {
  const bool on = slot.toggle && slot.active;
  const uint32_t bg = on && slot.active_color != 0 ? slot.active_color : slot.color;
  lv_obj_set_style_bg_color(slot.button, lv_color_hex(bg), 0);
  const std::string& glyph =
      on && !slot.glyph_active.empty() ? slot.glyph_active : slot.glyph;
  set_text_if_changed(slot.icon, glyph.c_str());
  // One of: live value text, picture (app icon / image), or glyph.
  const bool app = !slot.live && slot.icon_id != 0 && slot.icon_id == slot.shown_icon_id;
  if (slot.live) {
    lv_obj_clear_flag(slot.value, LV_OBJ_FLAG_HIDDEN);
  } else {
    lv_obj_add_flag(slot.value, LV_OBJ_FLAG_HIDDEN);
  }
  if (app) {
    lv_obj_clear_flag(slot.app_icon, LV_OBJ_FLAG_HIDDEN);
  } else {
    lv_obj_add_flag(slot.app_icon, LV_OBJ_FLAG_HIDDEN);
  }
  if (app || slot.live) {
    lv_obj_add_flag(slot.icon, LV_OBJ_FLAG_HIDDEN);
  } else {
    lv_obj_clear_flag(slot.icon, LV_OBJ_FLAG_HIDDEN);
  }
}

void on_action(lv_event_t* event) {
  if (!is_tap()) return;
  const auto index =
      static_cast<unsigned>(reinterpret_cast<uintptr_t>(lv_event_get_user_data(event)));
  StaticJsonDocument<96> out;
  out["t"] = "qa.press";
  out["v"] = 1;
  out["index"] = index;
  out["layout"] = actions_layout;
  serializeJson(out, Serial);
  Serial.write('\n');
}

// 3×3 grid with 12 px margins and gaps, above the dots or the tab bar.
constexpr int kGap = 12;
constexpr int kCellW = (kWidth - 4 * kGap) / 3;  // 144

void layout_actions(int bottom) {
  const int cell_h = (bottom - 4 * kGap) / 3;      // 136 / 129
  for (size_t i = 0; i < kMaxActions; ++i) {
    lv_obj_set_size(action_slots[i].button, kCellW, cell_h);
    lv_obj_set_pos(action_slots[i].button, kGap + (i % 3) * (kCellW + kGap),
                   kGap + (i / 3) * (cell_h + kGap));
  }
}

void build_actions_page(lv_obj_t* tile) {
  for (size_t i = 0; i < kMaxActions; ++i) {
    ActionSlot& slot = action_slots[i];
    slot.button = lv_btn_create(tile);
    lv_obj_remove_style_all(slot.button);
    lv_obj_set_style_radius(slot.button, 18, 0);
    lv_obj_set_style_bg_opa(slot.button, LV_OPA_COVER, 0);
    lv_obj_set_style_bg_color(slot.button, lv_color_hex(kSurface), 0);
    lv_obj_set_style_outline_width(slot.button, 3, LV_STATE_PRESSED);
    lv_obj_set_style_outline_color(slot.button, lv_color_hex(kInk), LV_STATE_PRESSED);
    lv_obj_set_style_opa(slot.button, LV_OPA_40, LV_STATE_DISABLED);
    lv_obj_add_flag(slot.button, LV_OBJ_FLAG_SCROLL_CHAIN);
    lv_obj_add_event_cb(slot.button, on_action, LV_EVENT_CLICKED,
                        reinterpret_cast<void*>(static_cast<uintptr_t>(i)));
    slot.icon = make_label(slot.button, &font_icons_44, kInk);
    lv_obj_align(slot.icon, LV_ALIGN_CENTER, 0, -14);
    slot.app_icon = lv_img_create(slot.button);
    lv_obj_align(slot.app_icon, LV_ALIGN_CENTER, 0, -16);
    lv_obj_add_flag(slot.app_icon, LV_OBJ_FLAG_HIDDEN);
    slot.value = make_label(slot.button, &font_title_28, kInk, "…");
    lv_obj_set_width(slot.value, kCellW - 12);
    lv_obj_set_style_text_align(slot.value, LV_TEXT_ALIGN_CENTER, 0);
    lv_label_set_long_mode(slot.value, LV_LABEL_LONG_DOT);
    lv_obj_align(slot.value, LV_ALIGN_CENTER, 0, -16);
    lv_obj_add_flag(slot.value, LV_OBJ_FLAG_HIDDEN);
    slot.label = make_label(slot.button, &font_small_14, kInk);
    lv_obj_set_width(slot.label, kCellW - 16);
    lv_obj_set_style_text_align(slot.label, LV_TEXT_ALIGN_CENTER, 0);
    lv_label_set_long_mode(slot.label, LV_LABEL_LONG_DOT);
    lv_obj_align(slot.label, LV_ALIGN_BOTTOM_MID, 0, -14);
    slot.flash = make_plain(slot.button);
    lv_obj_set_size(slot.flash, lv_pct(100), lv_pct(100));
    lv_obj_set_style_radius(slot.flash, 18, 0);
    lv_obj_set_style_bg_opa(slot.flash, LV_OPA_COVER, 0);
    lv_obj_clear_flag(slot.flash, LV_OBJ_FLAG_CLICKABLE);
    lv_obj_center(make_label(slot.flash, &font_icons_44, kInk));
    lv_obj_add_flag(slot.flash, LV_OBJ_FLAG_HIDDEN);
    lv_obj_add_flag(slot.button, LV_OBJ_FLAG_HIDDEN);
  }
  actions_empty = make_label(tile, &font_body_18, kMuted,
                             "No quick actions yet.\nSet them up in Deskscreen on your computer.");
  lv_obj_set_style_text_align(actions_empty, LV_TEXT_ALIGN_CENTER, 0);
  lv_obj_center(actions_empty);
}

void set_actions_enabled(bool enabled) {
  actions_enabled = enabled;
  for (ActionSlot& slot : action_slots) {
    if (enabled) {
      lv_obj_clear_state(slot.button, LV_STATE_DISABLED);
    } else {
      lv_obj_add_state(slot.button, LV_STATE_DISABLED);
    }
  }
}

void apply_actions_layout(uint32_t layout, JsonArrayConst buttons) {
  actions_layout = layout;
  actions_in_folder = false;
  size_t count = 0;
  for (JsonObjectConst button : buttons) {
    if (count >= kMaxActions) break;
    ActionSlot& slot = action_slots[count];
    slot.glyph = button["icon"] | "";
    slot.glyph_active = button["icon_active"] | "";
    slot.icon_id = button["icon_id"] | 0u;
    slot.active_color = button["active_color"] | 0u;
    const bool was_live = slot.live;
    slot.live = button["live"] | false;
    if (slot.live && !was_live) lv_label_set_text(slot.value, "…");
    slot.back = button["back"] | false;
    if (slot.back) actions_in_folder = true;
    lv_label_set_text(slot.label, button["label"] | "");
    slot.color = button["color"] | kSurface;
    slot.toggle = button["toggle"] | false;
    slot.active = false;
    style_action_slot(slot);
    lv_obj_clear_flag(slot.button, LV_OBJ_FLAG_HIDDEN);
    ++count;
  }
  for (size_t i = count; i < kMaxActions; ++i) {
    lv_obj_add_flag(action_slots[i].button, LV_OBJ_FLAG_HIDDEN);
  }
  if (count == 0) {
    lv_obj_clear_flag(actions_empty, LV_OBJ_FLAG_HIDDEN);
  } else {
    lv_obj_add_flag(actions_empty, LV_OBJ_FLAG_HIDDEN);
  }
  set_actions_enabled(actions_enabled);
}

// qa.icon: decode into the button's own buffer; acked after the next render.
void apply_action_icon(JsonObjectConst message) {
  const unsigned index = message["index"] | 255u;
  const uint32_t id = message["id"] | 0u;
  if (index >= kMaxActions) {
    send_icon_ack(index, id, false);
    return;
  }
  ActionSlot& slot = action_slots[index];
  if (id == 0 || id != slot.icon_id) {
    send_icon_ack(index, id, true);  // stale: fine, just not shown
    return;
  }
  if (slot.app_pixels == nullptr) {
    slot.app_pixels = static_cast<uint16_t*>(heap_caps_malloc(
        kAppIconSize * kAppIconSize * sizeof(uint16_t), MALLOC_CAP_SPIRAM));
  }
  const char* data = message["d"] | "";
  std::vector<uint8_t> jpeg;
  const bool ok = slot.app_pixels != nullptr &&
                  desk::base64_decode(data, strlen(data), jpeg) &&
                  decode_jpeg(jpeg.data(), jpeg.size(), slot.app_pixels, kAppIconSize,
                              slot.app_dsc);
  if (ok) {
    lv_img_set_src(slot.app_icon, &slot.app_dsc);
    slot.shown_icon_id = id;
    style_action_slot(slot);
  } else {
    send_log("icon_decode_failed");
  }
  send_icon_ack(index, id, ok);
}

void apply_action_value(JsonObjectConst message) {
  const unsigned index = message["index"] | 255u;
  if (index >= kMaxActions || !for_current_layout(message)) return;
  set_text_if_changed(action_slots[index].value, message["text"] | "");
}

void apply_action_state(JsonObjectConst message) {
  if (!for_current_layout(message)) return;
  const unsigned index = message["index"] | 255u;
  if (index >= kMaxActions) return;
  action_slots[index].active = message["active"] | false;
  style_action_slot(action_slots[index]);
}

void apply_action_result(JsonObjectConst message) {
  if (!for_current_layout(message)) return;
  const unsigned index = message["index"] | 255u;
  if (index >= kMaxActions) return;
  ActionSlot& slot = action_slots[index];
  const bool ok = message["ok"] | false;
  lv_obj_set_style_bg_color(slot.flash, lv_color_hex(ok ? kPos : kNeg), 0);
  lv_label_set_text(lv_obj_get_child(slot.flash, 0), ok ? kIconCheck : kIconClose);
  lv_obj_clear_flag(slot.flash, LV_OBJ_FLAG_HIDDEN);
  slot.flash_until_ms = millis() + kResultFlashMs;
}

void tick_action_flashes(uint32_t now) {
  for (ActionSlot& slot : action_slots) {
    if (slot.flash_until_ms != 0 &&
        static_cast<int32_t>(slot.flash_until_ms - now) <= 0) {
      slot.flash_until_ms = 0;
      lv_obj_add_flag(slot.flash, LV_OBJ_FLAG_HIDDEN);
    }
  }
}

// ---- Focus page ------------------------------------------------------------
constexpr size_t kMaxFocusChoices = 4;
constexpr uint32_t kAlertWakeMs = 30000;
constexpr uint32_t kAlertShowMs = 15000;

desk::FocusTimer focus_timer;
uint32_t focus_sessions_today = 0;
std::array<uint16_t, kMaxFocusChoices> focus_choices{15, 25, 50, 0};

struct FocusPage {
  lv_obj_t* arc;
  lv_obj_t* phase;
  lv_obj_t* time;
  lv_obj_t* round;
  std::array<lv_obj_t*, kMaxFocusChoices> chips;
  lv_obj_t* start;
  lv_obj_t* start_icon;
  lv_obj_t* stop;
  lv_obj_t* skip;
  lv_obj_t* sessions;
} focus_ui{};

lv_obj_t* alert = nullptr;
lv_obj_t* alert_title = nullptr;
lv_obj_t* alert_body = nullptr;
uint32_t alert_until_ms = 0;

void send_focus_events(const desk::FocusEvents& events);

void hide_alert() {
  alert_until_ms = 0;
  lv_anim_del(alert, nullptr);
  lv_obj_add_flag(alert, LV_OBJ_FLAG_HIDDEN);
}

void alert_pulse(void* obj, int32_t value) {
  lv_obj_set_style_bg_opa(static_cast<lv_obj_t*>(obj), static_cast<lv_opa_t>(value), 0);
}

void show_alert(const char* title, const char* body, uint32_t tone) {
  lv_label_set_text(alert_title, title);
  lv_label_set_text(alert_body, body);
  lv_obj_set_style_bg_color(alert, lv_color_hex(tone), 0);
  lv_obj_clear_flag(alert, LV_OBJ_FLAG_HIDDEN);
  lv_obj_move_foreground(alert);
  lv_anim_t anim;
  lv_anim_init(&anim);
  lv_anim_set_var(&anim, alert);
  lv_anim_set_exec_cb(&anim, alert_pulse);
  lv_anim_set_values(&anim, LV_OPA_COVER, LV_OPA_50);
  lv_anim_set_time(&anim, 600);
  lv_anim_set_playback_time(&anim, 600);
  lv_anim_set_repeat_count(&anim, 5);
  lv_anim_start(&anim);
  const uint32_t now = millis();
  alert_until_ms = now + kAlertShowMs;
  backlight.wake(now, kAlertWakeMs);
}

void on_alert_tap(lv_event_t*) { hide_alert(); }

void build_alert() {
  alert = make_plain(lv_layer_top());
  lv_obj_set_size(alert, kWidth, kHeight);
  lv_obj_set_style_bg_opa(alert, LV_OPA_COVER, 0);
  lv_obj_add_flag(alert, LV_OBJ_FLAG_CLICKABLE);
  lv_obj_add_event_cb(alert, on_alert_tap, LV_EVENT_CLICKED, nullptr);
  alert_title = make_label(alert, &font_title_28, kInk);
  lv_obj_align(alert_title, LV_ALIGN_CENTER, 0, -24);
  alert_body = make_label(alert, &font_body_18, kInk);
  lv_obj_align(alert_body, LV_ALIGN_CENTER, 0, 16);
  lv_obj_t* hint = make_label(alert, &font_small_14, kInk, "Tap to dismiss");
  lv_obj_align(hint, LV_ALIGN_BOTTOM_MID, 0, -36);
  lv_obj_add_flag(alert, LV_OBJ_FLAG_HIDDEN);
}

const char* focus_phase_name(desk::FocusPhase phase) {
  switch (phase) {
    case desk::FocusPhase::focus: return "Focus";
    case desk::FocusPhase::short_break: return "Short break";
    case desk::FocusPhase::long_break: return "Long break";
    case desk::FocusPhase::idle: return "Ready";
  }
  return "";
}

void render_focus() {
  const uint32_t now = millis();
  const desk::FocusPhase phase = focus_timer.phase();
  const bool idle = phase == desk::FocusPhase::idle;
  const bool on_break = phase == desk::FocusPhase::short_break ||
                        phase == desk::FocusPhase::long_break;
  const uint32_t remaining =
      idle ? uint32_t(focus_timer.config().focus_min) * 60000u
           : focus_timer.remaining_ms(now);
  // Round up so the display reaches 0:00 exactly when the phase ends.
  const uint32_t seconds = (remaining + 999) / 1000;
  char time_text[12];
  snprintf(time_text, sizeof(time_text), "%u:%02u", unsigned(seconds / 60),
           unsigned(seconds % 60));
  set_text_if_changed(focus_ui.time, time_text);

  const char* name = focus_phase_name(phase);
  set_text_if_changed(focus_ui.phase, focus_timer.paused() ? "Paused" : name);
  const uint32_t tone = on_break ? kBreakTone : kFocusTone;
  lv_obj_set_style_arc_color(focus_ui.arc, lv_color_hex(tone), LV_PART_INDICATOR);
  const uint32_t total = focus_timer.total_ms();
  const int32_t value =
      idle || total == 0 ? 0 : int32_t(uint64_t(total - remaining) * 1000 / total);
  lv_arc_set_value(focus_ui.arc, value);

  const unsigned rounds = focus_timer.config().rounds;
  const unsigned round = phase == desk::FocusPhase::focus
                             ? focus_timer.completed_in_cycle() + 1
                             : focus_timer.completed_in_cycle();
  char round_text[24];
  if (idle) {
    snprintf(round_text, sizeof(round_text), "%u rounds", rounds);
  } else {
    snprintf(round_text, sizeof(round_text), "Round %u of %u",
             round == 0 ? 1u : round, rounds);
  }
  set_text_if_changed(focus_ui.round, round_text);

  const bool running = !idle && !focus_timer.paused();
  set_text_if_changed(focus_ui.start_icon, running ? LV_SYMBOL_PAUSE : LV_SYMBOL_PLAY);
  lv_obj_align(focus_ui.start_icon, LV_ALIGN_CENTER, running ? 0 : 3, 0);
  if (idle) {
    lv_obj_add_state(focus_ui.stop, LV_STATE_DISABLED);
    lv_obj_add_state(focus_ui.skip, LV_STATE_DISABLED);
  } else {
    lv_obj_clear_state(focus_ui.stop, LV_STATE_DISABLED);
    lv_obj_clear_state(focus_ui.skip, LV_STATE_DISABLED);
  }

  for (size_t i = 0; i < kMaxFocusChoices; ++i) {
    lv_obj_t* chip = focus_ui.chips[i];
    if (focus_choices[i] == 0) {
      lv_obj_add_flag(chip, LV_OBJ_FLAG_HIDDEN);
      continue;
    }
    lv_obj_clear_flag(chip, LV_OBJ_FLAG_HIDDEN);
    const bool selected = focus_choices[i] == focus_timer.config().focus_min;
    lv_obj_set_style_bg_color(chip, lv_color_hex(selected ? kInk : kSurface), 0);
    lv_obj_set_style_text_color(lv_obj_get_child(chip, 0),
                                lv_color_hex(selected ? kBg : kInk), 0);
  }

  char sessions_text[40];
  snprintf(sessions_text, sizeof(sessions_text), "%u session%s today",
           unsigned(focus_sessions_today), focus_sessions_today == 1 ? "" : "s");
  set_text_if_changed(focus_ui.sessions, sessions_text);
  backlight.set_focus_active(running);
}

void focus_alerts(const desk::FocusEvents& events) {
  for (const desk::FocusEventRecord& record : events) {
    char body[48];
    if (record.event == desk::FocusEvent::focus_end) {
      ++focus_sessions_today;  // the Mac's count follows in focus.stats
      snprintf(body, sizeof(body), "Take a %u min break", unsigned(record.next_min));
      show_alert("Focus done", body, kBreakTone);
    } else if (record.event == desk::FocusEvent::break_end) {
      snprintf(body, sizeof(body), "%u min of focus", unsigned(record.next_min));
      show_alert("Break over", body, kFocusTone);
    }
  }
}

void handle_focus_events(const desk::FocusEvents& events) {
  if (events.empty()) return;
  send_focus_events(events);
  focus_alerts(events);
  render_focus();
}

void on_focus_start(lv_event_t*) { if (!is_tap()) return; handle_focus_events(focus_timer.toggle(millis())); render_focus(); }
void on_focus_stop(lv_event_t*) { if (!is_tap()) return; handle_focus_events(focus_timer.stop(millis())); render_focus(); }
void on_focus_skip(lv_event_t*) { if (!is_tap()) return; handle_focus_events(focus_timer.skip(millis())); }
void on_focus_chip(lv_event_t* event) {
  if (!is_tap()) return;
  const size_t index = reinterpret_cast<uintptr_t>(lv_event_get_user_data(event));
  if (focus_choices[index] != 0) focus_timer.set_focus_minutes(focus_choices[index]);
  render_focus();
}

lv_obj_t* focus_chips = nullptr;

void layout_focus(bool tabs) {
  // Everything hangs off the ring: full 260 px at y 20, or 230 px at y 10.
  const int arc = tabs ? 230 : 260;
  const int top = tabs ? 10 : 20;
  lv_obj_set_size(focus_ui.arc, arc, arc);
  lv_obj_align(focus_ui.arc, LV_ALIGN_TOP_MID, 0, top);
  lv_obj_align(focus_ui.phase, LV_ALIGN_TOP_MID, 0, top + arc * 19 / 100);
  lv_obj_align(focus_ui.time, LV_ALIGN_TOP_MID, 0, top + arc * 35 / 100);
  lv_obj_align(focus_ui.round, LV_ALIGN_TOP_MID, 0, top + arc * 74 / 100);
  const int chips_y = top + arc + 14;
  lv_obj_align(focus_chips, LV_ALIGN_TOP_MID, 0, chips_y);
  const int controls_y = chips_y + 50;
  lv_obj_align(focus_ui.stop, LV_ALIGN_TOP_MID, -104, controls_y + 4);
  lv_obj_align(focus_ui.start, LV_ALIGN_TOP_MID, 0, controls_y);
  lv_obj_align(focus_ui.skip, LV_ALIGN_TOP_MID, 104, controls_y + 4);
  lv_obj_align(focus_ui.sessions, LV_ALIGN_TOP_MID, 0, controls_y + 80);
}

void build_focus_page(lv_obj_t* tile) {
  // Positions are set by layout_focus().
  focus_ui.arc = lv_arc_create(tile);
  lv_arc_set_rotation(focus_ui.arc, 270);
  lv_arc_set_bg_angles(focus_ui.arc, 0, 360);
  lv_arc_set_range(focus_ui.arc, 0, 1000);
  lv_obj_remove_style(focus_ui.arc, nullptr, LV_PART_KNOB);
  lv_obj_clear_flag(focus_ui.arc, LV_OBJ_FLAG_CLICKABLE);
  lv_obj_set_style_arc_width(focus_ui.arc, 12, LV_PART_MAIN);
  lv_obj_set_style_arc_width(focus_ui.arc, 12, LV_PART_INDICATOR);
  lv_obj_set_style_arc_color(focus_ui.arc, lv_color_hex(kSurface), LV_PART_MAIN);
  lv_obj_set_style_arc_rounded(focus_ui.arc, true, LV_PART_INDICATOR);

  focus_ui.phase = make_label(tile, &font_body_18, kMuted, "Ready");
  focus_ui.time = make_label(tile, &font_digits_72, kInk, "25:00");
  focus_ui.round = make_label(tile, &font_small_14, kMuted, "");

  lv_obj_t* chips = make_plain(tile);
  focus_chips = chips;
  lv_obj_set_size(chips, LV_SIZE_CONTENT, 36);
  lv_obj_set_flex_flow(chips, LV_FLEX_FLOW_ROW);
  lv_obj_set_style_pad_column(chips, 10, 0);
  for (size_t i = 0; i < kMaxFocusChoices; ++i) {
    lv_obj_t* chip = lv_btn_create(chips);
    lv_obj_remove_style_all(chip);
    lv_obj_set_size(chip, 72, 36);
    lv_obj_set_style_radius(chip, 18, 0);
    lv_obj_set_style_bg_opa(chip, LV_OPA_COVER, 0);
    lv_obj_set_ext_click_area(chip, 6);
    lv_obj_add_flag(chip, LV_OBJ_FLAG_SCROLL_CHAIN);
    lv_obj_add_event_cb(chip, on_focus_chip, LV_EVENT_CLICKED,
                        reinterpret_cast<void*>(static_cast<uintptr_t>(i)));
    lv_obj_t* text = make_label(chip, &font_body_18, kInk);
    lv_label_set_text_fmt(text, "%u", unsigned(focus_choices[i]));
    lv_obj_center(text);
    focus_ui.chips[i] = chip;
  }

  focus_ui.stop = make_icon_button(tile, 56, 56, LV_SYMBOL_STOP,
                                   &lv_font_montserrat_20, kSurface, kInk,
                                   LV_OPA_COVER, on_focus_stop);
  focus_ui.start = make_icon_button(tile, 64, 64, LV_SYMBOL_PLAY,
                                    &lv_font_montserrat_28, kInk, kBg,
                                    LV_OPA_COVER, on_focus_start, &focus_ui.start_icon);
  lv_obj_set_style_bg_color(focus_ui.start, lv_color_hex(kMuted), LV_STATE_PRESSED);
  focus_ui.skip = make_icon_button(tile, 56, 56, LV_SYMBOL_NEXT,
                                   &lv_font_montserrat_20, kSurface, kInk,
                                   LV_OPA_COVER, on_focus_skip);

  focus_ui.sessions = make_label(tile, &font_small_14, kMuted, "");
  render_focus();
}

void send_focus_events(const desk::FocusEvents& events) {
  for (const desk::FocusEventRecord& record : events) {
    StaticJsonDocument<160> out;
    out["t"] = "focus.event";
    out["v"] = 1;
    out["event"] = desk::focus_event_name(record.event);
    out["round"] = record.round;
    out["next_min"] = record.next_min;
    serializeJson(out, Serial);
    Serial.write('\n');
  }
}

void apply_focus_config(JsonObjectConst message) {
  desk::FocusConfig config;
  config.focus_min = message["focus_min"] | config.focus_min;
  config.short_min = message["short_min"] | config.short_min;
  config.long_min = message["long_min"] | config.long_min;
  config.rounds = message["rounds"] | config.rounds;
  focus_timer.configure(config);
  focus_choices.fill(0);
  size_t i = 0;
  for (JsonVariantConst choice : message["choices"].as<JsonArrayConst>()) {
    if (i >= kMaxFocusChoices) break;
    focus_choices[i] = choice.as<uint16_t>();
    lv_label_set_text_fmt(lv_obj_get_child(focus_ui.chips[i], 0), "%u",
                          unsigned(focus_choices[i]));
    ++i;
  }
  render_focus();
}

void go_to_page_id(const char* id);

// focus.cmd comes from the Quick actions Focus button: act, then show the timer.
void apply_focus_command(JsonObjectConst message) {
  const char* action = message["action"] | "";
  go_to_page_id("focus");
  if (strcmp(action, "toggle") == 0) {
    handle_focus_events(focus_timer.toggle(millis()));
  } else if (strcmp(action, "stop") == 0) {
    handle_focus_events(focus_timer.stop(millis()));
  }
  render_focus();
}

// ---- Settings page ---------------------------------------------------------
struct SettingRow {
  lv_obj_t* toggle = nullptr;
  lv_obj_t* value = nullptr;   // stepper / choice: the value shown
  lv_obj_t* detail = nullptr;
};
std::array<SettingRow, kSettings.size()> setting_rows{};
lv_obj_t* settings_status = nullptr;

void refresh_settings_status(bool connected) {
  if (settings_status == nullptr) return;
  lv_label_set_text_fmt(settings_status, "deskscreen %s  ·  %s",
                        kFirmwareVersion,
                        connected ? "connected" : "computer offline");
}

void layout_pages();
void render_nav();

const char* idle_title(desk::IdleMode mode) {
  switch (mode) {
    case desk::IdleMode::off: return "Off";
    case desk::IdleMode::photos: return "Photos";
    case desk::IdleMode::clock: break;
  }
  return "Clock";
}

void apply_settings() {
  backlight.set_rules(settings.backlight);
  layout_pages();
  render_nav();
  const auto& b = settings.brightness;
  for (size_t i = 0; i < kSettings.size(); ++i) {
    const SettingDef& def = kSettings[i];
    SettingRow& row = setting_rows[i];
    if (bool* value = toggle_value(def.id); value != nullptr && row.toggle != nullptr) {
      if (*value) {
        lv_obj_add_state(row.toggle, LV_STATE_CHECKED);
      } else {
        lv_obj_clear_state(row.toggle, LV_STATE_CHECKED);
      }
    }
    if (def.id == SettingId::brightness && row.value != nullptr) {
      lv_label_set_text_fmt(row.value, "%u%%", unsigned(b.day_percent));
    }
    if (def.id == SettingId::idle && row.value != nullptr) {
      lv_label_set_text(row.value, idle_title(settings.backlight.idle));
    }
    if (def.id == SettingId::night && row.detail != nullptr) {
      lv_label_set_text_fmt(row.detail, "%02u:%02u–%02u:%02u at %u%%",
                            unsigned(b.night_from_min / 60), unsigned(b.night_from_min % 60),
                            unsigned(b.night_to_min / 60), unsigned(b.night_to_min % 60),
                            unsigned(b.night_percent));
    }
  }
}

// Tells the computer the current settings.
void send_settings() {
  StaticJsonDocument<384> out;
  out["t"] = "settings";
  out["v"] = 1;
  for (const SettingDef& def : kSettings) {
    if (bool* value = toggle_value(def.id)) out[def.key] = *value;
  }
  const auto& b = settings.brightness;
  out["bright"] = b.day_percent;
  out["idle"] = desk::idle_mode_name(settings.backlight.idle);
  out[kSaverOffKey] = settings.backlight.saver_off_min;
  out[kNightBrightKey] = b.night_percent;
  out[kNightFromKey] = b.night_from_min;
  out[kNightToKey] = b.night_to_min;
  serializeJson(out, Serial);
  Serial.write('\n');
}

void set_toggle(const SettingDef& def, bool value) {
  bool* current = toggle_value(def.id);
  if (current == nullptr || *current == value) return;
  *current = value;
  prefs.putBool(def.key, value);
  if (def.id == SettingId::flip) {
    // Every pixel moves, so redraw everything.
    lv_obj_invalidate(lv_scr_act());
    lv_obj_invalidate(lv_layer_top());
  }
}

void set_brightness(int percent) {
  const uint8_t value = clamp_percent(percent, 10);
  if (value == settings.brightness.day_percent) return;
  settings.brightness.day_percent = value;
  prefs.putUChar("bright", value);
}

void saver_mode_changed();

void set_idle_mode(desk::IdleMode mode) {
  if (mode == settings.backlight.idle) return;
  settings.backlight.idle = mode;
  prefs.putUChar("idle", uint8_t(mode));
  saver_mode_changed();
}

void apply_lock();

void settings_changed() {
  apply_settings();
  apply_lock();
  send_settings();
}

void on_setting_row(lv_event_t* event) {
  if (!is_tap()) return;
  const size_t index = reinterpret_cast<uintptr_t>(lv_event_get_user_data(event));
  const SettingDef& def = kSettings[index];
  if (def.kind == SettingKind::toggle) {
    set_toggle(def, !*toggle_value(def.id));
  } else if (def.id == SettingId::idle) {
    set_idle_mode(static_cast<desk::IdleMode>((uint8_t(settings.backlight.idle) + 1) % 3));
  }
  settings_changed();
}

void on_brightness_step(lv_event_t* event) {
  if (!is_tap()) return;
  const int step = int(reinterpret_cast<intptr_t>(lv_event_get_user_data(event)));
  // Steps land on multiples of 10.
  const int current = settings.brightness.day_percent;
  const int next = step > 0 ? (current / kBrightnessStep + 1) * kBrightnessStep
                            : ((current + kBrightnessStep - 1) / kBrightnessStep - 1) * kBrightnessStep;
  set_brightness(next);
  settings_changed();
}

// settings.set from the computer: only the keys present change.
void apply_settings_patch(JsonObjectConst patch) {
  for (const SettingDef& def : kSettings) {
    JsonVariantConst value = patch[def.key];
    if (def.kind == SettingKind::toggle && value.is<bool>()) set_toggle(def, value.as<bool>());
  }
  if (patch["bright"].is<int>()) set_brightness(patch["bright"].as<int>());
  if (patch["idle"].is<const char*>()) set_idle_mode(desk::parse_idle_mode(patch["idle"]));
  auto& b = settings.brightness;
  if (patch[kNightBrightKey].is<int>()) {
    b.night_percent = clamp_percent(patch[kNightBrightKey].as<int>(), 5);
    prefs.putUChar(kNightBrightKey, b.night_percent);
  }
  if (patch[kNightFromKey].is<int>()) {
    b.night_from_min = uint16_t(patch[kNightFromKey].as<int>()) % 1440;
    prefs.putUShort(kNightFromKey, b.night_from_min);
  }
  if (patch[kNightToKey].is<int>()) {
    b.night_to_min = uint16_t(patch[kNightToKey].as<int>()) % 1440;
    prefs.putUShort(kNightToKey, b.night_to_min);
  }
  if (patch[kSaverOffKey].is<int>()) {
    const int minutes = patch[kSaverOffKey].as<int>();
    settings.backlight.saver_off_min = uint16_t(minutes < 0 ? 0 : minutes > 1440 ? 1440 : minutes);
    prefs.putUShort(kSaverOffKey, settings.backlight.saver_off_min);
  }
  settings_changed();
}

lv_obj_t* open_config_row = nullptr;
lv_obj_t* settings_list = nullptr;

void on_open_config(lv_event_t*) { if (is_tap()) send_line("app.open"); }

lv_obj_t* make_row(lv_obj_t* list, int height) {
  lv_obj_t* row = make_plain(list);
  lv_obj_set_size(row, lv_pct(100), height);
  lv_obj_set_style_bg_color(row, lv_color_hex(kSurface), 0);
  lv_obj_set_style_bg_opa(row, LV_OPA_COVER, 0);
  lv_obj_set_style_radius(row, 12, 0);
  // Let vertical drags scroll the list and horizontal ones change page.
  lv_obj_add_flag(row, LV_OBJ_FLAG_SCROLL_CHAIN);
  return row;
}

void make_clickable(lv_obj_t* obj, lv_event_cb_t callback, void* user_data) {
  lv_obj_set_style_bg_color(obj, lv_color_hex(kFaint), LV_STATE_PRESSED);
  lv_obj_add_flag(obj, LV_OBJ_FLAG_CLICKABLE);
  lv_obj_add_flag(obj, LV_OBJ_FLAG_SCROLL_CHAIN);
  lv_obj_add_event_cb(obj, callback, LV_EVENT_CLICKED, user_data);
}

lv_obj_t* make_step_button(lv_obj_t* row, const char* symbol, int step) {
  lv_obj_t* button = make_plain(row);
  lv_obj_set_size(button, 52, 44);
  lv_obj_set_style_radius(button, 10, 0);
  lv_obj_set_style_bg_color(button, lv_color_hex(kFaint), 0);
  lv_obj_set_style_bg_opa(button, LV_OPA_COVER, 0);
  make_clickable(button, on_brightness_step, reinterpret_cast<void*>(static_cast<intptr_t>(step)));
  lv_obj_set_style_bg_color(button, lv_color_hex(kMuted), LV_STATE_PRESSED);
  lv_obj_t* label = make_label(button, &lv_font_montserrat_20, kInk, symbol);
  lv_obj_center(label);
  return button;
}

void build_settings_page(lv_obj_t* tile) {
  lv_obj_t* heading = make_label(tile, &font_title_28, kInk, "Settings");
  lv_obj_set_pos(heading, 24, 16);

  lv_obj_t* list = make_plain(tile);
  settings_list = list;
  lv_obj_set_pos(list, 0, 72);
  lv_obj_add_flag(list, LV_OBJ_FLAG_SCROLLABLE);
  lv_obj_set_scroll_dir(list, LV_DIR_VER);
  lv_obj_set_scrollbar_mode(list, LV_SCROLLBAR_MODE_OFF);
  lv_obj_set_flex_flow(list, LV_FLEX_FLOW_COLUMN);
  lv_obj_set_style_pad_hor(list, 16, 0);
  lv_obj_set_style_pad_row(list, 8, 0);

  for (size_t i = 0; i < kSettings.size(); ++i) {
    const SettingDef& def = kSettings[i];
    if (i == 0 || strcmp(def.group, kSettings[i - 1].group) != 0) {
      lv_obj_t* group = make_label(list, &font_small_14, kMuted, def.group);
      lv_obj_set_style_pad_top(group, i == 0 ? 0 : 10, 0);
      lv_obj_set_style_pad_left(group, 4, 0);
    }
    SettingRow& slot = setting_rows[i];
    lv_obj_t* row = make_row(list, 76);
    void* index = reinterpret_cast<void*>(static_cast<uintptr_t>(i));
    if (def.kind != SettingKind::stepper) make_clickable(row, on_setting_row, index);

    lv_obj_t* title = make_label(row, &font_body_18, kInk, def.title);
    slot.detail = make_label(row, &font_small_14, kMuted, def.detail);
    if (def.detail[0] == '\0' && def.id != SettingId::night) {
      lv_obj_align(title, LV_ALIGN_LEFT_MID, 16, 0);
    } else {
      lv_obj_set_pos(title, 16, 12);
      lv_obj_set_pos(slot.detail, 16, 42);
    }

    if (def.kind == SettingKind::toggle) {
      lv_obj_t* toggle = lv_switch_create(row);
      lv_obj_set_size(toggle, 56, 30);
      lv_obj_align(toggle, LV_ALIGN_RIGHT_MID, -16, 0);
      lv_obj_clear_flag(toggle, LV_OBJ_FLAG_CLICKABLE);  // the row handles taps
      lv_obj_set_style_bg_color(toggle, lv_color_hex(kFaint), LV_PART_MAIN);
      lv_obj_set_style_bg_color(toggle, lv_color_hex(kInk),
                                LV_PART_INDICATOR | LV_STATE_CHECKED);
      lv_obj_set_style_bg_color(toggle, lv_color_hex(kMuted), LV_PART_KNOB);
      lv_obj_set_style_bg_color(toggle, lv_color_hex(kBg),
                                LV_PART_KNOB | LV_STATE_CHECKED);
      lv_obj_set_style_pad_all(toggle, -3, LV_PART_KNOB);
      lv_obj_set_style_anim_time(toggle, 0, 0);
      slot.toggle = toggle;
    } else if (def.kind == SettingKind::stepper) {
      // Right to left: [+] 14 px from the edge, the value, [–].
      lv_obj_t* plus = make_step_button(row, LV_SYMBOL_PLUS, +1);
      lv_obj_align(plus, LV_ALIGN_RIGHT_MID, -14, 0);
      slot.value = make_label(row, &font_body_18, kInk, "");
      lv_obj_set_width(slot.value, 64);
      lv_obj_set_style_text_align(slot.value, LV_TEXT_ALIGN_CENTER, 0);
      lv_obj_align(slot.value, LV_ALIGN_RIGHT_MID, -14 - 52 - 4, 0);
      lv_obj_t* minus = make_step_button(row, LV_SYMBOL_MINUS, -1);
      lv_obj_align(minus, LV_ALIGN_RIGHT_MID, -14 - 52 - 4 - 64 - 4, 0);
    } else {
      lv_obj_t* chevron = make_label(row, &lv_font_montserrat_20, kMuted, LV_SYMBOL_RIGHT);
      lv_obj_align(chevron, LV_ALIGN_RIGHT_MID, -20, 0);
      slot.value = make_label(row, &font_body_18, kInk, "");
      lv_obj_align(slot.value, LV_ALIGN_RIGHT_MID, -48, 0);
    }
  }

  open_config_row = make_row(list, 60);
  lv_obj_set_style_opa(open_config_row, LV_OPA_40, LV_STATE_DISABLED);
  make_clickable(open_config_row, on_open_config, nullptr);
  lv_obj_t* open_title =
      make_label(open_config_row, &font_body_18, kInk, "Open Deskscreen on the computer");
  lv_obj_align(open_title, LV_ALIGN_LEFT_MID, 16, 0);
  lv_obj_t* chevron =
      make_label(open_config_row, &lv_font_montserrat_20, kMuted, LV_SYMBOL_RIGHT);
  lv_obj_align(chevron, LV_ALIGN_RIGHT_MID, -20, 0);

  settings_status = make_label(list, &font_small_14, kMuted, "");
  lv_obj_set_style_pad_top(settings_status, 8, 0);
  lv_obj_set_style_pad_left(settings_status, 4, 0);
  refresh_settings_status(false);
}

// ---- Locked ----------------------------------------------------------------
// While the computer is locked the controls are covered, so nobody can use
// the buttons on an unattended desk. The screensaver and alerts still show.
bool computer_locked = false;
lv_obj_t* lock_view = nullptr;
void close_picker();

bool controls_locked() { return computer_locked && settings.lock; }

void apply_lock() {
  if (lock_view == nullptr) return;
  if (controls_locked()) {
    close_picker();
    lv_obj_clear_flag(lock_view, LV_OBJ_FLAG_HIDDEN);
  } else {
    lv_obj_add_flag(lock_view, LV_OBJ_FLAG_HIDDEN);
  }
}

void build_lock_view() {
  lock_view = make_plain(lv_layer_top());
  lv_obj_set_size(lock_view, kWidth, kHeight);
  lv_obj_set_style_bg_color(lock_view, lv_color_hex(kBg), 0);
  lv_obj_set_style_bg_opa(lock_view, LV_OPA_90, 0);
  lv_obj_add_flag(lock_view, LV_OBJ_FLAG_CLICKABLE);  // swallows taps
  lv_obj_add_flag(lock_view, LV_OBJ_FLAG_HIDDEN);
  lv_obj_t* icon = make_label(lock_view, &font_icons_44, kMuted, "\xEE\xA2\x99");  // lock
  lv_obj_align(icon, LV_ALIGN_CENTER, 0, -56);
  lv_obj_t* title = make_label(lock_view, &font_title_28, kInk, "Computer locked");
  lv_obj_align(title, LV_ALIGN_CENTER, 0, 6);
  lv_obj_t* detail = make_label(lock_view, &font_small_14, kMuted, "Unlock it to use the buttons");
  lv_obj_align(detail, LV_ALIGN_CENTER, 0, 44);
}

// lock: the computer was locked or unlocked.
void apply_computer_lock(JsonObjectConst message) {
  computer_locked = message["locked"] | false;
  apply_lock();
}

// ---- Screensaver -----------------------------------------------------------
// Shown when idle: a clock, or photos the computer sends (with a small clock).
// The first touch only dismisses it (see Backlight::touch).
constexpr int kSaverDrift = 24;  // the clock wanders this far, against burn-in

struct SaverView {
  lv_obj_t* view = nullptr;
  lv_obj_t* photo = nullptr;
  lv_obj_t* clock = nullptr;  // time + suffix + date
  lv_obj_t* time = nullptr;
  lv_obj_t* suffix = nullptr;
  lv_obj_t* date = nullptr;
  int shown_minute = -2;
  bool visible = false;
} saver;

bool clock_h24 = true;
std::string clock_date;
desk::ArtAssembler photo_assembler;
std::array<uint16_t*, 2> photo_pixels{};
std::array<lv_img_dsc_t, 2> photo_dsc{};
int photo_front = 0;
bool photo_shown = false;

bool photos_mode() { return settings.backlight.idle == desk::IdleMode::photos; }

void send_saver_state() {
  StaticJsonDocument<96> out;
  out["t"] = "saver";
  out["v"] = 1;
  out["on"] = saver.visible;
  out["mode"] = desk::idle_mode_name(settings.backlight.idle);
  serializeJson(out, Serial);
  Serial.write('\n');
}

void place_saver_clock(int minute) {
  const bool photo = photos_mode() && photo_shown;
  lv_obj_set_style_text_font(saver.time, photo ? &font_digits_72 : &font_clock_128, 0);
  lv_obj_set_style_text_font(saver.suffix, photo ? &font_body_18 : &font_title_28, 0);
  lv_obj_set_style_bg_opa(saver.clock, photo ? LV_OPA_50 : LV_OPA_TRANSP, 0);
  int dx = 0, dy = 0;
  desk::saver_offset(minute, kSaverDrift, dx, dy);
  if (photo) {
    lv_obj_align(saver.clock, LV_ALIGN_BOTTOM_LEFT, 16 + (dx + kSaverDrift) / 4,
                 -16 - (dy + kSaverDrift) / 4);
  } else {
    lv_obj_align(saver.clock, LV_ALIGN_CENTER, dx, dy);
  }
}

void render_saver(bool force = false) {
  if (!saver.visible) return;
  const int32_t sec = local_clock.sec_of_day(millis());
  const int minute = sec < 0 ? -1 : int(sec / 60);
  if (!force && minute == saver.shown_minute) return;
  saver.shown_minute = minute;
  if (sec < 0) {
    lv_label_set_text(saver.time, "");
    lv_label_set_text(saver.suffix, "");
  } else {
    const desk::ClockText text = desk::format_clock(uint32_t(sec), clock_h24);
    lv_label_set_text(saver.time, text.time.c_str());
    lv_label_set_text(saver.suffix, text.suffix.c_str());
  }
  lv_label_set_text(saver.date, clock_date.c_str());
  if (photos_mode() && photo_shown) {
    lv_obj_clear_flag(saver.photo, LV_OBJ_FLAG_HIDDEN);
  } else {
    lv_obj_add_flag(saver.photo, LV_OBJ_FLAG_HIDDEN);
  }
  place_saver_clock(minute);
}

void show_saver(bool show) {
  if (saver.view == nullptr || show == saver.visible) return;
  saver.visible = show;
  if (show) {
    lv_obj_clear_flag(saver.view, LV_OBJ_FLAG_HIDDEN);
    render_saver(true);
  } else {
    lv_obj_add_flag(saver.view, LV_OBJ_FLAG_HIDDEN);
  }
  send_saver_state();
}

// Clock ↔ photos while it's up: redraw, and tell the computer (photos start/stop).
void saver_mode_changed() {
  if (!saver.visible) return;
  render_saver(true);
  send_saver_state();
}

void build_saver() {
  saver.view = make_plain(lv_layer_top());
  lv_obj_set_size(saver.view, kWidth, kHeight);
  lv_obj_set_style_bg_color(saver.view, lv_color_hex(0x000000), 0);
  lv_obj_set_style_bg_opa(saver.view, LV_OPA_COVER, 0);
  lv_obj_add_flag(saver.view, LV_OBJ_FLAG_HIDDEN);

  saver.photo = lv_img_create(saver.view);
  lv_obj_center(saver.photo);
  lv_obj_add_flag(saver.photo, LV_OBJ_FLAG_HIDDEN);

  saver.clock = make_plain(saver.view);
  lv_obj_set_size(saver.clock, LV_SIZE_CONTENT, LV_SIZE_CONTENT);
  lv_obj_set_style_bg_color(saver.clock, lv_color_hex(0x000000), 0);
  lv_obj_set_style_radius(saver.clock, 16, 0);
  lv_obj_set_style_pad_all(saver.clock, 12, 0);
  lv_obj_set_flex_flow(saver.clock, LV_FLEX_FLOW_COLUMN);
  lv_obj_set_flex_align(saver.clock, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_CENTER,
                        LV_FLEX_ALIGN_CENTER);
  lv_obj_t* line = make_plain(saver.clock);
  lv_obj_set_size(line, LV_SIZE_CONTENT, LV_SIZE_CONTENT);
  lv_obj_set_flex_flow(line, LV_FLEX_FLOW_ROW);
  lv_obj_set_flex_align(line, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_END, LV_FLEX_ALIGN_END);
  lv_obj_set_style_pad_column(line, 8, 0);
  saver.time = make_label(line, &font_clock_128, kInk, "");
  saver.suffix = make_label(line, &font_title_28, kMuted, "");
  lv_obj_set_style_pad_bottom(saver.suffix, 18, 0);
  saver.date = make_label(saver.clock, &font_body_18, kMuted, "");
  lv_obj_set_style_pad_top(saver.date, 6, 0);
}

// time: the computer's local time of day, format and date (every minute).
void apply_time(JsonObjectConst message) {
  local_clock.set(message["sec"] | 0u, millis());
  clock_h24 = message["h24"] | true;
  clock_date = message["date"] | "";
  render_saver(true);
}

bool decode_photo(const std::vector<uint8_t>& jpeg) {
  for (auto& buffer : photo_pixels) {
    if (buffer == nullptr) {
      buffer = static_cast<uint16_t*>(
          heap_caps_malloc(kWidth * kHeight * sizeof(uint16_t), MALLOC_CAP_SPIRAM));
      if (buffer == nullptr) return false;
    }
  }
  const int back = 1 - photo_front;
  if (!decode_jpeg(jpeg.data(), jpeg.size(), photo_pixels[back], kWidth, photo_dsc[back])) {
    return false;
  }
  lv_img_set_src(saver.photo, &photo_dsc[back]);
  lv_obj_center(saver.photo);
  photo_front = back;
  photo_shown = true;
  render_saver(true);
  return true;
}

// saver.photo: chunks of one 480×480 JPEG, acked like album art.
void apply_photo_chunk(JsonObjectConst chunk) {
  const uint32_t id = chunk["id"] | 0u;
  const uint32_t offset = chunk["ofs"] | 0u;
  const char* data = chunk["d"] | "";
  std::vector<uint8_t> bytes;
  if (!desk::base64_decode(data, strlen(data), bytes)) {
    send_art_ack(id, offset, false, AckKind::photo);
    return;
  }
  const auto result = photo_assembler.accept(id, chunk["len"] | 0u, offset, bytes);
  if (result == desk::ArtAssembler::Result::rejected) {
    send_art_ack(id, offset, false, AckKind::photo);
    return;
  }
  if (result == desk::ArtAssembler::Result::complete && !decode_photo(photo_assembler.data())) {
    send_log("photo_decode_failed");
  }
  send_art_ack(id, offset, true, AckKind::photo);
}

// ---- Shell -----------------------------------------------------------------
// Pages change by flicking (always), the tab bar, tapping the dots, or the
// hold-for-picker overlay; the last three are settings.
constexpr int kTabBarH = 44;
constexpr int kDotsH = 24;

size_t current_page = 0;
lv_obj_t* tab_bar = nullptr;
std::array<lv_obj_t*, kPages.size()> tab_icons{};
lv_obj_t* picker = nullptr;
std::array<lv_obj_t*, kPages.size()> picker_buttons{};

int content_bottom() { return settings.nav_tabs ? kHeight - kTabBarH : kHeight - kDotsH; }

void layout_pages() {
  layout_music(settings.nav_tabs);
  layout_actions(content_bottom());
  layout_focus(settings.nav_tabs);
  lv_obj_set_size(settings_list, kWidth, content_bottom() - 72);
}

void render_nav() {
  if (tab_bar == nullptr) return;
  for (size_t i = 0; i < kPages.size(); ++i) {
    const bool current = i == current_page;
    lv_obj_t* dot = lv_obj_get_child(lv_obj_get_child(dots, int32_t(i)), 0);
    lv_obj_set_style_bg_color(dot, lv_color_hex(current ? kInk : kFaint), 0);
    lv_obj_set_width(dot, current ? 18 : 6);
    lv_obj_set_style_text_color(tab_icons[i], lv_color_hex(current ? kInk : kMuted), 0);
    lv_obj_set_style_bg_opa(lv_obj_get_parent(tab_icons[i]),
                            current ? LV_OPA_COVER : LV_OPA_TRANSP, 0);
  }
  if (settings.nav_tabs) {
    lv_obj_clear_flag(tab_bar, LV_OBJ_FLAG_HIDDEN);
    lv_obj_add_flag(dots, LV_OBJ_FLAG_HIDDEN);
  } else {
    lv_obj_add_flag(tab_bar, LV_OBJ_FLAG_HIDDEN);
    lv_obj_clear_flag(dots, LV_OBJ_FLAG_HIDDEN);
  }
  for (size_t i = 0; i < kPages.size(); ++i) {
    lv_obj_t* hit = lv_obj_get_child(dots, int32_t(i));
    if (settings.nav_dots) {
      lv_obj_add_flag(hit, LV_OBJ_FLAG_CLICKABLE);
    } else {
      lv_obj_clear_flag(hit, LV_OBJ_FLAG_CLICKABLE);
    }
  }
}

void go_to_page(size_t index, bool animate = true) {
  if (index >= kPages.size()) return;
  current_page = index;
  lv_obj_set_tile(tileview, tiles[index], animate ? LV_ANIM_ON : LV_ANIM_OFF);
  render_nav();
}

String saved_page;

void go_to_page_id(const char* id) {
  for (size_t i = 0; i < kPages.size(); ++i) {
    if (strcmp(kPages[i].id, id) == 0 && i != current_page) go_to_page(i);
  }
}

// Flash writes stall the UART interrupt long enough to drop incoming bytes at
// 1 Mbaud, so only write when the page really changed.
void on_page_changed(lv_event_t*) {
  const lv_obj_t* active = lv_tileview_get_tile_act(tileview);
  for (size_t i = 0; i < tiles.size(); ++i) {
    if (tiles[i] != active) continue;
    // Leaving Quick actions from inside a folder: next time, start at the top.
    if (strcmp(kPages[i].id, "actions") != 0 && actions_in_folder) send_line("qa.home");
    current_page = i;
    if (saved_page != kPages[i].id) {
      saved_page = kPages[i].id;
      prefs.putString("page", saved_page);
    }
  }
  render_nav();
}

void on_nav_target(lv_event_t* event) {
  if (!is_tap()) return;
  go_to_page(reinterpret_cast<uintptr_t>(lv_event_get_user_data(event)));
}

void close_picker() { lv_obj_add_flag(picker, LV_OBJ_FLAG_HIDDEN); }

void open_picker() {
  for (size_t i = 0; i < kPages.size(); ++i) {
    lv_obj_set_style_outline_width(picker_buttons[i], i == current_page ? 3 : 0, 0);
  }
  lv_obj_clear_flag(picker, LV_OBJ_FLAG_HIDDEN);
  lv_obj_move_foreground(picker);
}

void on_picker_target(lv_event_t* event) {
  if (!is_tap()) return;
  close_picker();
  go_to_page(reinterpret_cast<uintptr_t>(lv_event_get_user_data(event)));
}

void on_picker_backdrop(lv_event_t*) {
  if (is_tap()) close_picker();
}

void build_nav() {
  // Tab bar.
  tab_bar = make_plain(lv_layer_top());
  lv_obj_set_size(tab_bar, kWidth, kTabBarH);
  lv_obj_align(tab_bar, LV_ALIGN_BOTTOM_MID, 0, 0);
  lv_obj_set_style_bg_color(tab_bar, lv_color_hex(kBg), 0);
  lv_obj_set_style_bg_opa(tab_bar, LV_OPA_COVER, 0);
  lv_obj_set_style_border_side(tab_bar, LV_BORDER_SIDE_TOP, 0);
  lv_obj_set_style_border_width(tab_bar, 1, 0);
  lv_obj_set_style_border_color(tab_bar, lv_color_hex(kFaint), 0);
  const int tab_w = kWidth / int(kPages.size());
  for (size_t i = 0; i < kPages.size(); ++i) {
    lv_obj_t* tab = make_plain(tab_bar);
    lv_obj_set_size(tab, tab_w, kTabBarH);
    lv_obj_set_pos(tab, int(i) * tab_w, 0);
    lv_obj_add_flag(tab, LV_OBJ_FLAG_CLICKABLE);
    lv_obj_add_event_cb(tab, on_nav_target, LV_EVENT_CLICKED,
                        reinterpret_cast<void*>(static_cast<uintptr_t>(i)));
    lv_obj_set_style_bg_color(tab, lv_color_hex(kSurface), 0);
    tab_icons[i] = make_label(tab, &font_icons_24, kMuted, kPages[i].icon);
    lv_obj_center(tab_icons[i]);
  }

  // Page dots, each inside a larger tap target.
  dots = make_plain(lv_layer_top());
  lv_obj_set_size(dots, LV_SIZE_CONTENT, kDotsH);
  lv_obj_set_flex_flow(dots, LV_FLEX_FLOW_ROW);
  lv_obj_align(dots, LV_ALIGN_BOTTOM_MID, 0, 0);
  for (size_t i = 0; i < kPages.size(); ++i) {
    lv_obj_t* hit = make_plain(dots);
    lv_obj_set_size(hit, 44, kDotsH);
    lv_obj_add_event_cb(hit, on_nav_target, LV_EVENT_CLICKED,
                        reinterpret_cast<void*>(static_cast<uintptr_t>(i)));
    lv_obj_t* dot = make_plain(hit);
    lv_obj_set_size(dot, 6, 6);
    lv_obj_set_style_radius(dot, 3, 0);
    lv_obj_set_style_bg_opa(dot, LV_OPA_COVER, 0);
    lv_obj_center(dot);
    lv_obj_clear_flag(dot, LV_OBJ_FLAG_CLICKABLE);
  }

  // Hold-for-picker overlay: 2×2 big page buttons.
  picker = make_plain(lv_layer_top());
  lv_obj_set_size(picker, kWidth, kHeight);
  lv_obj_set_style_bg_color(picker, lv_color_hex(kBg), 0);
  lv_obj_set_style_bg_opa(picker, LV_OPA_90, 0);
  lv_obj_add_flag(picker, LV_OBJ_FLAG_CLICKABLE);
  lv_obj_add_event_cb(picker, on_picker_backdrop, LV_EVENT_CLICKED, nullptr);
  lv_obj_t* heading = make_label(picker, &font_body_18, kMuted, "Go to");
  lv_obj_align(heading, LV_ALIGN_TOP_MID, 0, 24);
  for (size_t i = 0; i < kPages.size(); ++i) {
    lv_obj_t* button = make_plain(picker);
    picker_buttons[i] = button;
    lv_obj_set_size(button, 200, 170);
    lv_obj_set_pos(button, 30 + int(i % 2) * 220, 66 + int(i / 2) * 190);
    lv_obj_set_style_radius(button, 18, 0);
    lv_obj_set_style_bg_color(button, lv_color_hex(kSurface), 0);
    lv_obj_set_style_bg_opa(button, LV_OPA_COVER, 0);
    lv_obj_set_style_bg_color(button, lv_color_hex(kFaint), LV_STATE_PRESSED);
    lv_obj_set_style_outline_color(button, lv_color_hex(kInk), 0);
    lv_obj_add_flag(button, LV_OBJ_FLAG_CLICKABLE);
    lv_obj_add_event_cb(button, on_picker_target, LV_EVENT_CLICKED,
                        reinterpret_cast<void*>(static_cast<uintptr_t>(i)));
    lv_obj_t* icon = make_label(button, &font_icons_44, kInk, kPages[i].icon);
    lv_obj_align(icon, LV_ALIGN_CENTER, 0, -18);
    lv_obj_t* name = make_label(button, &font_body_18, kInk, kPages[i].name);
    lv_obj_align(name, LV_ALIGN_CENTER, 0, 36);
  }
  lv_obj_add_flag(picker, LV_OBJ_FLAG_HIDDEN);
}

// Whether `point` is on a folder's Back button on the Quick actions page.
bool on_back_button(desk::Point point) {
  if (strcmp(kPages[current_page].id, "actions") != 0) return false;
  for (const ActionSlot& slot : action_slots) {
    if (!slot.back || lv_obj_has_flag(slot.button, LV_OBJ_FLAG_HIDDEN)) continue;
    lv_area_t area;
    lv_obj_get_coords(slot.button, &area);
    if (point.x >= area.x1 && point.x <= area.x2 && point.y >= area.y1 &&
        point.y <= area.y2) {
      return true;
    }
  }
  return false;
}

void handle_navigation() {
  if (controls_locked()) {
    pending_picker = false;
    pending_page_step = 0;
    return;
  }
  if (pending_picker) {
    pending_picker = false;
    // Holding Back jumps to the top grid instead of opening the page picker.
    if (on_back_button(gesture.start())) {
      send_line("qa.home");
    } else {
      open_picker();
    }
  }
  if (pending_page_step != 0) {
    const int step = pending_page_step;
    pending_page_step = 0;
    // No paging behind an open picker or alert.
    if (!lv_obj_has_flag(picker, LV_OBJ_FLAG_HIDDEN)) return;
    const int target = int(current_page) + step;
    if (target >= 0 && target < int(kPages.size())) go_to_page(size_t(target));
  }
}

void build_shell() {
  lv_obj_t* screen = lv_scr_act();
  lv_obj_set_style_bg_color(screen, lv_color_hex(kBg), 0);

  tileview = lv_tileview_create(screen);
  lv_obj_set_style_bg_color(tileview, lv_color_hex(kBg), 0);
  lv_obj_set_scrollbar_mode(tileview, LV_SCROLLBAR_MODE_OFF);
  for (size_t i = 0; i < kPages.size(); ++i) {
    lv_dir_t dir = LV_DIR_NONE;
    if (i > 0) dir |= LV_DIR_LEFT;
    if (i + 1 < kPages.size()) dir |= LV_DIR_RIGHT;
    tiles[i] = lv_tileview_add_tile(tileview, static_cast<uint8_t>(i), 0, dir);
    lv_obj_clear_flag(tiles[i], LV_OBJ_FLAG_SCROLLABLE);
    kPages[i].build(tiles[i]);
  }
  lv_obj_add_event_cb(tileview, on_page_changed, LV_EVENT_VALUE_CHANGED, nullptr);
  // Pages move by flick detection (track_press), not by dragging, which
  // needed half a screen of travel to stick.
  lv_obj_clear_flag(tileview, LV_OBJ_FLAG_SCROLLABLE);
  build_nav();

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
  // Tiles have no size until layout runs; scrolling to one before that is a no-op.
  lv_obj_update_layout(tileview);
  for (size_t i = 0; i < kPages.size(); ++i) {
    if (saved_page == kPages[i].id) go_to_page(i, false);
  }
  render_nav();
}

void apply_connection(bool connected) {
  if (connected) {
    lv_obj_add_flag(offline_badge, LV_OBJ_FLAG_HIDDEN);
  } else {
    lv_obj_clear_flag(offline_badge, LV_OBJ_FLAG_HIDDEN);
  }
  set_controls_enabled(connected);
  set_actions_enabled(connected);
  if (connected) {
    lv_obj_clear_state(open_config_row, LV_STATE_DISABLED);
  } else {
    lv_obj_add_state(open_config_row, LV_STATE_DISABLED);
  }
  refresh_settings_status(connected);
  if (connected) send_saver_state();
  // Without the computer its lock state is unknown (and the buttons are off anyway).
  if (!connected) {
    computer_locked = false;
    apply_lock();
  }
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
  } else if (strcmp(type, "qa.layout") == 0) {
    apply_actions_layout(doc["id"] | 0u, doc["buttons"].as<JsonArrayConst>());
  } else if (strcmp(type, "qa.icon") == 0) {
    apply_action_icon(message);
  } else if (strcmp(type, "qa.value") == 0) {
    apply_action_value(message);
  } else if (strcmp(type, "qa.state") == 0) {
    apply_action_state(message);
  } else if (strcmp(type, "qa.result") == 0) {
    apply_action_result(message);
  } else if (strcmp(type, "focus.config") == 0) {
    apply_focus_config(message);
  } else if (strcmp(type, "focus.stats") == 0) {
    focus_sessions_today = doc["today"] | 0u;
    render_focus();
  } else if (strcmp(type, "focus.cmd") == 0) {
    apply_focus_command(message);
  } else if (strcmp(type, "lock") == 0) {
    apply_computer_lock(message);
  } else if (strcmp(type, "time") == 0) {
    apply_time(message);
  } else if (strcmp(type, "saver.photo") == 0) {
    apply_photo_chunk(message);
  } else if (strcmp(type, "settings.set") == 0) {
    apply_settings_patch(message);
  } else if (strcmp(type, "debug.snap") == 0) {
    send_snapshot();
  } else if (strcmp(type, "debug.touchlog") == 0) {
    touch_log = doc["on"] | false;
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
    injected.from.x = injected.to.x = doc["x"] | 0;
    injected.from.y = injected.to.y = doc["y"] | 0;
    injected.start_ms = millis();
    injected.duration_ms = doc["ms"] | 120u;
  } else if (strcmp(type, "debug.swipe") == 0) {
    injected.from.x = doc["x1"] | 0;
    injected.from.y = doc["y1"] | 0;
    injected.to.x = doc["x2"] | 0;
    injected.to.y = doc["y2"] | 0;
    injected.start_ms = millis();
    injected.duration_ms = 250;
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
  load_settings();

  ledcSetup(kBacklightChannel, kBacklightHz, 8);
  ledcAttachPin(kBacklightPin, kBacklightChannel);
  ledcWrite(kBacklightChannel, 0);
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
  build_lock_view();
  build_saver();
  build_alert();
  apply_settings();
  apply_connection(false);
  lv_timer_handler();
  update_backlight();
  send_ready();
  send_settings();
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
    send_settings();
    last_ready_ms = now;
  }
  static uint32_t last_progress_ms = 0;
  if (now - last_progress_ms >= 250) {
    render_progress();
    handle_focus_events(focus_timer.tick(now));
    render_focus();
    last_progress_ms = now;
  }
  tick_action_flashes(now);
  handle_navigation();
  if (alert_until_ms != 0 && static_cast<int32_t>(alert_until_ms - now) <= 0) {
    hide_alert();
  }
  update_backlight();
  render_saver();
  lv_timer_handler();
  flush_art_ack();
  delay(2);
}
