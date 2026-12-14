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

BacklightRules idle_off() {
  BacklightRules rules;
  rules.idle = IdleMode::off;
  return rules;
}

void test_backlight_on_while_connected_and_playing() {
  Backlight light;
  TEST_ASSERT_TRUE(light.on(0));  // boot grace
  light.host_line(1000);
  light.set_playback(Playback::playing, 1000);
  TEST_ASSERT_TRUE(light.connected(1000));
  TEST_ASSERT_TRUE(light.on(1000));
  light.set_playback(Playback::paused, 1000);
  TEST_ASSERT_TRUE(light.on(1000));
}

void test_backlight_off_when_idle_and_back_on_when_playing() {
  Backlight light;
  light.set_rules(idle_off());
  light.host_line(1000);
  light.set_playback(Playback::idle, 1000);
  TEST_ASSERT_FALSE(light.on(1000));
  light.set_playback(Playback::playing, 1000);
  TEST_ASSERT_TRUE(light.on(1000));
}

void test_backlight_off_when_display_sleeps() {
  Backlight light;
  light.host_line(1000);
  light.set_playback(Playback::playing, 1000);
  light.set_display_asleep(true);
  TEST_ASSERT_FALSE(light.on(1000));
  light.set_display_asleep(false);
  TEST_ASSERT_TRUE(light.on(1000));
}

void test_backlight_off_after_offline_grace() {
  Backlight light;
  light.host_line(1000);
  light.set_playback(Playback::playing, 1000);
  TEST_ASSERT_FALSE(light.connected(1000 + kOfflineAfterMs));
  TEST_ASSERT_TRUE(light.on(1000 + kBacklightOfflineGraceMs - 1));
  TEST_ASSERT_FALSE(light.on(1000 + kBacklightOfflineGraceMs));
  // Never connected at all: off after the grace from boot.
  Backlight fresh;
  TEST_ASSERT_FALSE(fresh.on(kBacklightOfflineGraceMs));
}

void test_touch_wakes_and_is_swallowed_only_when_off() {
  Backlight light;
  light.set_rules(idle_off());
  light.host_line(1000);
  light.set_playback(Playback::idle, 1000);
  TEST_ASSERT_TRUE(light.touch(2000));  // was off: swallow
  TEST_ASSERT_TRUE(light.on(2000 + kTouchWakeMs - 1));
  TEST_ASSERT_FALSE(light.touch(3000));  // already on: act on it
  TEST_ASSERT_FALSE(light.on(3000 + kTouchWakeMs));
}

void test_backlight_rules_can_be_turned_off() {
  BacklightRules keep_on;
  keep_on.off_when_display_asleep = false;
  keep_on.off_when_offline = false;
  Backlight light;
  light.set_rules(keep_on);
  light.host_line(1000);
  light.set_playback(Playback::idle, 1000);
  light.set_display_asleep(true);
  TEST_ASSERT_TRUE(light.on(1000));
  TEST_ASSERT_TRUE(light.on(1000 + kBacklightOfflineGraceMs * 10));
}

void test_backlight_rules_are_independent() {
  BacklightRules only_sleep;
  only_sleep.off_when_offline = false;
  Backlight light;
  light.set_rules(only_sleep);
  light.host_line(1000);
  light.set_playback(Playback::idle, 1000);
  TEST_ASSERT_TRUE(light.on(1000));
  light.set_display_asleep(true);
  TEST_ASSERT_FALSE(light.on(1000));
}

void test_stale_host_state_doesnt_keep_screen_dark_when_offline_rule_is_off() {
  // Idle/asleep were reported, then the Mac vanished: with "off when offline"
  // disabled the screen comes back rather than staying dark on stale state.
  BacklightRules rules = idle_off();
  rules.off_when_offline = false;
  Backlight light;
  light.set_rules(rules);
  light.host_line(1000);
  light.set_playback(Playback::idle, 1000);
  TEST_ASSERT_FALSE(light.on(2000));
  TEST_ASSERT_TRUE(light.on(1000 + kBacklightOfflineGraceMs));
}

