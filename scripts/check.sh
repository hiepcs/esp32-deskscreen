#!/usr/bin/env bash
# Checks the tools deskscreen needs and says how to get the missing ones.
# Exit code 0 = everything needed for the Mac side and for flashing is there.
set -uo pipefail
missing=0
need() { # name, test command, how to install
  if eval "$2" >/dev/null 2>&1; then printf '  ✓ %s\n' "$1"
  else printf '  ✗ %s — %s\n' "$1" "$3"; missing=1; fi
}
echo "deskscreen prerequisites:"
need "Homebrew"                 "command -v brew"          "https://brew.sh"
need "media-control"            "command -v media-control" "brew install media-control"
need "Xcode Command Line Tools" "xcrun --find swift"       "xcode-select --install"
need "Rust (cargo)"             "command -v cargo"         "https://rustup.rs"
need "PlatformIO (pio)"         "command -v pio"           "brew install platformio   (or: pipx install platformio)"
need "Python 3"                 "command -v python3"       "brew install python"
if python3 -c 'import PIL' >/dev/null 2>&1; then echo "  ✓ Pillow (app icon)"
else echo "  · Pillow missing — optional, only for the app icon: python3 -m pip install pillow"; fi
exit $missing
