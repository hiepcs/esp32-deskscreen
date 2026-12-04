#!/usr/bin/env bash
# Builds Deskscreen.app (with a bundled deskscreen-bridge) and installs it to
# ~/Applications. Needs only the Command Line Tools: no Xcode project.
set -euo pipefail
cd "$(dirname "$0")"
ROOT=..
APP=build/Deskscreen.app

swift build -c release
(cd "$ROOT" && cargo build --release -p deskscreen-bridge)

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$(swift build -c release --show-bin-path)/Deskscreen" "$APP/Contents/MacOS/"
cp Resources/Info.plist "$APP/Contents/"
cp "$ROOT/assets/icons/icons.tsv" "$ROOT/assets/icons/MaterialSymbolsSubset.ttf" "$ROOT/assets/keys.tsv" \
  "$APP/Contents/Resources/"
cp "$ROOT/target/release/deskscreen-bridge" "$APP/Contents/Resources/"
python3 Resources/make_icon.py "$APP/Contents/Resources/AppIcon.icns" \
  || echo "note: no app icon (needs Pillow: python3 -m pip install pillow)"

# A stable signature keeps macOS privacy permissions across rebuilds.
"$ROOT/scripts/signing.sh" sign "$APP/Contents/Resources/deskscreen-bridge" dev.buihie.deskscreen.bridge
"$ROOT/scripts/signing.sh" sign "$APP" dev.buihie.deskscreen.config

# A running copy would keep the old code: quit it, install, reopen it.
was_running=false
if pgrep -x Deskscreen >/dev/null; then
  was_running=true
  pkill -x Deskscreen || true
  sleep 1
fi
mkdir -p ~/Applications
rm -rf ~/Applications/Deskscreen.app
cp -R "$APP" ~/Applications/
echo "installed ~/Applications/Deskscreen.app"
if $was_running; then open ~/Applications/Deskscreen.app; echo "reopened it"; fi
