#include "DeskCore.h"

#include <cstdio>
#include <cstdlib>
#include <cstring>

namespace desk {

Playback parse_playback(const char* state) {
  if (state == nullptr) return Playback::unknown;
  if (std::strcmp(state, "playing") == 0) return Playback::playing;
  if (std::strcmp(state, "paused") == 0) return Playback::paused;
  if (std::strcmp(state, "idle") == 0) return Playback::idle;
  return Playback::unknown;
}

std::string format_time(uint32_t ms) {
  const uint32_t total = ms / 1000;
  const uint32_t hours = total / 3600;
  const uint32_t minutes = total / 60 % 60;
  const uint32_t seconds = total % 60;
  char text[16];
  if (hours > 0) {
    std::snprintf(text, sizeof(text), "%u:%02u:%02u", (unsigned)hours,
                  (unsigned)minutes, (unsigned)seconds);
  } else {
    std::snprintf(text, sizeof(text), "%u:%02u", (unsigned)minutes,
                  (unsigned)seconds);
  }
  return text;
}

namespace {
int base64_value(char c) {
  if (c >= 'A' && c <= 'Z') return c - 'A';
  if (c >= 'a' && c <= 'z') return c - 'a' + 26;
  if (c >= '0' && c <= '9') return c - '0' + 52;
  if (c == '+') return 62;
  if (c == '/') return 63;
  return -1;
}
}  // namespace

bool base64_decode(const char* text, size_t length, std::vector<uint8_t>& out) {
  if (length % 4 != 0) return false;
  for (size_t i = 0; i < length; i += 4) {
    int values[4];
    int padding = 0;
    for (int j = 0; j < 4; ++j) {
      const char c = text[i + j];
      if (c == '=') {
        if (i + 4 != length || j < 2) return false;
        values[j] = 0;
        ++padding;
      } else {
        if (padding > 0) return false;
        values[j] = base64_value(c);
        if (values[j] < 0) return false;
      }
    }
    const uint32_t triple = (values[0] << 18) | (values[1] << 12) |
                            (values[2] << 6) | values[3];
    out.push_back(static_cast<uint8_t>(triple >> 16));
    if (padding < 2) out.push_back(static_cast<uint8_t>(triple >> 8));
    if (padding < 1) out.push_back(static_cast<uint8_t>(triple));
  }
  return true;
}

void base64_encode(const uint8_t* data, size_t length, std::string& out) {
  static const char kAlphabet[] =
      "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  for (size_t i = 0; i < length; i += 3) {
    const size_t left = length - i;
    const uint32_t triple = (uint32_t(data[i]) << 16) |
                            (left > 1 ? uint32_t(data[i + 1]) << 8 : 0) |
                            (left > 2 ? uint32_t(data[i + 2]) : 0);
    out.push_back(kAlphabet[(triple >> 18) & 63]);
    out.push_back(kAlphabet[(triple >> 12) & 63]);
    out.push_back(left > 1 ? kAlphabet[(triple >> 6) & 63] : '=');
    out.push_back(left > 2 ? kAlphabet[triple & 63] : '=');
  }
}

void ProgressClock::set(uint32_t pos_ms, uint32_t dur_ms, bool playing,
                        uint32_t now_ms) {
  pos_ms_ = pos_ms;
  dur_ms_ = dur_ms;
  playing_ = playing;
  at_ms_ = now_ms;
}

uint32_t ProgressClock::position(uint32_t now_ms) const {
  uint32_t position = pos_ms_;
  if (playing_) position += now_ms - at_ms_;
  if (dur_ms_ > 0 && position > dur_ms_) position = dur_ms_;
  return position;
}

