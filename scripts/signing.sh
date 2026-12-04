#!/usr/bin/env bash
# Local code signing, so macOS privacy permissions (Accessibility for hotkey
# buttons) survive rebuilds. Ad-hoc signatures change with every build, and
# macOS forgets the permission each time; a certificate-based one doesn't.
#
#   scripts/signing.sh setup                 create the identity (once per Mac)
#   scripts/signing.sh sign PATH IDENTIFIER   sign with it (ad hoc if missing)
set -euo pipefail
NAME="Deskscreen Local Signing"
KEYCHAIN="$HOME/Library/Keychains/login.keychain-db"

have_identity() { security find-identity -p codesigning "$KEYCHAIN" 2>/dev/null | grep -q "\"$NAME\""; }

case "${1:-}" in
  setup)
    if have_identity; then echo "identity \"$NAME\" already exists"; exit 0; fi
    tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
    openssl req -x509 -newkey rsa:2048 -nodes -days 3650 -subj "/CN=$NAME" \
      -keyout "$tmp/key.pem" -out "$tmp/cert.pem" \
      -addext "keyUsage=critical,digitalSignature" \
      -addext "extendedKeyUsage=critical,codeSigning" \
      -addext "basicConstraints=critical,CA:false" 2>/dev/null
    openssl pkcs12 -export -legacy -inkey "$tmp/key.pem" -in "$tmp/cert.pem" \
      -name "$NAME" -out "$tmp/id.p12" -passout pass:deskscreen 2>/dev/null \
      || openssl pkcs12 -export -inkey "$tmp/key.pem" -in "$tmp/cert.pem" \
           -name "$NAME" -out "$tmp/id.p12" -passout pass:deskscreen
    security import "$tmp/id.p12" -k "$KEYCHAIN" -P deskscreen -T /usr/bin/codesign >/dev/null
    echo "created \"$NAME\" in the login keychain"
    ;;
  sign)
    path="$2"; identifier="$3"
    if have_identity; then
      codesign --force --sign "$NAME" --identifier "$identifier" "$path"
    else
      echo "note: no \"$NAME\" identity (run scripts/signing.sh setup); signing ad hoc" >&2
      codesign --force --sign - --identifier "$identifier" "$path"
    fi
    ;;
  *) sed -n '2,9p' "$0"; exit 2 ;;
esac
