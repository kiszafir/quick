#!/usr/bin/env bash
# quick — tiszta újratelepítés macOS-en / clean reinstall on macOS
#
# Egy lépésben:
#   1. bezárja a futó quick-et
#   2. törli az ELŐZŐ példányokat: quick.app az Alkalmazásokban (és a saját
#      ~/Applications mappádban), valamint a régi quick_*.dmg fájlokat a
#      Letöltésekből
#   3. letölti a LEGÚJABB kiadást a GitHubról (a Macednek megfelelőt:
#      Apple Silicon = aarch64, Intel = x64)
#   4. leveszi a karantént a .dmg-ről, telepíti a quick.app-ot, és arról is
#      leveszi a karantént
#   5. elindítja a quick-et
#
# A beállításaid és a kulcstartóban mentett API-kulcsod MEGMARADNAK.
#
# Használat (Terminal) — mindig a legújabb verziót telepíti:
#   curl -fsSL https://github.com/kiszafir/quick/releases/latest/download/install-quick-macos.sh | bash
#
# Csak törlés (eltávolítás), letöltés nélkül:
#   curl -fsSL https://github.com/kiszafir/quick/releases/latest/download/install-quick-macos.sh | bash -s -- --uninstall
#
# Testing overrides: QUICK_DOWNLOADS, QUICK_APPS_DIR (replaces both app
# folders), QUICK_NO_OPEN=1, QUICK_NO_QUIT=1, QUICK_REPO.
set -euo pipefail

REPO="${QUICK_REPO:-kiszafir/quick}"
DOWNLOADS="${QUICK_DOWNLOADS:-$HOME/Downloads}"
if [[ -n "${QUICK_APPS_DIR:-}" ]]; then
  APPS_DIR="$QUICK_APPS_DIR"
  OLD_APP_DIRS=("$QUICK_APPS_DIR")
else
  APPS_DIR="/Applications"
  OLD_APP_DIRS=("/Applications" "$HOME/Applications")
fi
APP="$APPS_DIR/quick.app"

say() { printf '\033[1m%s\033[0m\n' "$*"; }
ok() { printf '  ✓ %s\n' "$*"; }
warn() { printf '  ! %s\n' "$*" >&2; }
die() { printf '\n✗ %s\n' "$*" >&2; exit 1; }

[[ "$(uname -s)" == "Darwin" ]] || die "Ez a szkript csak macOS-en fut."
case "$(uname -m)" in
  arm64) ARCH="aarch64" ;;
  x86_64) ARCH="x64" ;;
  *) die "Ismeretlen processzor: $(uname -m)" ;;
esac

quit_quick() {
  [[ "${QUICK_NO_QUIT:-0}" == "1" ]] && return 0
  if pgrep -xq quick; then
    osascript -e 'tell application "quick" to quit' >/dev/null 2>&1 || true
    sleep 1
    pkill -x quick 2>/dev/null || true
    sleep 1
    ok "a futó quick bezárva"
  fi
}

remove_old() {
  local removed=0 dir f
  for dir in "${OLD_APP_DIRS[@]}"; do
    if [[ -d "$dir/quick.app" ]]; then
      rm -rf "$dir/quick.app" || die "Nem tudom törölni: $dir/quick.app (próbáld: sudo)"
      ok "törölve: $dir/quick.app"
      removed=1
    fi
  done
  for f in "$DOWNLOADS"/quick_*.dmg; do
    [[ -e "$f" ]] || continue
    rm -f "$f"
    ok "törölve: $f"
    removed=1
  done
  [[ "$removed" == "1" ]] || ok "nem volt korábbi példány"
}

echo
if [[ "${1:-}" == "--uninstall" ]]; then
  say "quick eltávolítása"
  quit_quick
  remove_old
  echo
  say "Kész. A beállítások és a mentett API-kulcs megmaradtak."
  exit 0
fi

say "quick — tiszta újratelepítés ($ARCH)"
echo

say "1/5  A legújabb kiadás megkeresése"
JSON="$(curl -fsSL -H "Accept: application/vnd.github+json" "https://api.github.com/repos/$REPO/releases/latest")" \
  || die "Nem érem el a GitHubot. Van internetkapcsolat?"
URL="$(printf '%s' "$JSON" | grep -o "https://[^\"]*/quick_[^\"]*_${ARCH}\.dmg" | head -n1 || true)"
[[ -n "$URL" ]] || die "A legújabb kiadásban nincs quick_<verzió>_${ARCH}.dmg."
NAME="$(basename "$URL")"
ok "$NAME"

say "2/5  A korábbi példányok törlése"
quit_quick
remove_old

say "3/5  Letöltés"
mkdir -p "$DOWNLOADS"
DMG="$DOWNLOADS/$NAME"
curl -fL --progress-bar -o "$DMG" "$URL" || die "A letöltés nem sikerült: $URL"
xattr -d com.apple.quarantine "$DMG" 2>/dev/null || true
ok "$DMG (karantén nélkül)"

say "4/5  Telepítés"
MOUNT="$(mktemp -d /tmp/quick-dmg.XXXXXX)"
cleanup() {
  hdiutil detach "$MOUNT" -quiet >/dev/null 2>&1 || true
  rmdir "$MOUNT" 2>/dev/null || true
}
trap cleanup EXIT
hdiutil attach "$DMG" -nobrowse -readonly -mountpoint "$MOUNT" -quiet || die "Nem sikerült megnyitni: $DMG"
[[ -d "$MOUNT/quick.app" ]] || die "A lemezképben nincs quick.app."
[[ -w "$APPS_DIR" ]] || die "Nincs írási jogod ide: $APPS_DIR."
ditto "$MOUNT/quick.app" "$APP"
cleanup
trap - EXIT
xattr -dr com.apple.quarantine "$APP" 2>/dev/null || true
if xattr -r "$APP" 2>/dev/null | grep -q com.apple.quarantine; then
  die "Nem sikerült levenni a karantént: $APP"
fi
VERSION="$(/usr/libexec/PlistBuddy -c 'Print CFBundleShortVersionString' "$APP/Contents/Info.plist" 2>/dev/null || echo "?")"
ok "$APP — verzió: $VERSION, karantén levéve"
codesign --verify --deep --strict "$APP" 2>/dev/null && ok "az aláírás ép (ad-hoc)" || warn "az aláírás nem ellenőrizhető"

say "5/5  Indítás"
if [[ "${QUICK_NO_OPEN:-0}" != "1" ]]; then
  open "$APP" || warn "Nem sikerült elindítani — nyisd meg az Alkalmazások mappából."
fi
echo
say "Kész! A quick $VERSION fut a menüsorban (a képernyő tetején)."
echo "  Ha a macOS rákérdez a kulcstartóra: „Mindig engedélyezés”."
echo "  Ha a gyorsbillentyű nem másolja a kijelölést: Rendszerbeállítások → Adatvédelem és biztonság →"
echo "  Kisegítő lehetőségek → kapcsold KI, majd újra BE a quick-et (új verziónál ez kellhet)."
