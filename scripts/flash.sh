#!/usr/bin/env bash
# Flashes the firmware to the screen over USB.
#   scripts/flash.sh            find the screen's port automatically
#   scripts/flash.sh /dev/cu.usbserial-XXXX
# The bridge keeps the serial port open, so it's paused while flashing.
set -euo pipefail
cd "$(dirname "$0")/.."
LABEL=dev.buihie.deskscreen.bridge
AGENT="$HOME/Library/LaunchAgents/$LABEL.plist"

port="${1:-}"
if [ -z "$port" ]; then
  ports=(/dev/cu.usbserial-* /dev/cu.wchusbserial*)
  found=()
  for p in "${ports[@]}"; do [ -e "$p" ] && found+=("$p"); done
  case ${#found[@]} in
    0) echo "No screen found. Plug it in with a data USB cable, then try again." >&2; exit 1 ;;
    1) port="${found[0]}" ;;
    *) echo "Several serial devices: ${found[*]}. Pass the screen's port: scripts/flash.sh /dev/cu.usbserial-XXXX" >&2; exit 1 ;;
  esac
fi
echo "Flashing the screen on $port"

paused=false
if launchctl print "gui/$(id -u)/$LABEL" >/dev/null 2>&1; then
  launchctl bootout "gui/$(id -u)" "$AGENT" 2>/dev/null || true
  paused=true
fi
resume() { if $paused; then launchctl bootstrap "gui/$(id -u)" "$AGENT" 2>/dev/null || true; echo "bridge restarted"; fi; }
trap resume EXIT

(cd firmware && pio run -e deskscreen -t upload --upload-port "$port")
