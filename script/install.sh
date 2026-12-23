#!/usr/bin/env bash
# Install QStar on Linux (Linux Mint 21 or later, Ubuntu 22.04 or later, or
# another 64-bit Linux with glibc 2.35 or later):
#
#   wget -4 -qO- https://raw.githubusercontent.com/sathwik-e/qstar/main/script/install.sh | bash
#
# It downloads the latest release, checks it against its published SHA-256,
# puts QStar in ~/.local/share/qstar, adds it to the app menu and adds the
# `qstar` command (~/.local/bin/qstar). Run it again to update; QStar also
# updates itself. Only missing system libraries need your password (apt).
#
#   … | bash -s -- --uninstall      remove QStar (your settings stay)
#   … | bash -s -- --file X.tar.gz  install a downloaded tarball
set -euo pipefail

REPO=sathwik-e/qstar
APP_ID=dev.qstar.app
DATA=${XDG_DATA_HOME:-$HOME/.local/share}
DEST=$DATA/qstar
BIN=$HOME/.local/bin
DESKTOP=$DATA/applications/$APP_ID.desktop
ICON=$DATA/icons/hicolor/512x512/apps/$APP_ID.png

say() { printf '%s\n' "$*"; }
die() { printf 'qstar install: %s\n' "$*" >&2; exit 1; }

FILE=""
case "${1:-}" in
  --uninstall)
    rm -rf "$DEST" "$DESKTOP" "$ICON"
    if [ -f "$BIN/qstar" ] && grep -q "QStar command line launcher" "$BIN/qstar"; then rm -f "$BIN/qstar"; fi
    command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database -q "$DATA/applications" 2>/dev/null || true
    say "QStar is uninstalled. Your settings are still in ~/.config/qstar; delete that folder to remove them too."
    exit 0 ;;
  --file) FILE=${2:?--file needs a QStar-<version>-linux-x64.tar.gz} ;;
  "") ;;
  *) die "unknown option: $1" ;;
esac

[ "$(uname -s)" = Linux ] || die "this installer is for Linux. On a Mac: brew install --cask sathwik-e/qstar/qstar"
[ "$(uname -m)" = x86_64 ] || die "QStar for Linux is built for 64-bit Intel and AMD processors (x86_64); this is $(uname -m)."
[ "$(id -u)" != 0 ] || [ -n "${QSTAR_ALLOW_ROOT:-}" ] || die "run this as yourself, not with sudo: it installs into your home folder and asks for your password only if it needs to."

fetch() { # fetch URL FILE
  if command -v curl >/dev/null 2>&1; then
    curl -fsSL --retry 3 -o "$2" "$1"
  elif command -v wget >/dev/null 2>&1; then
    wget -q --tries=3 -O "$2" "$1"
  else
    die "neither curl nor wget is installed (sudo apt install curl)"
  fi
}

TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT

