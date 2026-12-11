#!/usr/bin/env bash
# Builds Deskscreen.app into target/release/Deskscreen.app.
#   scripts/build-mac-app.sh            this Mac's architecture, signed locally
#   scripts/build-mac-app.sh --universal  arm64 + x86_64, ad-hoc signed (releases)
set -euo pipefail
cd "$(dirname "$0")/.."
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' desktop/Cargo.toml | head -1)
APP=target/release/Deskscreen.app

# The app carries the screen's firmware (for "Update screen"); build it first
# unless DESKSCREEN_FIRMWARE_DIR points at a ready one.
if [ -z "${DESKSCREEN_FIRMWARE_DIR:-}" ]; then
  if command -v pio >/dev/null; then
    (cd firmware && pio run -e deskscreen -s)
  else
    echo "note: PlatformIO not found; building without the screen's firmware" >&2
  fi
fi

if [ "${1:-}" = "--universal" ]; then
  cargo build --release -p deskscreen --target aarch64-apple-darwin
  cargo build --release -p deskscreen --target x86_64-apple-darwin
  BIN=target/release/deskscreen-universal
  lipo -create -output "$BIN" \
    target/aarch64-apple-darwin/release/deskscreen target/x86_64-apple-darwin/release/deskscreen
else
  cargo build --release -p deskscreen
  BIN=target/release/deskscreen
fi

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/Deskscreen"
sed "s/@VERSION@/$VERSION/g" desktop/macos/Info.plist > "$APP/Contents/Info.plist"
cp desktop/assets/AppIcon.icns "$APP/Contents/Resources/"

if [ "${1:-}" = "--universal" ]; then
  codesign --force --sign - --identifier dev.buihie.deskscreen "$APP"
else
  # A stable signature keeps the Accessibility permission across rebuilds.
  scripts/signing.sh setup >/dev/null
  scripts/signing.sh sign "$APP" dev.buihie.deskscreen
fi
echo "$APP ($VERSION)"
