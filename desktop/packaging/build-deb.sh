#!/bin/sh
# Builds the desktop client as a Debian package: target/debian/open-notes_<version>_<arch>.deb
# Usage: desktop/packaging/build-deb.sh   (from anywhere; needs cargo, dpkg-deb, dpkg-shlibdeps)
set -eu

HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
APP_ID=com.example.OpenNotes
PATH="$HOME/.cargo/bin:$PATH"

cd "$ROOT"
cargo build --release --locked -p opennotes-gtk
VERSION=$(cargo metadata --no-deps --format-version 1 \
  | sed -n 's/.*"name":"opennotes-gtk","version":"\([^"]*\)".*/\1/p')
ARCH=$(dpkg --print-architecture)

OUT="$ROOT/target/debian"
PKG="$OUT/open-notes"
rm -rf "$PKG"
install -Dm755 target/release/open-notes "$PKG/usr/bin/open-notes"
strip "$PKG/usr/bin/open-notes"
install -Dm644 "$HERE/$APP_ID.desktop" "$PKG/usr/share/applications/$APP_ID.desktop"
install -Dm644 "$HERE/$APP_ID.svg" "$PKG/usr/share/icons/hicolor/scalable/apps/$APP_ID.svg"

# Runtime dependencies from the linked libraries (dpkg-shlibdeps wants a debian/control).
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
mkdir "$WORK/debian"
printf 'Source: open-notes\n\nPackage: open-notes\nArchitecture: any\n' > "$WORK/debian/control"
DEPENDS=$(cd "$WORK" && dpkg-shlibdeps --warnings=0 -O "$PKG/usr/bin/open-notes" | sed 's/^shlibs:Depends=//')

mkdir -p "$PKG/DEBIAN"
cat > "$PKG/DEBIAN/control" <<CONTROL
Package: open-notes
Version: $VERSION
Architecture: $ARCH
Maintainer: nicop111 <82090042+nicop111@users.noreply.github.com>
Installed-Size: $(du -sk "$PKG/usr" | cut -f1)
Depends: $DEPENDS
Recommends: gnome-keyring | org.freedesktop.secrets
Section: editors
Priority: optional
Homepage: https://github.com/nicop111/open-notes
Description: Encrypted, offline-first notes (GTK 4 / libadwaita)
 Open Notes keeps notes, folders and attachments encrypted on disk and syncs
 them end to end encrypted with a self-hosted Open Notes server.
CONTROL

dpkg-deb --root-owner-group --build "$PKG" "$OUT/open-notes_${VERSION}_${ARCH}.deb"
