#include <unity.h>

#include <string>
#include <vector>

#include "DeskCore.h"

using namespace desk;

void setUp() {}
void tearDown() {}

static std::vector<uint8_t> bytes(const char* text) {
  return std::vector<uint8_t>(text, text + std::char_traits<char>::length(text));
}

void test_format_time() {
  TEST_ASSERT_EQUAL_STRING("0:00", format_time(0).c_str());
  TEST_ASSERT_EQUAL_STRING("0:59", format_time(59999).c_str());
  TEST_ASSERT_EQUAL_STRING("4:09", format_time(249000).c_str());
  TEST_ASSERT_EQUAL_STRING("1:02:03", format_time(3723000).c_str());
}

void test_parse_playback() {
  TEST_ASSERT_TRUE(parse_playback("playing") == Playback::playing);
  TEST_ASSERT_TRUE(parse_playback("paused") == Playback::paused);
  TEST_ASSERT_TRUE(parse_playback("idle") == Playback::idle);
  TEST_ASSERT_TRUE(parse_playback("nope") == Playback::unknown);
  TEST_ASSERT_TRUE(parse_playback(nullptr) == Playback::unknown);
}

void test_base64() {
  std::vector<uint8_t> out;
  TEST_ASSERT_TRUE(base64_decode("/9j/4AAQ", 8, out));
  const std::vector<uint8_t> jpeg{0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10};
  TEST_ASSERT_TRUE(out == jpeg);
  out.clear();
  TEST_ASSERT_TRUE(base64_decode("aGk=", 4, out));
  TEST_ASSERT_TRUE(out == bytes("hi"));
  out.clear();
  TEST_ASSERT_TRUE(base64_decode("aA==", 4, out));
  TEST_ASSERT_TRUE(out == bytes("h"));
  TEST_ASSERT_FALSE(base64_decode("abc", 3, out));
  TEST_ASSERT_FALSE(base64_decode("a=bc", 4, out));
  TEST_ASSERT_FALSE(base64_decode("ab!c", 4, out));
  TEST_ASSERT_FALSE(base64_decode("aA==aGk=", 8, out));
}

void test_base64_round_trip() {
  std::string text;
  base64_encode(reinterpret_cast<const uint8_t*>("hi"), 2, text);
  TEST_ASSERT_EQUAL_STRING("aGk=", text.c_str());
  text.clear();
  const std::vector<uint8_t> data{0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x7F};
  base64_encode(data.data(), data.size(), text);
  TEST_ASSERT_EQUAL_STRING("/9j/4AAQfw==", text.c_str());
  std::vector<uint8_t> back;
  TEST_ASSERT_TRUE(base64_decode(text.data(), text.size(), back));
  TEST_ASSERT_TRUE(back == data);
}

void test_progress_clock() {
  ProgressClock clock;
  clock.set(10000, 200000, true, 5000);
  TEST_ASSERT_EQUAL_UINT32(12500, clock.position(7500));
  TEST_ASSERT_EQUAL_UINT32(200000, clock.position(999999));
  clock.set(10000, 200000, false, 5000);
  TEST_ASSERT_EQUAL_UINT32(10000, clock.position(9000));
  clock.set(10000, 0, true, 0);  // live stream: no cap
  TEST_ASSERT_EQUAL_UINT32(510000, clock.position(500000));
}

void test_art_assembles_in_order() {
  ArtAssembler art;
  TEST_ASSERT_TRUE(art.accept(3, 6, 0, bytes("abc")) == ArtAssembler::Result::pending);
  TEST_ASSERT_TRUE(art.accept(3, 6, 3, bytes("def")) == ArtAssembler::Result::complete);
  TEST_ASSERT_EQUAL_UINT32(3, art.id());
  TEST_ASSERT_TRUE(art.data() == bytes("abcdef"));
}

void test_art_rejects_gaps_and_overflow() {
  ArtAssembler art;
  art.accept(3, 6, 0, bytes("abc"));
  TEST_ASSERT_TRUE(art.accept(3, 6, 4, bytes("ef")) == ArtAssembler::Result::rejected);
  TEST_ASSERT_TRUE(art.accept(3, 6, 3, bytes("def")) == ArtAssembler::Result::rejected);
  TEST_ASSERT_TRUE(art.accept(4, 2, 0, bytes("abc")) == ArtAssembler::Result::rejected);
  TEST_ASSERT_TRUE(art.accept(5, ArtAssembler::kMaxBytes + 1, 0, bytes("a")) ==
                   ArtAssembler::Result::rejected);
}

void test_art_new_image_restarts() {
  ArtAssembler art;
  art.accept(3, 6, 0, bytes("abc"));
  TEST_ASSERT_TRUE(art.accept(4, 2, 0, bytes("xy")) == ArtAssembler::Result::complete);
  TEST_ASSERT_EQUAL_UINT32(4, art.id());
}

void test_backlight_on_while_connected_and_playing() {
  Backlight light;
  TEST_ASSERT_TRUE(light.on(0));  // boot grace
  light.host_line(1000);
  light.set_playback(Playback::playing);
  TEST_ASSERT_TRUE(light.connected(1000));
  TEST_ASSERT_TRUE(light.on(1000));
  light.set_playback(Playback::paused);
  TEST_ASSERT_TRUE(light.on(1000));
}

void test_backlight_off_when_idle_and_back_on_when_playing() {
  Backlight light;
  light.host_line(1000);
  light.set_playback(Playback::idle);
  TEST_ASSERT_FALSE(light.on(1000));
  light.set_playback(Playback::playing);
  TEST_ASSERT_TRUE(light.on(1000));
}

