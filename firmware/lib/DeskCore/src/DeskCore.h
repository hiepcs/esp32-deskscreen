// Pure device logic, unit-tested natively (`pio test -e native`).
#pragma once

#include <cstddef>
#include <cstdint>
#include <string>
#include <vector>

namespace desk {

constexpr uint32_t kOfflineAfterMs = 6000;
constexpr uint32_t kBacklightOfflineGraceMs = 30000;
constexpr uint32_t kTouchWakeMs = 30000;

enum class Playback { unknown, playing, paused, idle };

Playback parse_playback(const char* state);

// "m:ss" or "h:mm:ss".
std::string format_time(uint32_t ms);

// Decodes standard base64 into `out` (appends). False on invalid input.
bool base64_decode(const char* text, size_t length, std::vector<uint8_t>& out);
// Encodes `length` bytes as standard padded base64 (appends to `out`).
void base64_encode(const uint8_t* data, size_t length, std::string& out);

// Advances the track position locally between host updates.
class ProgressClock {
 public:
  void set(uint32_t pos_ms, uint32_t dur_ms, bool playing, uint32_t now_ms);
  uint32_t position(uint32_t now_ms) const;
  uint32_t duration() const { return dur_ms_; }

 private:
  uint32_t pos_ms_ = 0;
  uint32_t dur_ms_ = 0;
  uint32_t at_ms_ = 0;
  bool playing_ = false;
};

// Collects np.art chunks for one image id; any gap or mismatch restarts.
class ArtAssembler {
 public:
  enum class Result { pending, complete, rejected };
  static constexpr uint32_t kMaxBytes = 96 * 1024;

  Result accept(uint32_t id, uint32_t total, uint32_t offset,
                const std::vector<uint8_t>& bytes);
  uint32_t id() const { return id_; }
  const std::vector<uint8_t>& data() const { return data_; }

 private:
  uint32_t id_ = 0;
  uint32_t total_ = 0;
  std::vector<uint8_t> data_;
};

// What the screen shows when idle (nothing played for 10 minutes).
enum class IdleMode : uint8_t { off, clock, photos };

IdleMode parse_idle_mode(const char* text);  // unknown → clock
const char* idle_mode_name(IdleMode mode);

// Which conditions turn the backlight off.
struct BacklightRules {
  IdleMode idle = IdleMode::clock;
  // The screensaver turns off after this many minutes (0 = never).
  uint16_t saver_off_min = 60;
  bool off_when_display_asleep = true;
  bool off_when_offline = true;
};

enum class ScreenState : uint8_t { off, on, saver };

// Brightness: a day level, and a night level between two times of day.
struct BrightnessRules {
  uint8_t day_percent = 100;  // 10–100
  bool dim_at_night = true;
  uint8_t night_percent = 20;  // 5–100
  uint16_t night_from_min = 22 * 60;  // minutes after midnight
  uint16_t night_to_min = 7 * 60;
};

// True if `minute` is in [from, to), wrapping past midnight.
bool in_window(uint16_t minute, uint16_t from, uint16_t to);
// The backlight level for `state`; `minute_of_day` < 0 = time unknown (day).
uint8_t brightness_percent(ScreenState state, const BrightnessRules& rules, int minute_of_day);
// 8-bit PWM duty for a perceived brightness (gamma 2), never 0 unless 0%.
uint8_t pwm_duty(uint8_t percent);

// Local time of day from the host's `time` messages, advanced with millis.
class LocalClock {
 public:
  void set(uint32_t sec_of_day, uint32_t now_ms);
  bool known() const { return known_; }
  // -1 when unknown.
  int32_t sec_of_day(uint32_t now_ms) const;
  int minute_of_day(uint32_t now_ms) const;

 private:
  bool known_ = false;
  uint32_t base_sec_ = 0;
  uint32_t base_ms_ = 0;
};

// "21:05" (24 h) or "9:05" + "PM".
struct ClockText {
  std::string time;
  std::string suffix;
};
ClockText format_clock(uint32_t sec_of_day, bool h24);
// A small drift of the clock each minute (pixels, both within ±range).
void saver_offset(int minute, int range, int& dx, int& dy);

// 180° flip: maps a point between panel and logical coordinates (its own
// inverse), and the top-left of a rectangle drawn flipped.
struct Flip {
  static int point(int value, int size) { return size - 1 - value; }
  static int rect_origin(int far_edge, int size) { return size - 1 - far_edge; }
};

// Reverses a w×h pixel block in place = the same block rotated 180°.
void rotate_block_180(uint16_t* pixels, size_t count);

// ---- Touch ---------------------------------------------------------------------
struct Point {
  int x = 0;
  int y = 0;
  Point() = default;
  Point(int x_, int y_) : x(x_), y(y_) {}
};

// The GT911 driver reports "no touch" whenever the chip has no fresh sample
// yet, even with a finger still down. A release only counts after this long
// without a sample (90 ms: three reads at the old 30 ms period), however
// often the board reads the chip; shorter gaps keep the last point.
class TouchDebounce {
 public:
  static constexpr uint32_t kReleaseMs = 90;
  // Returns whether the touch is down; updates `point` to the one to report.
  bool feed(bool touched, Point& point, uint32_t now_ms);
  uint16_t gaps() const { return gaps_; }  // bridged empty reads this press