ArtAssembler::Result ArtAssembler::accept(uint32_t id, uint32_t total,
                                          uint32_t offset,
                                          const std::vector<uint8_t>& bytes) {
  if (total == 0 || total > kMaxBytes) return Result::rejected;
  if (offset == 0) {
    id_ = id;
    total_ = total;
    data_.clear();
    data_.reserve(total);
  } else if (id != id_ || total != total_ || offset != data_.size()) {
    id_ = 0;
    data_.clear();
    return Result::rejected;
  }
  if (data_.size() + bytes.size() > total_) {
    id_ = 0;
    data_.clear();
    return Result::rejected;
  }
  data_.insert(data_.end(), bytes.begin(), bytes.end());
  return data_.size() == total_ ? Result::complete : Result::pending;
}

void Backlight::host_line(uint32_t now_ms) {
  has_host_ = true;
  last_host_ms_ = now_ms;
}

bool Backlight::connected(uint32_t now_ms) const {
  return has_host_ && now_ms - last_host_ms_ < kOfflineAfterMs;
}

void Backlight::set_playback(Playback playback, uint32_t now_ms) {
  if (playback == Playback::idle && playback_ != Playback::idle) idle_since_ms_ = now_ms;
  playback_ = playback;
}

// Asleep/idle come from the host, so they only count while it's connected
// (before the first host line, `last_host_ms_` is 0 = boot time).
bool Backlight::idle(uint32_t now_ms) const {
  const bool long_offline = now_ms - last_host_ms_ >= kBacklightOfflineGraceMs;
  return playback_ == Playback::idle && !long_offline && !focus_active_;
}

bool Backlight::wants_off(uint32_t now_ms) const {
  const bool long_offline =
      now_ms - last_host_ms_ >= kBacklightOfflineGraceMs;
  const bool asleep =
      rules_.off_when_display_asleep && display_asleep_ && !long_offline;
  if (focus_active_) return asleep;
  return (rules_.off_when_offline && long_offline) || asleep;
}

ScreenState Backlight::state(uint32_t now_ms) const {
  if (woken_ && static_cast<int32_t>(wake_until_ms_ - now_ms) > 0) return ScreenState::on;
  if (wants_off(now_ms)) return ScreenState::off;
  if (!idle(now_ms)) return ScreenState::on;
  if (rules_.idle == IdleMode::off) return ScreenState::off;
  if (rules_.saver_off_min > 0) {
    // The screensaver's time runs from going idle or the last touch, whichever is later.
    uint32_t since = idle_since_ms_;
    if (woken_ && static_cast<int32_t>(wake_until_ms_ - since) > 0) since = wake_until_ms_;
    if (now_ms - since >= uint32_t(rules_.saver_off_min) * 60000u) return ScreenState::off;
  }
  return ScreenState::saver;
}

IdleMode parse_idle_mode(const char* text) {
  if (text == nullptr) return IdleMode::clock;
  if (strcmp(text, "off") == 0) return IdleMode::off;
  if (strcmp(text, "photos") == 0) return IdleMode::photos;
  return IdleMode::clock;
}

const char* idle_mode_name(IdleMode mode) {
  switch (mode) {
    case IdleMode::off: return "off";
    case IdleMode::photos: return "photos";
    case IdleMode::clock: break;
  }
  return "clock";
}

bool in_window(uint16_t minute, uint16_t from, uint16_t to) {
  if (from == to) return false;
  if (from < to) return minute >= from && minute < to;
  return minute >= from || minute < to;
}

uint8_t brightness_percent(ScreenState state, const BrightnessRules& rules, int minute_of_day) {
  if (state == ScreenState::off) return 0;
  const bool night = rules.dim_at_night && minute_of_day >= 0 &&
                     in_window(uint16_t(minute_of_day), rules.night_from_min, rules.night_to_min);
  uint8_t level = night ? rules.night_percent : rules.day_percent;
  // At night the screensaver is dimmer still.
  if (night && state == ScreenState::saver) level = level / 2 > 3 ? level / 2 : 3;
  return level > 100 ? 100 : level;
}

uint8_t pwm_duty(uint8_t percent) {
  if (percent == 0) return 0;
  if (percent > 100) percent = 100;
  const uint32_t duty = (uint32_t(percent) * percent * 255 + 5000) / 10000;
  return duty == 0 ? 1 : uint8_t(duty);
}