void test_backlight_off_when_display_sleeps() {
  Backlight light;
  light.host_line(1000);
  light.set_playback(Playback::playing);
  light.set_display_asleep(true);
  TEST_ASSERT_FALSE(light.on(1000));
  light.set_display_asleep(false);
  TEST_ASSERT_TRUE(light.on(1000));
}

void test_backlight_off_after_offline_grace() {
  Backlight light;
  light.host_line(1000);
  light.set_playback(Playback::playing);
  TEST_ASSERT_FALSE(light.connected(1000 + kOfflineAfterMs));
  TEST_ASSERT_TRUE(light.on(1000 + kBacklightOfflineGraceMs - 1));
  TEST_ASSERT_FALSE(light.on(1000 + kBacklightOfflineGraceMs));
  // Never connected at all: off after the grace from boot.
  Backlight fresh;
  TEST_ASSERT_FALSE(fresh.on(kBacklightOfflineGraceMs));
}

void test_touch_wakes_and_is_swallowed_only_when_off() {
  Backlight light;
  light.host_line(1000);
  light.set_playback(Playback::idle);
  TEST_ASSERT_TRUE(light.touch(2000));  // was off: swallow
  TEST_ASSERT_TRUE(light.on(2000 + kTouchWakeMs - 1));
  TEST_ASSERT_FALSE(light.touch(3000));  // already on: act on it
  TEST_ASSERT_FALSE(light.on(3000 + kTouchWakeMs));
}

void test_backlight_rules_can_be_turned_off() {
  BacklightRules keep_on;
  keep_on.off_when_idle = false;
  keep_on.off_when_display_asleep = false;
  keep_on.off_when_offline = false;
  Backlight light;
  light.set_rules(keep_on);
  light.host_line(1000);
  light.set_playback(Playback::idle);
  light.set_display_asleep(true);
  TEST_ASSERT_TRUE(light.on(1000));
  TEST_ASSERT_TRUE(light.on(1000 + kBacklightOfflineGraceMs * 10));
}

void test_backlight_rules_are_independent() {
  BacklightRules only_sleep;
  only_sleep.off_when_idle = false;
  only_sleep.off_when_offline = false;
  Backlight light;
  light.set_rules(only_sleep);
  light.host_line(1000);
  light.set_playback(Playback::idle);
  TEST_ASSERT_TRUE(light.on(1000));
  light.set_display_asleep(true);
  TEST_ASSERT_FALSE(light.on(1000));
}

void test_stale_host_state_doesnt_keep_screen_dark_when_offline_rule_is_off() {
  // Idle/asleep were reported, then the Mac vanished: with "off when offline"
  // disabled the screen comes back rather than staying dark on stale state.
  BacklightRules rules;
  rules.off_when_offline = false;
  Backlight light;
  light.set_rules(rules);
  light.host_line(1000);
  light.set_playback(Playback::idle);
  TEST_ASSERT_FALSE(light.on(2000));
  TEST_ASSERT_TRUE(light.on(1000 + kBacklightOfflineGraceMs));
}

void test_flip_maps_points_and_rects() {
  TEST_ASSERT_EQUAL_INT(479, Flip::point(0, 480));
  TEST_ASSERT_EQUAL_INT(0, Flip::point(479, 480));
  TEST_ASSERT_EQUAL_INT(240, Flip::point(Flip::point(240, 480), 480));
  // A block spanning x 10..19 lands at 460..469.
  TEST_ASSERT_EQUAL_INT(460, Flip::rect_origin(19, 480));
}

void test_rotate_block_180() {
  // 3×2 block: rows [1 2 3][4 5 6] rotated 180° = [6 5 4][3 2 1].
  uint16_t block[] = {1, 2, 3, 4, 5, 6};
  rotate_block_180(block, 6);
  const uint16_t expected[] = {6, 5, 4, 3, 2, 1};
  TEST_ASSERT_EQUAL_UINT16_ARRAY(expected, block, 6);
  uint16_t odd[] = {1, 2, 3};
  rotate_block_180(odd, 3);
  const uint16_t odd_expected[] = {3, 2, 1};
  TEST_ASSERT_EQUAL_UINT16_ARRAY(odd_expected, odd, 3);
  rotate_block_180(odd, 0);
}

int main(int, char**) {
  UNITY_BEGIN();
  RUN_TEST(test_format_time);
  RUN_TEST(test_parse_playback);
  RUN_TEST(test_base64);
  RUN_TEST(test_base64_round_trip);
  RUN_TEST(test_progress_clock);
  RUN_TEST(test_art_assembles_in_order);
  RUN_TEST(test_art_rejects_gaps_and_overflow);
  RUN_TEST(test_art_new_image_restarts);
  RUN_TEST(test_backlight_on_while_connected_and_playing);
  RUN_TEST(test_backlight_off_when_idle_and_back_on_when_playing);
  RUN_TEST(test_backlight_off_when_display_sleeps);
  RUN_TEST(test_backlight_off_after_offline_grace);
  RUN_TEST(test_touch_wakes_and_is_swallowed_only_when_off);
  RUN_TEST(test_backlight_rules_can_be_turned_off);
  RUN_TEST(test_backlight_rules_are_independent);
  RUN_TEST(test_stale_host_state_doesnt_keep_screen_dark_when_offline_rule_is_off);
  RUN_TEST(test_flip_maps_points_and_rects);
  RUN_TEST(test_rotate_block_180);
  return UNITY_END();
}
