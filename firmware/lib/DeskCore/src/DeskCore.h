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

// Which conditions turn the backlight off. All on by default.
struct BacklightRules {
  bool off_when_idle = true;
  bool off_when_display_asleep = true;
  bool off_when_offline = true;
};

// 180° flip: maps a point between panel and logical coordinates (its own
// inverse), and the top-left of a rectangle drawn flipped.
struct Flip {
  static int point(int value, int size) { return size - 1 - value; }
  static int rect_origin(int far_edge, int size) { return size - 1 - far_edge; }
};

// Reverses a w×h pixel block in place = the same block rotated 180°.
void rotate_block_180(uint16_t* pixels, size_t count);

class Backlight {
 public:
  void set_rules(const BacklightRules& rules) { rules_ = rules; }
  void host_line(uint32_t now_ms);
  void set_display_asleep(bool asleep) { display_asleep_ = asleep; }
  void set_playback(Playback playback) { playback_ = playback; }
  // Returns true if this touch should only wake the screen (not be acted on).
  bool touch(uint32_t now_ms);
  bool connected(uint32_t now_ms) const;
  bool on(uint32_t now_ms) const;

 private:
  BacklightRules rules_;
  bool has_host_ = false;
  uint32_t last_host_ms_ = 0;
  bool display_asleep_ = false;
  Playback playback_ = Playback::unknown;
  bool woken_ = false;
  uint32_t wake_until_ms_ = 0;
  bool wants_off(uint32_t now_ms) const;
};

}  // namespace desk