void test_idle_shows_the_screensaver_then_turns_off() {
  Backlight light;  // default: clock, off after 60 min
  light.host_line(1000);
  light.set_playback(Playback::playing, 1000);
  TEST_ASSERT_TRUE(light.state(1000) == ScreenState::on);
  light.set_playback(Playback::idle, 5000);
  TEST_ASSERT_TRUE(light.state(5000) == ScreenState::saver);
  light.host_line(5000 + 59 * 60000);
  TEST_ASSERT_TRUE(light.state(5000 + 59 * 60000) == ScreenState::saver);
  light.host_line(5000 + 60 * 60000);
  TEST_ASSERT_TRUE(light.state(5000 + 60 * 60000) == ScreenState::off);
  // Staying idle doesn't restart the time; playing again does.
  light.set_playback(Playback::idle, 5000 + 60 * 60000);
  TEST_ASSERT_TRUE(light.state(5000 + 60 * 60000) == ScreenState::off);
}

void test_touching_the_screensaver_shows_pages_and_is_swallowed() {
  Backlight light;
  light.host_line(1000);
  light.set_playback(Playback::idle, 1000);
  TEST_ASSERT_TRUE(light.touch(2000));  // saver: swallow
  TEST_ASSERT_TRUE(light.state(2000) == ScreenState::on);
  TEST_ASSERT_FALSE(light.touch(3000));  // pages: act on it
  light.host_line(3000 + kTouchWakeMs);
  TEST_ASSERT_TRUE(light.state(3000 + kTouchWakeMs) == ScreenState::saver);
  // The saver's hour counts from the last touch.
  BacklightRules rules;
  rules.saver_off_min = 1;
  light.set_rules(rules);
  light.host_line(3000 + kTouchWakeMs + 59000);
  TEST_ASSERT_TRUE(light.state(3000 + kTouchWakeMs + 59000) == ScreenState::saver);
}

void test_screensaver_never_off_and_not_during_focus_or_sleep() {
  BacklightRules rules;
  rules.saver_off_min = 0;
  Backlight light;
  light.set_rules(rules);
  light.host_line(1000);
  light.set_playback(Playback::idle, 1000);
  light.host_line(10 * 3600000u);
  TEST_ASSERT_TRUE(light.state(10 * 3600000u) == ScreenState::saver);
  light.set_focus_active(true);
  TEST_ASSERT_TRUE(light.state(10 * 3600000u) == ScreenState::on);
  light.set_focus_active(false);
  light.set_display_asleep(true);
  TEST_ASSERT_TRUE(light.state(10 * 3600000u) == ScreenState::off);
}

void test_idle_mode_names() {
  TEST_ASSERT_TRUE(parse_idle_mode("off") == IdleMode::off);
  TEST_ASSERT_TRUE(parse_idle_mode("photos") == IdleMode::photos);
  TEST_ASSERT_TRUE(parse_idle_mode("clock") == IdleMode::clock);
  TEST_ASSERT_TRUE(parse_idle_mode("?") == IdleMode::clock);
  TEST_ASSERT_EQUAL_STRING("photos", idle_mode_name(IdleMode::photos));
}

void test_night_window_wraps_midnight() {
  TEST_ASSERT_TRUE(in_window(23 * 60, 22 * 60, 7 * 60));
  TEST_ASSERT_TRUE(in_window(0, 22 * 60, 7 * 60));
  TEST_ASSERT_FALSE(in_window(7 * 60, 22 * 60, 7 * 60));
  TEST_ASSERT_FALSE(in_window(12 * 60, 22 * 60, 7 * 60));
  TEST_ASSERT_TRUE(in_window(13 * 60, 12 * 60, 14 * 60));
  TEST_ASSERT_FALSE(in_window(5, 5, 5));
}

