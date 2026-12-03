#!/usr/bin/env bash
# quick — macOS karantén-feloldás / quarantine fix
#
# macOS marks downloaded files as "quarantined". quick isn't notarized by
# Apple (it's a free app, only ad-hoc signed), so Gatekeeper may then say
# "quick is damaged and can't be opened". The file is NOT corrupted; this
# script clears the quarantine and installs quick in one go:
#
#   1. finds the downloaded quick_<version>_<arch>.dmg (newest, matching
#      this Mac: aarch64 = Apple Silicon, x64 = Intel) in ~/Downloads
#   2. clears the quarantine on the .dmg
#   3. copies quick.app into /Applications (replacing an older copy)
#   4. clears the quarantine on /Applications/quick.app
#   5. opens quick
#
# Usage (Terminal):
#   bash ~/Downloads/fix-quarantine-macos.sh              # auto-find the dmg
#   bash ~/Downloads/fix-quarantine-macos.sh <file.dmg>   # a specific dmg
#   bash ~/Downloads/fix-quarantine-macos.sh --app-only   # quick is already in
#                                                         # Applications: only
#                                                         # clear its quarantine
#
# Run it with `bash …` as shown: that works even though this script was
# downloaded (and is itself quarantined). It needs no administrator password
# unless /Applications isn't writable for your user.
#
# Testing overrides: QUICK_DOWNLOADS (default ~/Downloads),
# QUICK_APPS_DIR (default /Applications), QUICK_NO_OPEN=1 (don't launch).
set -euo pipefail

DOWNLOADS="${QUICK_DOWNLOADS:-$HOME/Downloads}"
APPS_DIR="${QUICK_APPS_DIR:-/Applications}"
APP="$APPS_DIR/quick.app"

say() { printf '\033[1m%s\033[0m\n' "$*"; }
ok() { printf '  ✓ %s\n' "$*"; }
warn() { printf '  ! %s\n' "$*" >&2; }
die() { printf '\n✗ %s\n' "$*" >&2; exit 1; }

[[ "$(uname -s)" == "Darwin" ]] || die "Ez a szkript csak macOS-en fut. / This script is for macOS only."

# Remove the quarantine attribute (recursively for folders). Missing = fine.
clear_quarantine() {
  local target="$1"
  if [[ -d "$target" ]]; then
    xattr -dr com.apple.quarantine "$target" 2>/dev/null || true
  else
    xattr -d com.apple.quarantine "$target" 2>/dev/null || true
  fi
  if xattr -r "$target" 2>/dev/null | grep -q com.apple.quarantine; then
    die "Nem sikerült levenni a karantént: $target"
  fi
}

finish() {
  say "4/4  Karantén levétele az appról"
  clear_quarantine "$APP"
  ok "$APP — karantén levéve"
  if codesign --verify --deep --strict "$APP" 2>/dev/null; then
    ok "Az app aláírása ép (ad-hoc aláírás)"
  else
    warn "Az aláírás nem ellenőrizhető — az app ettől még elindulhat."
  fi
  echo
  say "Kész! A quick a menüsorban fut (a képernyő tetején)."
  echo "  Első használatkor engedélyezd: Rendszerbeállítások → Adatvédelem és biztonság → Kisegítő lehetőségek → quick."
  echo "  Ha a macOS mégis tiltaná: Rendszerbeállítások → Adatvédelem és biztonság → lent: „Megnyitás mindenképp”."
  if [[ "${QUICK_NO_OPEN:-0}" != "1" ]]; then
    open "$APP" || warn "Nem sikerült elindítani — nyisd meg az Alkalmazások mappából."
  fi
}

# --- Only clear the quarantine of an already installed app -------------------
if [[ "${1:-}" == "--app-only" ]]; then
  [[ -d "$APP" ]] || die "Nem található: $APP — előbb húzd a quick-et az Alkalmazások mappába, vagy futtasd a szkriptet --app-only nélkül."
  finish
  exit 0
fi

# --- Find the .dmg ---------------------------------------------------------------
case "$(uname -m)" in
  arm64) ARCH="aarch64" ;;
  x86_64) ARCH="x64" ;;
  *) ARCH="" ;;
esac

if [[ -n "${1:-}" ]]; then
  DMG="$1"
  [[ -f "$DMG" ]] || die "Nem található a fájl: $DMG"
else
  # Newest quick_*_<arch>.dmg in Downloads (also matches "… (1).dmg" copies).
  DMG="$(ls -t "$DOWNLOADS"/quick_*_"$ARCH"*.dmg 2>/dev/null | head -n1 || true)"
  if [[ -z "$DMG" ]]; then
    OTHER="$(ls -t "$DOWNLOADS"/quick_*.dmg 2>/dev/null | head -n1 || true)"
    if [[ -n "$OTHER" ]]; then
      die "Csak ezt találtam: $(basename "$OTHER") — ez nem ehhez a Machez való. Ehhez a Machez a quick_<verzió>_${ARCH}.dmg kell (Apple Silicon: aarch64, Intel: x64)."
    fi
    die "Nem találok quick_*_${ARCH}.dmg fájlt itt: $DOWNLOADS. Add meg az útvonalat: bash $0 /útvonal/quick_<verzió>_${ARCH}.dmg"
  fi
fi

DMG_NAME="$(basename "$DMG")"
if [[ "$DMG_NAME" == *_aarch64* && "$ARCH" == "x64" ]]; then
  warn "Ez az Apple Silicon (aarch64) változat, de ez a Mac Intel — az x64 változat kell."
fi
if [[ "$DMG_NAME" == *_x64* && "$ARCH" == "aarch64" ]]; then
  warn "Ez az Intel (x64) változat; Apple Siliconon is fut, de az aarch64 változat a megfelelő."
fi

echo
say "quick telepítése: $(basename "$DMG")"
echo

say "1/4  Karantén levétele a .dmg-ről"
clear_quarantine "$DMG"
ok "karantén levéve"

say "2/4  A lemezkép csatolása"
MOUNT="$(mktemp -d /tmp/quick-dmg.XXXXXX)"
cleanup() {
  hdiutil detach "$MOUNT" -quiet >/dev/null 2>&1 || true
  rmdir "$MOUNT" 2>/dev/null || true
}
trap cleanup EXIT
hdiutil attach "$DMG" -nobrowse -readonly -mountpoint "$MOUNT" -quiet || die "Nem sikerült megnyitni a lemezképet: $DMG"
[[ -d "$MOUNT/quick.app" ]] || die "A lemezképben nincs quick.app."
ok "csatolva"

say "3/4  Másolás az Alkalmazások mappába"
if pgrep -xq quick; then
  warn "A quick fut — bezárom a frissítéshez."
  osascript -e 'tell application "quick" to quit' >/dev/null 2>&1 || pkill -x quick || true
  sleep 1
fi
if [[ ! -w "$APPS_DIR" ]]; then
  die "Nincs írási jogod ide: $APPS_DIR. Futtasd így: sudo bash $0 \"$DMG\""
fi
rm -rf "$APP"
ditto "$MOUNT/quick.app" "$APP"
ok "$APP"

cleanup
trap - EXIT

finish
