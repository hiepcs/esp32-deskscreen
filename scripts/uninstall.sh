#!/usr/bin/env bash
# Removes the bridge (LaunchAgent), Deskscreen.app and, with --all, your
# configuration, images, stats and logs. The screen keeps its firmware.
set -euo pipefail
LABEL=dev.buihie.deskscreen.bridge
launchctl bootout "gui/$(id -u)" "$HOME/Library/LaunchAgents/$LABEL.plist" 2>/dev/null || true
rm -f "$HOME/Library/LaunchAgents/$LABEL.plist"
pkill -x Deskscreen 2>/dev/null || true
rm -rf "$HOME/Applications/Deskscreen.app"
support="$HOME/Library/Application Support/deskscreen"
if [ "${1:-}" = "--all" ]; then
  rm -rf "$support" "$HOME/Library/Logs/deskscreen"
  echo "Removed the bridge, the app, configuration and logs."
else
  rm -f "$support/deskscreen-bridge" "$support/bridge.sock"
  echo "Removed the bridge and the app. Kept your configuration in $support (use --all to remove it)."
fi
echo "The signing identity \"Deskscreen Local Signing\" stays in your login keychain (delete it in Keychain Access if you like)."
