#!/usr/bin/env bash
# Builds, signs and installs the bridge (LaunchAgent) and Deskscreen.app.
# Firmware is separate: cd firmware && pio run -e deskscreen -t upload
set -euo pipefail
cd "$(dirname "$0")/.."
scripts/signing.sh setup >/dev/null
cargo build --release -p deskscreen-bridge
scripts/signing.sh sign target/release/deskscreen-bridge dev.buihie.deskscreen.bridge
target/release/deskscreen-bridge install
app/build.sh
