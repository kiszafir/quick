#!/usr/bin/env bash
# Ad-hoc sign the built quick.app and package it into a .dmg.
#
# Used by the release workflow (and runnable locally) AFTER
#   npx tauri build --target <triple> --bundles app
#
# Usage: scripts/package-macos.sh <rust-target-triple> [output-dir]
#   e.g. scripts/package-macos.sh aarch64-apple-darwin dist-macos
#
# Ad-hoc signing ("--sign -") gives the app a valid code signature with no
# Apple Developer certificate. It is NOT notarization: Gatekeeper will still
# say the developer can't be verified, but the app is no longer reported as
# "damaged" because its signature is intact. Free, no Apple account needed.
#
# Output: <output-dir>/quick_<version>_<arch>.dmg where <arch> is "aarch64"
# (Apple Silicon) or "x64" (Intel), the same names Tauri itself uses.
set -euo pipefail

TARGET="${1:?usage: $0 <rust-target-triple> [output-dir]}"
OUT_DIR="${2:-dist-macos}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"

case "$TARGET" in
  aarch64-apple-darwin) ARCH="aarch64" ;;
  x86_64-apple-darwin) ARCH="x64" ;;
  *) echo "unsupported target: $TARGET" >&2; exit 1 ;;
esac

VERSION="$(node -p "require('$ROOT/src-tauri/tauri.conf.json').version")"
APP="$ROOT/src-tauri/target/$TARGET/release/bundle/macos/quick.app"
DMG_NAME="quick_${VERSION}_${ARCH}.dmg"

if [[ ! -d "$APP" ]]; then
  echo "quick.app not found at $APP — run: npx tauri build --target $TARGET --bundles app" >&2
  exit 1
fi

echo "==> Ad-hoc signing $APP"
codesign --deep --force --sign - "$APP"

echo "==> Verifying signature"
codesign --verify --deep --strict --verbose=2 "$APP"
codesign -dv "$APP" 2>&1 | grep -E "^(Identifier|Signature|Format)" || true

echo "==> Building $DMG_NAME"
STAGING="$(mktemp -d)"
trap 'rm -rf "$STAGING"' EXIT
# ditto preserves the bundle's signature and extended attributes exactly.
ditto "$APP" "$STAGING/quick.app"
ln -s /Applications "$STAGING/Applications"
mkdir -p "$OUT_DIR"
rm -f "$OUT_DIR/$DMG_NAME"
hdiutil create -volname "quick" -srcfolder "$STAGING" -fs HFS+ -format UDZO -ov "$OUT_DIR/$DMG_NAME" >/dev/null

echo "==> Checking the app inside the dmg is still validly signed"
MOUNT="$(mktemp -d)"
hdiutil attach "$OUT_DIR/$DMG_NAME" -nobrowse -readonly -mountpoint "$MOUNT" >/dev/null
codesign --verify --deep --strict "$MOUNT/quick.app" && echo "signature inside dmg: valid"
hdiutil detach "$MOUNT" >/dev/null

echo "==> Done: $OUT_DIR/$DMG_NAME"
