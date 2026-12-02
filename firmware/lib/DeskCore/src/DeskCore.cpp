#include "DeskCore.h"

#include <cstdio>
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
  return (rules_.off_when_offline && long_offline) ||
         (rules_.off_when_display_asleep && display_asleep_ && !long_offline) ||
         (rules_.off_when_idle && playback_ == Playback::idle && !long_offline);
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