void test_brightness_by_state_and_time() {
  BrightnessRules rules;
  rules.day_percent = 80;
  rules.night_percent = 30;
  TEST_ASSERT_EQUAL_UINT8(80, brightness_percent(ScreenState::on, rules, 12 * 60));
  TEST_ASSERT_EQUAL_UINT8(30, brightness_percent(ScreenState::on, rules, 23 * 60));
  TEST_ASSERT_EQUAL_UINT8(15, brightness_percent(ScreenState::saver, rules, 23 * 60));
  TEST_ASSERT_EQUAL_UINT8(80, brightness_percent(ScreenState::saver, rules, 12 * 60));
  TEST_ASSERT_EQUAL_UINT8(80, brightness_percent(ScreenState::on, rules, -1));  // time unknown
  TEST_ASSERT_EQUAL_UINT8(0, brightness_percent(ScreenState::off, rules, 12 * 60));
  rules.dim_at_night = false;
  TEST_ASSERT_EQUAL_UINT8(80, brightness_percent(ScreenState::on, rules, 23 * 60));
  rules.dim_at_night = true;
  rules.night_percent = 5;
  TEST_ASSERT_EQUAL_UINT8(3, brightness_percent(ScreenState::saver, rules, 23 * 60));
}

void test_pwm_duty_is_gamma_and_never_zero() {
  TEST_ASSERT_EQUAL_UINT8(0, pwm_duty(0));
  TEST_ASSERT_EQUAL_UINT8(255, pwm_duty(100));
  TEST_ASSERT_EQUAL_UINT8(64, pwm_duty(50));
  TEST_ASSERT_EQUAL_UINT8(1, pwm_duty(3));
  for (uint8_t p = 1; p < 100; ++p) TEST_ASSERT_TRUE(pwm_duty(p) <= pwm_duty(p + 1));
}

void test_local_clock_advances_and_wraps() {
  LocalClock clock;
  TEST_ASSERT_FALSE(clock.known());
  TEST_ASSERT_EQUAL_INT(-1, clock.minute_of_day(0));
  clock.set(23 * 3600 + 59 * 60 + 30, 1000);
  TEST_ASSERT_EQUAL_INT(23 * 60 + 59, clock.minute_of_day(1000));
  TEST_ASSERT_EQUAL_INT(0, clock.minute_of_day(31000));
  TEST_ASSERT_EQUAL_INT32(5, clock.sec_of_day(36000));
}

void test_clock_text() {
  ClockText t = format_clock(21 * 3600 + 5 * 60, true);
  TEST_ASSERT_EQUAL_STRING("21:05", t.time.c_str());
  TEST_ASSERT_EQUAL_STRING("", t.suffix.c_str());
  t = format_clock(21 * 3600 + 5 * 60, false);
  TEST_ASSERT_EQUAL_STRING("9:05", t.time.c_str());
  TEST_ASSERT_EQUAL_STRING("PM", t.suffix.c_str());
  t = format_clock(5 * 60, false);
  TEST_ASSERT_EQUAL_STRING("12:05", t.time.c_str());
  TEST_ASSERT_EQUAL_STRING("AM", t.suffix.c_str());
  t = format_clock(7 * 3600, true);
  TEST_ASSERT_EQUAL_STRING("07:00", t.time.c_str());
}

