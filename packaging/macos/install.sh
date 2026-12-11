#!/usr/bin/env bash
# Installs or updates Deskscreen on this Mac from GitHub Releases:
#
#   curl -fsSL https://github.com/hiepcs/esp32-deskscreen/releases/latest/download/install.sh | bash
#
# Puts Deskscreen.app in ~/Applications, lets macOS open it (it isn't
# notarized), signs it with a certificate made on this Mac so the
# Accessibility permission survives updates, and starts it (also at login).
#   DESKSCREEN_VERSION=0.3.0 …   a given version instead of the latest
#   install.sh path/to/Deskscreen-macos.zip   install a downloaded zip
set -euo pipefail
REPO=hiepcs/esp32-deskscreen
APP="$HOME/Applications/Deskscreen.app"
IDENTITY="Deskscreen Local Signing"
KEYCHAIN="$HOME/Library/Keychains/login.keychain-db"

say() { printf '\033[1m%s\033[0m\n' "$*"; }
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

if [ -n "${1:-}" ]; then
  cp "$1" "$tmp/Deskscreen.zip"
else
  if [ -n "${DESKSCREEN_VERSION:-}" ]; then
    url="https://github.com/$REPO/releases/download/v$DESKSCREEN_VERSION/Deskscreen-macos.zip"
  else
    url="https://github.com/$REPO/releases/latest/download/Deskscreen-macos.zip"
  fi
  say "Downloading Deskscreen…"
  curl -fL --progress-bar -o "$tmp/Deskscreen.zip" "$url"
fi
ditto -x -k "$tmp/Deskscreen.zip" "$tmp"
[ -d "$tmp/Deskscreen.app" ] || { echo "The download doesn't contain Deskscreen.app" >&2; exit 1; }

say "Installing to ~/Applications…"
for label in dev.buihie.deskscreen dev.buihie.deskscreen.bridge; do
  launchctl bootout "gui/$(id -u)" "$HOME/Library/LaunchAgents/$label.plist" 2>/dev/null || true
done
pkill -x Deskscreen 2>/dev/null || true
pkill -x deskscreen-bridge 2>/dev/null || true
sleep 1
mkdir -p "$HOME/Applications"
rm -rf "$APP"
mv "$tmp/Deskscreen.app" "$APP"
# Downloaded apps are quarantined; this one isn't notarized, so clear it.
xattr -dr com.apple.quarantine "$APP" 2>/dev/null || true

# A stable signature: macOS keeps the Accessibility permission across updates.
if ! security find-identity -p codesigning "$KEYCHAIN" 2>/dev/null | grep -q "\"$IDENTITY\""; then
  say "Creating a signing certificate for Deskscreen on this Mac (once)…"
  /usr/bin/openssl req -x509 -newkey rsa:2048 -nodes -days 3650 -subj "/CN=$IDENTITY" \
    -keyout "$tmp/key.pem" -out "$tmp/cert.pem" \
    -addext "keyUsage=critical,digitalSignature" \
    -addext "extendedKeyUsage=critical,codeSigning" \
    -addext "basicConstraints=critical,CA:false" 2>/dev/null
  /usr/bin/openssl pkcs12 -export -inkey "$tmp/key.pem" -in "$tmp/cert.pem" \
    -name "$IDENTITY" -out "$tmp/id.p12" -passout pass:deskscreen 2>/dev/null
  security import "$tmp/id.p12" -k "$KEYCHAIN" -P deskscreen -T /usr/bin/codesign >/dev/null
fi
if ! codesign --force --sign "$IDENTITY" --identifier dev.buihie.deskscreen "$APP" 2>/dev/null; then
  echo "note: couldn't sign with \"$IDENTITY\"; using an ad-hoc signature (grant Accessibility again after updates)" >&2
  codesign --force --sign - --identifier dev.buihie.deskscreen "$APP"
fi

# Now Playing on macOS needs media-control (Homebrew).
if ! command -v media-control >/dev/null && [ ! -x /opt/homebrew/bin/media-control ] && [ ! -x /usr/local/bin/media-control ]; then
  if command -v brew >/dev/null; then
    say "Installing media-control (for the Music page)…"
    brew install media-control || echo "note: brew install media-control failed; the Music page stays empty without it" >&2
  else
    echo "note: install Homebrew (https://brew.sh) and run 'brew install media-control' for the Music page" >&2
  fi
fi

touch "$HOME/Library/Application Support/deskscreen/.start-at-login-set" 2>/dev/null || true
"$APP/Contents/MacOS/Deskscreen" install >/dev/null
say "Deskscreen $(defaults read "$APP/Contents/Info" CFBundleShortVersionString) is installed and running."
echo "Click the 3×3 dots in the menu bar to set up your buttons."
echo "For hotkey and mute buttons: Deskscreen → Status → Grant Accessibility…"