void LocalClock::set(uint32_t sec_of_day, uint32_t now_ms) {
  known_ = true;
  base_sec_ = sec_of_day % 86400;
  base_ms_ = now_ms;
}

int32_t LocalClock::sec_of_day(uint32_t now_ms) const {
  if (!known_) return -1;
  return int32_t((base_sec_ + (now_ms - base_ms_) / 1000) % 86400);
}

int LocalClock::minute_of_day(uint32_t now_ms) const {
  const int32_t sec = sec_of_day(now_ms);
  return sec < 0 ? -1 : int(sec / 60);
}

ClockText format_clock(uint32_t sec_of_day, bool h24) {
  const uint32_t minutes = (sec_of_day % 86400) / 60;
  uint32_t hour = minutes / 60;
  const uint32_t minute = minutes % 60;
  ClockText text;
  if (!h24) {
    text.suffix = hour < 12 ? "AM" : "PM";
    hour %= 12;
    if (hour == 0) hour = 12;
  }
  char buffer[8];
  snprintf(buffer, sizeof(buffer), h24 ? "%02u:%02u" : "%u:%02u", unsigned(hour), unsigned(minute));
  text.time = buffer;
  return text;
}

void saver_offset(int minute, int range, int& dx, int& dy) {
  // A slow walk over a 5×5 grid of positions.
  const int steps[5] = {-2, -1, 0, 1, 2};
  const int m = minute < 0 ? 0 : minute;
  dx = steps[m % 5] * range / 2;
  dy = steps[(m / 5) % 5] * range / 2;
}

void Backlight::wake(uint32_t now_ms, uint32_t ms) {
  woken_ = true;
  wake_until_ms_ = now_ms + ms;
}

bool TouchDebounce::feed(bool touched, Point& point, uint32_t now_ms) {
  if (touched) {
    if (!down_) gaps_ = 0;
    down_ = true;
    last_sample_ms_ = now_ms;
    last_ = point;
    return true;
  }
  if (down_ && now_ms - last_sample_ms_ < kReleaseMs) {
    ++gaps_;
    point = last_;
    return true;
  }
  down_ = false;
  return false;
}

Gesture::Events Gesture::update(bool pressed, Point point, uint32_t now_ms,
                                bool hold_enabled) {
  Events events;
  if (!pressed) {
    if (down_) {
      down_ = false;
      events.released = true;
      const int dx = last_.x - start_.x;
      const int dy = last_.y - start_.y;
      const bool flick = abs(dx) >= kFlickMinPx && last_ms_ - start_ms_ <= kFlickMaxMs;
      const bool drag = abs(dx) >= kDragMinPx;
      if (!held_ && (flick || drag) && abs(dx) > 2 * abs(dy)) {
        // Finger moving left = content moves left = next page.
        events.page_step = dx < 0 ? 1 : -1;
      }
    }
    return events;
  }
  if (!down_) {
    down_ = true;
    held_ = false;
    start_ = point;
    start_ms_ = now_ms;
    max_move_ = 0;
  }
  last_ = point;
  last_ms_ = now_ms;
  const int move = abs(point.x - start_.x) + abs(point.y - start_.y);
  if (move > max_move_) max_move_ = move;
  if (hold_enabled && !held_ && max_move_ <= kHoldSlopPx &&
      now_ms - start_ms_ >= kHoldMs) {
    held_ = true;
    events.hold = true;
  }
  return events;
}

const char* focus_event_name(FocusEvent event) {
  switch (event) {
    case FocusEvent::focus_start: return "focus_start";
    case FocusEvent::focus_end: return "focus_end";
    case FocusEvent::break_start: return "break_start";
    case FocusEvent::break_end: return "break_end";
    case FocusEvent::stopped: return "stopped";
    case FocusEvent::paused: return "paused";
    case FocusEvent::resumed: return "resumed";
  }
  return "stopped";
}