void test_saver_offset_stays_in_range() {
  for (int m = 0; m < 200; ++m) {
    int dx = 0, dy = 0;
    saver_offset(m, 20, dx, dy);
    TEST_ASSERT_TRUE(dx >= -20 && dx <= 20 && dy >= -20 && dy <= 20);
  }
  int a = 0, b = 0, c = 0, d = 0;
  saver_offset(0, 20, a, b);
  saver_offset(1, 20, c, d);
  TEST_ASSERT_TRUE(a != c || b != d);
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

static FocusTimer short_timer() {
  FocusTimer timer;
  FocusConfig config;
  config.focus_min = 2;
  config.short_min = 1;
  config.long_min = 3;
  config.rounds = 2;
  timer.configure(config);
  return timer;
}

static void expect_events(const FocusEvents& events,
                          std::vector<FocusEvent> expected) {
  TEST_ASSERT_EQUAL_UINT32(expected.size(), events.size());
  for (size_t i = 0; i < expected.size(); ++i) {
    TEST_ASSERT_EQUAL_STRING(focus_event_name(expected[i]),
                             focus_event_name(events[i].event));
  }
}

void test_focus_start_and_count_down() {
  FocusTimer timer = short_timer();
  expect_events(timer.toggle(1000), {FocusEvent::focus_start});
  TEST_ASSERT_TRUE(timer.phase() == FocusPhase::focus);
  TEST_ASSERT_EQUAL_UINT32(120000, timer.total_ms());
  TEST_ASSERT_EQUAL_UINT32(90000, timer.remaining_ms(31000));
  TEST_ASSERT_TRUE(timer.tick(120999).empty());
}

void test_focus_end_goes_to_short_break_then_back() {
  FocusTimer timer = short_timer();
  timer.toggle(0);
  FocusEvents events = timer.tick(120000);
  expect_events(events, {FocusEvent::focus_end, FocusEvent::break_start});
  TEST_ASSERT_EQUAL_UINT8(1, events[0].round);
  TEST_ASSERT_EQUAL_UINT16(1, events[0].next_min);
  TEST_ASSERT_TRUE(timer.phase() == FocusPhase::short_break);
  events = timer.tick(180000);
  expect_events(events, {FocusEvent::break_end, FocusEvent::focus_start});
  TEST_ASSERT_EQUAL_UINT16(2, events[0].next_min);
  TEST_ASSERT_TRUE(timer.phase() == FocusPhase::focus);
}

void test_long_break_after_configured_rounds_then_cycle_resets() {
  FocusTimer timer = short_timer();
  timer.toggle(0);
  timer.tick(120000);   // focus 1 done -> short break
  timer.tick(180000);   // -> focus 2
  FocusEvents events = timer.tick(300000);  // focus 2 done -> long break
  TEST_ASSERT_TRUE(timer.phase() == FocusPhase::long_break);
  TEST_ASSERT_EQUAL_UINT8(2, events[0].round);
  TEST_ASSERT_EQUAL_UINT16(3, events[0].next_min);
  timer.tick(480000);   // long break over -> focus, new cycle
  TEST_ASSERT_TRUE(timer.phase() == FocusPhase::focus);
  TEST_ASSERT_EQUAL_UINT8(0, timer.completed_in_cycle());
}

void test_pause_and_resume_keep_remaining_time() {
  FocusTimer timer = short_timer();
  timer.toggle(0);
  expect_events(timer.toggle(30000), {FocusEvent::paused});
  TEST_ASSERT_TRUE(timer.paused());
  TEST_ASSERT_EQUAL_UINT32(90000, timer.remaining_ms(500000));
  TEST_ASSERT_TRUE(timer.tick(500000).empty());
  expect_events(timer.toggle(500000), {FocusEvent::resumed});
  TEST_ASSERT_FALSE(timer.paused());
  TEST_ASSERT_EQUAL_UINT32(90000, timer.remaining_ms(500000));
  TEST_ASSERT_FALSE(timer.tick(589999).size() > 0);
  TEST_ASSERT_TRUE(timer.tick(590000).size() == 2);
}

void test_pausing_a_break_reports_nothing() {
  FocusTimer timer = short_timer();
  timer.toggle(0);
  timer.tick(120000);  // -> short break
  TEST_ASSERT_TRUE(timer.toggle(130000).empty());
  TEST_ASSERT_TRUE(timer.paused());
  TEST_ASSERT_TRUE(timer.toggle(140000).empty());
}

void test_skip_focus_doesnt_count() {
  FocusTimer timer = short_timer();
  timer.toggle(0);
  FocusEvents events = timer.skip(10000);
  expect_events(events, {FocusEvent::stopped, FocusEvent::break_start});
  TEST_ASSERT_EQUAL_UINT8(0, events[0].round);
  TEST_ASSERT_TRUE(timer.phase() == FocusPhase::short_break);
  expect_events(timer.skip(20000), {FocusEvent::break_end, FocusEvent::focus_start});
}

void test_stop_resets_and_only_reports_when_running() {
  FocusTimer timer = short_timer();
  TEST_ASSERT_TRUE(timer.stop(0).empty());
  timer.toggle(0);
  timer.tick(120000);
  expect_events(timer.stop(130000), {FocusEvent::stopped});
  TEST_ASSERT_FALSE(timer.active());
  TEST_ASSERT_EQUAL_UINT8(0, timer.completed_in_cycle());
  TEST_ASSERT_EQUAL_UINT32(0, timer.remaining_ms(130000));
}

void test_focus_length_change_applies_to_next_focus() {
  FocusTimer timer = short_timer();
  timer.toggle(0);
  timer.set_focus_minutes(5);
  TEST_ASSERT_EQUAL_UINT32(120000, timer.total_ms());
  timer.skip(0);
  timer.skip(0);
  TEST_ASSERT_EQUAL_UINT32(300000, timer.total_ms());
}

void test_focus_survives_millis_wrap() {
  FocusTimer timer = short_timer();
  const uint32_t near_wrap = 0xFFFFFFFFu - 1000;
  timer.toggle(near_wrap);
  TEST_ASSERT_EQUAL_UINT32(120000 - 2001, timer.remaining_ms(1000));
}

void test_running_focus_keeps_screen_on_except_display_sleep() {
  Backlight light;
  light.host_line(1000);
  light.set_playback(Playback::idle, 1000);
  light.set_focus_active(true);
  TEST_ASSERT_TRUE(light.on(1000));
  TEST_ASSERT_TRUE(light.on(1000 + kBacklightOfflineGraceMs * 3));
  light.host_line(200000);
  light.set_display_asleep(true);
  TEST_ASSERT_FALSE(light.on(200000));
}

void test_wake_overrides_rules_for_a_while() {
  Backlight light;
  light.set_rules(idle_off());
  light.host_line(1000);
  light.set_playback(Playback::idle, 1000);
  light.wake(2000, 5000);
  TEST_ASSERT_TRUE(light.on(6999));
  TEST_ASSERT_FALSE(light.on(7000));
}

void test_debounce_bridges_short_gaps() {
  TouchDebounce debounce;
  Point p{100, 200};
  TEST_ASSERT_TRUE(debounce.feed(true, p, 1000));
  Point empty{0, 0};
  TEST_ASSERT_TRUE(debounce.feed(false, empty, 1030));  // gap 1: still down
  TEST_ASSERT_EQUAL_INT(100, empty.x);                    // keeps the last point
  Point empty2{0, 0};
  TEST_ASSERT_TRUE(debounce.feed(false, empty2, 1060));  // gap 2
  Point q{102, 201};
  TEST_ASSERT_TRUE(debounce.feed(true, q, 1080));
  TEST_ASSERT_EQUAL_UINT16(2, debounce.gaps());
}

void test_debounce_releases_after_90_ms_without_a_sample() {
  TouchDebounce debounce;
  Point p{1, 1};
  debounce.feed(true, p, 1000);
  Point e{};
  TEST_ASSERT_TRUE(debounce.feed(false, e, 1030));
  TEST_ASSERT_TRUE(debounce.feed(false, e, 1060));
  TEST_ASSERT_TRUE(debounce.feed(false, e, 1089));
  TEST_ASSERT_FALSE(debounce.feed(false, e, 1090));
  TEST_ASSERT_FALSE(debounce.feed(false, e, 1120));  // stays released
  TEST_ASSERT_TRUE(debounce.feed(true, p, 1150));    // a new press resets gaps
  TEST_ASSERT_EQUAL_UINT16(0, debounce.gaps());
}

void test_debounce_doesnt_depend_on_the_read_rate() {
  // Read every 16 ms (the P4, and the S3 since 0.4.3): five empty reads in a
  // row are still one press, as three were at 30 ms.
  TouchDebounce debounce;
  Point p{50, 50};
  debounce.feed(true, p, 0);
  for (uint32_t t = 16; t <= 80; t += 16) {
    Point e{};
    TEST_ASSERT_TRUE(debounce.feed(false, e, t));
  }
  TEST_ASSERT_TRUE(debounce.feed(true, p, 96));
  TEST_ASSERT_EQUAL_UINT16(5, debounce.gaps());
  // A 90 ms+ lift is a release whatever the rate.
  Point e{};
  for (uint32_t t = 112; t < 96 + TouchDebounce::kReleaseMs; t += 16) {
    TEST_ASSERT_TRUE(debounce.feed(false, e, t));
  }
  TEST_ASSERT_FALSE(debounce.feed(false, e, 96 + TouchDebounce::kReleaseMs));
}

void test_hold_fires_once_despite_finger_roll() {
  Gesture g;
  TEST_ASSERT_FALSE(g.update(true, {200, 200}, 0, true).hold);
  TEST_ASSERT_FALSE(g.update(true, {215, 212}, 300, true).hold);  // 27 px roll
  TEST_ASSERT_TRUE(g.update(true, {220, 215}, 700, true).hold);   // 35 px
  TEST_ASSERT_FALSE(g.update(true, {220, 215}, 900, true).hold);  // only once
  const Gesture::Events up = g.update(false, {}, 950, true);
  TEST_ASSERT_TRUE(up.released);
  TEST_ASSERT_EQUAL_INT(0, up.page_step);
  TEST_ASSERT_FALSE(g.is_tap());  // the release must not click
}

void test_hold_cancelled_by_real_movement_or_setting() {
  Gesture g;
  g.update(true, {200, 200}, 0, true);
  g.update(true, {240, 210}, 300, true);  // 50 px: dragging, not holding
  TEST_ASSERT_FALSE(g.update(true, {240, 210}, 800, true).hold);
  g.update(false, {}, 850, true);
  Gesture off;
  off.update(true, {200, 200}, 0, false);
  TEST_ASSERT_FALSE(off.update(true, {200, 200}, 900, false).hold);
}

void test_flicks_change_page_by_direction() {
  Gesture g;
  g.update(true, {300, 200}, 0, true);
  g.update(true, {240, 205}, 120, true);
  TEST_ASSERT_EQUAL_INT(1, g.update(false, {}, 150, true).page_step);
  g.update(true, {100, 200}, 1000, true);
  g.update(true, {170, 190}, 1150, true);
  TEST_ASSERT_EQUAL_INT(-1, g.update(false, {}, 1160, true).page_step);
}

void test_short_slow_or_vertical_moves_are_not_flicks() {
  Gesture g;
  g.update(true, {300, 200}, 0, true);
  g.update(true, {260, 200}, 100, true);  // 40 px: too short
  TEST_ASSERT_EQUAL_INT(0, g.update(false, {}, 110, true).page_step);
  g.update(true, {300, 200}, 1000, true);
  g.update(true, {200, 200}, 1900, true);  // 900 ms and only 100 px: too slow, too short
  TEST_ASSERT_EQUAL_INT(0, g.update(false, {}, 1910, true).page_step);
  g.update(true, {300, 100}, 3000, true);
  g.update(true, {240, 300}, 3100, true);  // mostly vertical
  TEST_ASSERT_EQUAL_INT(0, g.update(false, {}, 3110, true).page_step);
}

void test_a_long_slow_drag_changes_page_too() {
  Gesture g;
  // 200 px over 2 s, moving from the start (so no hold).
  g.update(true, {400, 240}, 0, true);
  g.update(true, {380, 245}, 300, true);
  g.update(true, {300, 250}, 1200, true);
  g.update(true, {200, 252}, 2000, true);
  TEST_ASSERT_EQUAL_INT(1, g.update(false, {}, 2010, true).page_step);
  // Rightwards: the previous page.
  g.update(true, {60, 240}, 3000, true);
  g.update(true, {90, 240}, 3400, true);
  g.update(true, {240, 250}, 5000, true);
  TEST_ASSERT_EQUAL_INT(-1, g.update(false, {}, 5010, true).page_step);
  // Slow and shorter than a third of the screen: nothing.
  g.update(true, {400, 240}, 6000, true);
  g.update(true, {370, 240}, 6300, true);
  g.update(true, {250, 240}, 7500, true);
  TEST_ASSERT_EQUAL_INT(0, g.update(false, {}, 7510, true).page_step);
  // Long but too diagonal: nothing (e.g. scrolling a list).
  g.update(true, {400, 100}, 8000, true);
  g.update(true, {380, 120}, 8300, true);
  g.update(true, {200, 220}, 9500, true);
  TEST_ASSERT_EQUAL_INT(0, g.update(false, {}, 9510, true).page_step);
}

void test_a_hold_then_drag_doesnt_change_page() {
  Gesture g;
  g.update(true, {400, 240}, 0, true);
  TEST_ASSERT_TRUE(g.update(true, {402, 240}, Gesture::kHoldMs, true).hold);
  g.update(true, {150, 240}, 2000, true);
  TEST_ASSERT_EQUAL_INT(0, g.update(false, {}, 2010, true).page_step);
}

void test_tap_tolerates_small_jitter_only() {
  Gesture g;
  g.update(true, {100, 100}, 0, true);
  g.update(true, {108, 106}, 60, true);
  g.update(false, {}, 90, true);
  TEST_ASSERT_TRUE(g.is_tap());
  g.update(true, {100, 100}, 200, true);
  g.update(true, {125, 100}, 260, true);
  g.update(false, {}, 290, true);
  TEST_ASSERT_FALSE(g.is_tap());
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
  RUN_TEST(test_idle_shows_the_screensaver_then_turns_off);
  RUN_TEST(test_touching_the_screensaver_shows_pages_and_is_swallowed);
  RUN_TEST(test_screensaver_never_off_and_not_during_focus_or_sleep);
  RUN_TEST(test_idle_mode_names);
  RUN_TEST(test_night_window_wraps_midnight);
  RUN_TEST(test_brightness_by_state_and_time);
  RUN_TEST(test_pwm_duty_is_gamma_and_never_zero);
  RUN_TEST(test_local_clock_advances_and_wraps);
  RUN_TEST(test_clock_text);
  RUN_TEST(test_saver_offset_stays_in_range);
  RUN_TEST(test_flip_maps_points_and_rects);
  RUN_TEST(test_rotate_block_180);
  RUN_TEST(test_focus_start_and_count_down);
  RUN_TEST(test_focus_end_goes_to_short_break_then_back);
  RUN_TEST(test_long_break_after_configured_rounds_then_cycle_resets);
  RUN_TEST(test_pause_and_resume_keep_remaining_time);
  RUN_TEST(test_pausing_a_break_reports_nothing);
  RUN_TEST(test_skip_focus_doesnt_count);
  RUN_TEST(test_stop_resets_and_only_reports_when_running);
  RUN_TEST(test_focus_length_change_applies_to_next_focus);
  RUN_TEST(test_focus_survives_millis_wrap);
  RUN_TEST(test_running_focus_keeps_screen_on_except_display_sleep);
  RUN_TEST(test_wake_overrides_rules_for_a_while);
  RUN_TEST(test_debounce_bridges_short_gaps);
  RUN_TEST(test_debounce_releases_after_90_ms_without_a_sample);
  RUN_TEST(test_debounce_doesnt_depend_on_the_read_rate);
  RUN_TEST(test_hold_fires_once_despite_finger_roll);
  RUN_TEST(test_hold_cancelled_by_real_movement_or_setting);
  RUN_TEST(test_flicks_change_page_by_direction);
  RUN_TEST(test_short_slow_or_vertical_moves_are_not_flicks);
  RUN_TEST(test_a_long_slow_drag_changes_page_too);
  RUN_TEST(test_a_hold_then_drag_doesnt_change_page);
  RUN_TEST(test_tap_tolerates_small_jitter_only);
  return UNITY_END();
}
