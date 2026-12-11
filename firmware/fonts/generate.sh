#!/usr/bin/env bash
# Regenerates firmware/src/fonts/*.c from Be Vietnam Pro (SIL OFL, see src/OFL.txt).
# The ranges must match FONT_RANGES in bridge/src/text.rs.
set -euo pipefail
cd "$(dirname "$0")"
RANGES="0x20-0x7E,0xA0-0xFF,0x100-0x17F,0x1A0-0x1B0,0x1EA0-0x1EF9,0x2013-0x2014,0x2018-0x2019,0x201C-0x201D,0x2022,0x2026"
gen() { # name ttf size
  npx --yes --registry=https://registry.npmjs.org/ lv_font_conv@1.5.3 --font "src/$2" -r "$RANGES" --size "$3" --bpp 4 \
    --format lvgl --no-compress --lv-include lvgl.h --lv-font-name "$1" -o "../src/fonts/$1.c"
}
gen font_title_28 BeVietnamPro-SemiBold.ttf 28
gen font_body_18 BeVietnamPro-Medium.ttf 18
gen font_small_14 BeVietnamPro-Regular.ttf 14
# Timer countdown: digits and colon only.
npx --yes --registry=https://registry.npmjs.org/ lv_font_conv@1.5.3 --font src/BeVietnamPro-SemiBold.ttf \
  -r 0x30-0x3A --size 72 --bpp 4 --format lvgl --no-compress --lv-include lvgl.h \
  --lv-font-name font_digits_72 -o ../src/fonts/font_digits_72.c
# Screensaver clock: digits and colon only.
npx --yes --registry=https://registry.npmjs.org/ lv_font_conv@1.5.3 --font src/BeVietnamPro-Regular.ttf \
  -r 0x30-0x3A --size 150 --bpp 4 --format lvgl --no-compress --lv-include lvgl.h \
  --lv-font-name font_clock_150 -o ../src/fonts/font_clock_150.c