if [ -z "$FILE" ]; then
  fetch "https://api.github.com/repos/$REPO/releases/latest" "$TMP/release.json" || die "couldn't reach GitHub"
  TAG=$(sed -n 's/^ *"tag_name": *"\(v[0-9][0-9.]*\)".*/\1/p' "$TMP/release.json" | head -n 1)
  [ -n "$TAG" ] || die "couldn't read the latest release from GitHub"
  VERSION=${TAG#v}
  NAME="QStar-$VERSION-linux-x64.tar.gz"
  say "Downloading QStar $VERSION…"
  fetch "https://github.com/$REPO/releases/download/$TAG/$NAME" "$TMP/$NAME" || die "QStar $VERSION has no Linux download yet"
  fetch "https://github.com/$REPO/releases/download/$TAG/$NAME.sha256" "$TMP/$NAME.sha256" || die "couldn't download $NAME.sha256"
  want=$(cut -d' ' -f1 "$TMP/$NAME.sha256")
  have=$(sha256sum "$TMP/$NAME" | cut -d' ' -f1)
  [ "${#want}" = 64 ] && [ "$want" = "$have" ] || die "the download doesn't match its published checksum; nothing was installed"
  FILE=$TMP/$NAME
fi

mkdir "$TMP/x"
tar -xzf "$FILE" -C "$TMP/x" || die "couldn't unpack $FILE"
NEW=$TMP/x/qstar
[ -x "$NEW/qstar" ] && [ -f "$NEW/.qstar-release" ] || die "$FILE isn't a QStar for Linux download"

# System libraries QStar needs (GTK and WebKitGTK for the browser and
# previews; the rest for drawing and the keyboard). Linux Mint has most of
# them already. Each line is one package; Ubuntu 24.04 (Mint 22) renamed a
# few to …t64, so either name counts.
NEEDED="libwebkit2gtk-4.1-0
libgtk-3-0t64|libgtk-3-0
libxkbcommon0
libxkbcommon-x11-0
libx11-xcb1
libxcb1
libfontconfig1
libfreetype6
libvulkan1
libegl1
libgl1
libasound2t64|libasound2
libssl3t64|libssl3
libzstd1
xdg-utils"
installed() { dpkg-query -W -f='${Status}' "$1" 2>/dev/null | grep -q 'ok installed'; }
if command -v dpkg-query >/dev/null 2>&1 && command -v apt-get >/dev/null 2>&1; then
  MISSING=""
  while IFS= read -r line; do
    ok=""
    for p in ${line//|/ }; do installed "$p" && ok=1 && break; done
    [ -n "$ok" ] && continue
    pick=""
    for p in ${line//|/ }; do
      if apt-cache show "$p" >/dev/null 2>&1; then pick=$p; break; fi
    done
    MISSING="$MISSING ${pick:-${line%%|*}}"
  done <<<"$NEEDED"
  if [ -n "$MISSING" ]; then
    say "QStar needs these system libraries:$MISSING"
    if [ "$(id -u)" = 0 ]; then SUDO=""; else SUDO=sudo; say "Installing them with apt (your password may be asked)…"; fi
    $SUDO apt-get update -qq || true
    $SUDO env DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends $MISSING \
      || die "couldn't install:$MISSING. Install them with: sudo apt install$MISSING"
  fi
fi
if missing=$(ldd "$NEW/qstar" 2>/dev/null | grep 'not found'); then
  die "QStar can't find these libraries:
$missing"
fi

# Swap the folder in whole, so a running QStar keeps working until it
# restarts and nothing is left half-written.
mkdir -p "$DATA"
rm -rf "$DATA/.qstar-new" "$DATA/.qstar-old"
mv "$NEW" "$DATA/.qstar-new"
[ -e "$DEST" ] && mv "$DEST" "$DATA/.qstar-old"
mv "$DATA/.qstar-new" "$DEST"
rm -rf "$DATA/.qstar-old"
VERSION=$("$DEST/qstar" --version)

# The app menu: launcher, icon, "Open With" for text files.
desktop_quote() { printf '"%s"' "$(printf '%s' "$1" | sed -e 's/\\/\\\\\\\\/g' -e 's/"/\\\\"/g' -e 's/`/\\\\`/g' -e 's/\$/\\\\$/g')"; }
EXEC=$(desktop_quote "$DEST/qstar")
mkdir -p "$(dirname "$DESKTOP")" "$(dirname "$ICON")"
cp "$DEST/qstar.png" "$ICON"
cat >"$DESKTOP" <<EOF
[Desktop Entry]
Type=Application
Name=QStar
GenericName=Code Editor
Comment=A fast, native code editor
Exec=$EXEC %F
Icon=$APP_ID
Terminal=false
Categories=Development;TextEditor;IDE;
MimeType=text/plain;
Keywords=editor;code;programming;ide;
StartupNotify=true
StartupWMClass=$APP_ID
Actions=new-window;

[Desktop Action new-window]
Name=New Window
Exec=$EXEC --new-window
EOF
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database -q "$DATA/applications" 2>/dev/null || true
touch "$DATA/icons/hicolor" 2>/dev/null || true

# The `qstar` command.
if ! "$DEST/qstar" --install-shell-command >/dev/null; then
  say "Note: $BIN/qstar belongs to another program, so the qstar command wasn't installed."
fi

say "QStar $VERSION is installed. Open it from the app menu (Programming → QStar), or run: qstar"
case ":$PATH:" in
  *":$BIN:"*) ;;
  *) say "The qstar command works in new terminals after you log out and back in (~/.local/bin isn't on PATH yet)." ;;
esac

# The review is also shown on first launch for headless or unattended installs.
if [ -t 1 ] && [ -z "${CI:-}" ] && [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then
  "$DEST/qstar" --review-tools </dev/null >/dev/null 2>&1 &
fi