 private:
  bool down_ = false;
  uint32_t last_sample_ms_ = 0;
  uint16_t gaps_ = 0;
  Point last_;
};

// Taps, flicks and holds from a stream of (pressed, point, time) samples.
class Gesture {
 public:
  static constexpr int kTapSlopPx = 20;    // more movement = not a tap
  static constexpr int kHoldSlopPx = 40;   // fingertips roll while holding
  static constexpr uint32_t kHoldMs = 700;
  static constexpr int kFlickMinPx = 50;
  static constexpr uint32_t kFlickMaxMs = 800;
  // A slower sideways drag changes page too once it covers a third of the screen.
  static constexpr int kDragMinPx = 160;

  struct Events {
    bool hold = false;   // fired once, while still pressed
    int page_step = 0;   // on release: +1 next page, -1 previous
    bool released = false;
  };

  Events update(bool pressed, Point point, uint32_t now_ms, bool hold_enabled);
  // Whether the click LVGL delivers for this press should act.
  bool is_tap() const { return max_move_ <= kTapSlopPx && !held_; }
  uint32_t duration_ms() const { return last_ms_ - start_ms_; }
  int max_move() const { return max_move_; }
  Point start() const { return start_; }
  bool held() const { return held_; }

 private:
  bool down_ = false;
  bool held_ = false;
  Point start_;
  Point last_;
  uint32_t start_ms_ = 0;
  uint32_t last_ms_ = 0;
  int max_move_ = 0;
};

// ---- Focus timer (Pomodoro) --------------------------------------------------
enum class FocusPhase { idle, focus, short_break, long_break };
// paused / resumed are only reported for focus sessions, not breaks.
enum class FocusEvent {
  focus_start, focus_end, break_start, break_end, stopped, paused, resumed
};

const char* focus_event_name(FocusEvent event);

struct FocusConfig {
  uint16_t focus_min = 25;
  uint16_t short_min = 5;
  uint16_t long_min = 15;
  uint8_t rounds = 4;  // focus sessions before a long break
};

struct FocusEventRecord {
  FocusEvent event;
  uint8_t round;      // completed focus sessions in the current cycle
  uint16_t next_min;  // length of the phase that follows, 0 if none
};

using FocusEvents = std::vector<FocusEventRecord>;

class FocusTimer {
 public:
  // Lengths apply from the next phase that starts.
  void configure(const FocusConfig& config) { config_ = config; }
  void set_focus_minutes(uint16_t minutes) { config_.focus_min = minutes; }
  const FocusConfig& config() const { return config_; }

  // Idle → start focus; running → pause; paused → resume.
  FocusEvents toggle(uint32_t now_ms);
  FocusEvents stop(uint32_t now_ms);
  // End the current phase early. A skipped focus doesn't count as done.
  FocusEvents skip(uint32_t now_ms);
  // Advances to the next phase when the current one runs out.
  FocusEvents tick(uint32_t now_ms);

  FocusPhase phase() const { return phase_; }
  bool paused() const { return paused_; }
  bool active() const { return phase_ != FocusPhase::idle; }
  uint32_t remaining_ms(uint32_t now_ms) const;
  uint32_t total_ms() const { return total_ms_; }
  uint8_t completed_in_cycle() const { return completed_; }

 private:
  void begin(FocusPhase phase, uint32_t now_ms);
  uint16_t minutes_for(FocusPhase phase) const;
  FocusPhase break_after_focus() const;
  void finish_phase(bool completed, uint32_t now_ms, FocusEvents& events);

  FocusConfig config_;
  FocusPhase phase_ = FocusPhase::idle;
  bool paused_ = false;
  uint32_t end_ms_ = 0;
  uint32_t paused_remaining_ms_ = 0;
  uint32_t total_ms_ = 0;
  uint8_t completed_ = 0;
};

class Backlight {
 public:
  void set_rules(const BacklightRules& rules) { rules_ = rules; }
  // A running focus timer keeps the screen on (except when the Mac's display
  // sleeps and that rule is on).
  void set_focus_active(bool active) { focus_active_ = active; }
  // Turn on for `ms` regardless of the rules (e.g. a timer alert).
  void wake(uint32_t now_ms, uint32_t ms);
  void host_line(uint32_t now_ms);
  void set_display_asleep(bool asleep) { display_asleep_ = asleep; }
  void set_playback(Playback playback, uint32_t now_ms);
  // Returns true if this touch should only wake the screen (not be acted on):
  // it was off or showing the screensaver.
  bool touch(uint32_t now_ms);
  bool connected(uint32_t now_ms) const;
  ScreenState state(uint32_t now_ms) const;
  // Lit at all (pages or screensaver).
  bool on(uint32_t now_ms) const { return state(now_ms) != ScreenState::off; }

 private:
  BacklightRules rules_;
  bool focus_active_ = false;
  bool has_host_ = false;
  uint32_t last_host_ms_ = 0;
  bool display_asleep_ = false;
  Playback playback_ = Playback::unknown;
  uint32_t idle_since_ms_ = 0;
  bool woken_ = false;
  uint32_t wake_until_ms_ = 0;
  bool wants_off(uint32_t now_ms) const;
  bool idle(uint32_t now_ms) const;
};

}  // namespace desk
