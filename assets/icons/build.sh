#!/usr/bin/env bash
# Builds the icon assets from icons.txt and the upstream Material Symbols
# Rounded variable font (Apache-2.0, see LICENSE):
#   icons.tsv                         name<TAB>hex codepoint (bridge + app)
#   MaterialSymbolsSubset.ttf         just these glyphs (app + source for below)
#   ../../firmware/src/fonts/font_icons_{44,24}.c   LVGL fonts for the device
set -euo pipefail
cd "$(dirname "$0")"
UPSTREAM="https://github.com/google/material-design-icons/raw/master/variablefont"
FONT="MaterialSymbolsRounded%5BFILL%2CGRAD%2Copsz%2Cwght%5D"
CACHE="${TMPDIR:-/tmp}/deskscreen-material"
mkdir -p "$CACHE"
[ -f "$CACHE/full.ttf" ] || curl -sSL -o "$CACHE/full.ttf" "$UPSTREAM/$FONT.ttf"
[ -f "$CACHE/full.codepoints" ] || curl -sSL -o "$CACHE/full.codepoints" "$UPSTREAM/$FONT.codepoints"

: > icons.tsv
for name in $(grep -v '^#' icons.txt | sed '/^\s*$/d'); do
  cp=$(awk -v n="$name" '$1 == n { print $2; exit }' "$CACHE/full.codepoints")
  [ -n "$cp" ] || { echo "unknown icon: $name" >&2; exit 1; }
  printf '%s\t%s\n' "$name" "$cp" >> icons.tsv
done
UNICODES=$(cut -f2 icons.tsv | sed 's/^/U+/' | paste -sd, -)
RANGES=$(cut -f2 icons.tsv | sed 's/^/0x/' | paste -sd, -)

# Static default instance (FILL 0, wght 400, opsz 48), then subset.
python3 -m fontTools.varLib.instancer "$CACHE/full.ttf" FILL=0 GRAD=0 opsz=48 wght=400 \
  -o "$CACHE/static.ttf" -q
python3 -m fontTools.subset "$CACHE/static.ttf" --unicodes="$UNICODES" \
  --layout-features='' --no-hinting --output-file=MaterialSymbolsSubset.ttf

npx --yes --registry=https://registry.npmjs.org/ lv_font_conv@1.5.3 \
  --font MaterialSymbolsSubset.ttf -r "$RANGES" --size 44 --bpp 4 --format lvgl \
  --no-compress --lv-include lvgl.h --lv-font-name font_icons_44 \
  -o ../../firmware/src/fonts/font_icons_44.c
echo "$(wc -l < icons.tsv | tr -d ' ') icons"

# Smaller copy for the page tab bar.
npx --yes --registry=https://registry.npmjs.org/ lv_font_conv@1.5.3 \
  --font MaterialSymbolsSubset.ttf -r "$RANGES" --size 24 --bpp 4 --format lvgl \
  --no-compress --lv-include lvgl.h --lv-font-name font_icons_24 \
  -o ../../firmware/src/fonts/font_icons_24.c
