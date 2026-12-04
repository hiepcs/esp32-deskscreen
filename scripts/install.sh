#!/usr/bin/env bash
# Builds Deskscreen.app from source, installs it to ~/Applications and starts
# it (it then also starts at login). The screen's firmware is separate:
# scripts/flash.sh
set -euo pipefail
cd "$(dirname "$0")/.."
scripts/build-mac-app.sh
DEST="$HOME/Applications/Deskscreen.app"

# Stop the running copy (and the old separate bridge) before replacing it.
launchctl bootout "gui/$(id -u)" "$HOME/Library/LaunchAgents/dev.buihie.deskscreen.plist" 2>/dev/null || true
launchctl bootout "gui/$(id -u)" "$HOME/Library/LaunchAgents/dev.buihie.deskscreen.bridge.plist" 2>/dev/null || true
pkill -x Deskscreen 2>/dev/null || true
pkill -x deskscreen-bridge 2>/dev/null || true
sleep 1

mkdir -p "$HOME/Applications"
rm -rf "$DEST"
cp -R target/release/Deskscreen.app "$DEST"
touch "$HOME/Library/Application Support/deskscreen/.start-at-login-set" 2>/dev/null || true
"$DEST/Contents/MacOS/Deskscreen" install
echo "installed $DEST — it's in the menu bar (the 3×3 dots); click it to open the window"
