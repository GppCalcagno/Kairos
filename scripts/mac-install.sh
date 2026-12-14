#!/bin/bash
# Builds Kairos.app, signs it with a local self-signed certificate and installs
# it in /Applications. Run it again for every update: `./scripts/mac-install.sh`.
#
# Why a self-signed certificate: macOS ties permissions (Screen Recording,
# Automation) to the app's signature. A stable signature keeps them across
# updates; ad-hoc signed builds would lose them every time.
#
# The certificate lives in a dedicated keychain (kairos-signing.keychain-db),
# whose random password is kept in ~/.config/kairos-signing (only you can read it),
# so signing never asks for your login password.
set -euo pipefail
cd "$(dirname "$0")/.."

IDENTITY="Kairos Local Signing"
CONF_DIR="$HOME/.config/kairos-signing"
KC_NAME="kairos-signing.keychain-db"
KC="$HOME/Library/Keychains/$KC_NAME"

# ---------- 1. Signing keychain and certificate (created once) ----------
mkdir -p "$CONF_DIR" && chmod 700 "$CONF_DIR"
if [ ! -f "$CONF_DIR/keychain-password" ]; then
  openssl rand -hex 24 > "$CONF_DIR/keychain-password"
  chmod 600 "$CONF_DIR/keychain-password"
fi
PW="$(cat "$CONF_DIR/keychain-password")"

if [ ! -f "$KC" ]; then
  security create-keychain -p "$PW" "$KC_NAME"
  security set-keychain-settings "$KC_NAME"   # no auto-lock
fi
security unlock-keychain -p "$PW" "$KC"
if ! security list-keychains -d user | grep -q "$KC_NAME"; then
  # shellcheck disable=SC2046
  security list-keychains -d user -s $(security list-keychains -d user | tr -d '"') "$KC"
fi

if ! security find-identity -p codesigning "$KC" | grep -q "$IDENTITY"; then
  echo "Creating the signing certificate \"$IDENTITY\"…"
  TMP="$(mktemp -d)"
  cat > "$TMP/cert.cnf" <<EOF
[req]
distinguished_name = dn
x509_extensions = ext
prompt = no
[dn]
CN = $IDENTITY
[ext]
basicConstraints = critical,CA:false
keyUsage = critical,digitalSignature
extendedKeyUsage = critical,codeSigning
EOF
  openssl req -x509 -newkey rsa:2048 -nodes -days 3650 -config "$TMP/cert.cnf" \
    -keyout "$TMP/key.pem" -out "$TMP/cert.pem" 2>/dev/null
  openssl pkcs12 -export -inkey "$TMP/key.pem" -in "$TMP/cert.pem" -name "$IDENTITY" \
    -out "$TMP/cert.p12" -passout pass:"$PW"
  security import "$TMP/cert.p12" -k "$KC" -P "$PW" -T /usr/bin/codesign >/dev/null
  security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$PW" "$KC" >/dev/null
  rm -rf "$TMP"
fi

# ---------- 2. Build and sign ----------
echo "Building Kairos.app…"
APPLE_SIGNING_IDENTITY="$IDENTITY" npm run tauri build -- --bundles app
APP="src-tauri/target/release/bundle/macos/Kairos.app"
codesign --verify --deep --strict "$APP"
echo "Signed: $(codesign -dv "$APP" 2>&1 | grep -E '^Authority' | head -1)"

# ---------- 3. Install ----------
osascript -e 'tell application id "dev.peppos.kairos" to quit' >/dev/null 2>&1 || true
sleep 1
rm -rf /Applications/Kairos.app
cp -R "$APP" /Applications/
echo "Installed /Applications/Kairos.app"
open /Applications/Kairos.app