uint16_t FocusTimer::minutes_for(FocusPhase phase) const {
  switch (phase) {
    case FocusPhase::focus: return config_.focus_min;
    case FocusPhase::short_break: return config_.short_min;
    case FocusPhase::long_break: return config_.long_min;
    case FocusPhase::idle: return 0;
  }
  return 0;
}

FocusPhase FocusTimer::break_after_focus() const {
  return completed_ >= config_.rounds ? FocusPhase::long_break
                                      : FocusPhase::short_break;
}

void FocusTimer::begin(FocusPhase phase, uint32_t now_ms) {
  phase_ = phase;
  paused_ = false;
  total_ms_ = uint32_t(minutes_for(phase)) * 60000u;
  end_ms_ = now_ms + total_ms_;
}

uint32_t FocusTimer::remaining_ms(uint32_t now_ms) const {
  if (phase_ == FocusPhase::idle) return 0;
  if (paused_) return paused_remaining_ms_;
  const int32_t left = static_cast<int32_t>(end_ms_ - now_ms);
  return left > 0 ? static_cast<uint32_t>(left) : 0;
}

void FocusTimer::finish_phase(bool completed, uint32_t now_ms,
                              FocusEvents& events) {
  if (phase_ == FocusPhase::focus) {
    if (completed) ++completed_;
    const FocusPhase next = break_after_focus();
    events.push_back({completed ? FocusEvent::focus_end : FocusEvent::stopped,
                      completed_, minutes_for(next)});
    begin(next, now_ms);
    events.push_back({FocusEvent::break_start, completed_, minutes_for(next)});
  } else {
    if (phase_ == FocusPhase::long_break) completed_ = 0;
    events.push_back({FocusEvent::break_end, completed_, config_.focus_min});
    begin(FocusPhase::focus, now_ms);
    events.push_back({FocusEvent::focus_start, completed_, 0});
  }
}

FocusEvents FocusTimer::toggle(uint32_t now_ms) {
  FocusEvents events;
  if (phase_ == FocusPhase::idle) {
    completed_ = 0;
    begin(FocusPhase::focus, now_ms);
    events.push_back({FocusEvent::focus_start, completed_, 0});
  } else if (paused_) {
    paused_ = false;
    end_ms_ = now_ms + paused_remaining_ms_;
    if (phase_ == FocusPhase::focus) {
      events.push_back({FocusEvent::resumed, completed_, 0});
    }
  } else {
    paused_remaining_ms_ = remaining_ms(now_ms);
    paused_ = true;
    if (phase_ == FocusPhase::focus) {
      events.push_back({FocusEvent::paused, completed_, 0});
    }
  }
  return events;
}

FocusEvents FocusTimer::stop(uint32_t) {
  FocusEvents events;
  if (phase_ != FocusPhase::idle) {
    events.push_back({FocusEvent::stopped, completed_, 0});
  }
  phase_ = FocusPhase::idle;
  paused_ = false;
  completed_ = 0;
  total_ms_ = 0;
  return events;
}

FocusEvents FocusTimer::skip(uint32_t now_ms) {
  FocusEvents events;
  if (phase_ != FocusPhase::idle) finish_phase(false, now_ms, events);
  return events;
}

FocusEvents FocusTimer::tick(uint32_t now_ms) {
  FocusEvents events;
  if (phase_ != FocusPhase::idle && !paused_ && remaining_ms(now_ms) == 0) {
    finish_phase(true, now_ms, events);
  }
  return events;
}

void rotate_block_180(uint16_t* pixels, size_t count) {
  for (size_t i = 0, j = count; i + 1 < j; ++i) {
    --j;
    const uint16_t tmp = pixels[i];
    pixels[i] = pixels[j];
    pixels[j] = tmp;
  }
}

bool Backlight::touch(uint32_t now_ms) {
  const bool was_off = state(now_ms) != ScreenState::on;
  woken_ = true;
  wake_until_ms_ = now_ms + kTouchWakeMs;
  return was_off;
}

}  // namespace desk
