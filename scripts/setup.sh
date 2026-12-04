#!/usr/bin/env bash
# Sets up deskscreen on this Mac from a fresh clone: checks tools, flashes the
# screen (if plugged in), installs the bridge and Deskscreen.app.
#   scripts/setup.sh              everything
#   scripts/setup.sh --no-flash   Mac side only
set -euo pipefail
cd "$(dirname "$0")/.."
scripts/check.sh || { echo; echo "Install the missing tools above, then run this again."; exit 1; }
echo
if [ "${1:-}" != "--no-flash" ]; then
  scripts/flash.sh || echo "(skipped flashing — run scripts/flash.sh once the screen is plugged in)"
  echo
fi
scripts/install.sh
echo
echo "Done. Open Deskscreen from ~/Applications (or Spotlight) to set up your buttons."
echo "For hotkey buttons: Deskscreen → Status → Grant Accessibility…"
