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

bool Backlight::wants_off(uint32_t now_ms) const {
  // Before the first host line, `last_host_ms_` is 0 = boot time.
  const bool long_offline =
      now_ms - last_host_ms_ >= kBacklightOfflineGraceMs;
  // Asleep/idle come from the host, so they only count while it's connected.
  const bool asleep =
      rules_.off_when_display_asleep && display_asleep_ && !long_offline;
  if (focus_active_) return asleep;
  return (rules_.off_when_offline && long_offline) || asleep ||
         (rules_.off_when_idle && playback_ == Playback::idle && !long_offline);
}

void Backlight::wake(uint32_t now_ms, uint32_t ms) {
  woken_ = true;
  wake_until_ms_ = now_ms + ms;
}

bool TouchDebounce::feed(bool touched, Point& point) {
  if (touched) {
    if (!down_) gaps_ = 0;
    down_ = true;
    empty_ = 0;
    last_ = point;
    return true;
  }
  if (down_ && ++empty_ < kReleaseReads) {
    ++gaps_;
    point = last_;
    return true;
  }
  down_ = false;
  empty_ = 0;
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
      if (!held_ && abs(dx) >= kFlickMinPx && abs(dx) > 2 * abs(dy) &&
          last_ms_ - start_ms_ <= kFlickMaxMs) {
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

bool Backlight::on(uint32_t now_ms) const {
  if (woken_ && static_cast<int32_t>(wake_until_ms_ - now_ms) > 0) return true;
  return !wants_off(now_ms);
}

bool Backlight::touch(uint32_t now_ms) {
  const bool was_off = !on(now_ms);
  woken_ = true;
  wake_until_ms_ = now_ms + kTouchWakeMs;
  return was_off;
}

}  // namespace desk
