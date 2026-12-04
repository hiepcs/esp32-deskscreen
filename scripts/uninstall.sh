#!/usr/bin/env bash
# Removes Deskscreen.app and its start-at-login entry and, with --all, your
# configuration, images, stats and logs. The screen keeps its firmware.
set -euo pipefail
for label in dev.buihie.deskscreen dev.buihie.deskscreen.bridge; do
  launchctl bootout "gui/$(id -u)" "$HOME/Library/LaunchAgents/$label.plist" 2>/dev/null || true
  rm -f "$HOME/Library/LaunchAgents/$label.plist"
done
pkill -x Deskscreen 2>/dev/null || true
pkill -x deskscreen-bridge 2>/dev/null || true
rm -rf "$HOME/Applications/Deskscreen.app" /Applications/Deskscreen.app 2>/dev/null || true
support="$HOME/Library/Application Support/deskscreen"
if [ "${1:-}" = "--all" ]; then
  rm -rf "$support" "$HOME/Library/Logs/deskscreen"
  echo "Removed Deskscreen, its configuration and logs."
else
  rm -f "$support/deskscreen-bridge" "$support/bridge.sock" "$support/.start-at-login-set"
  echo "Removed Deskscreen. Kept your configuration in $support (use --all to remove it)."
fi
echo "The signing identity \"Deskscreen Local Signing\" (if you built from source) stays in your login keychain."
