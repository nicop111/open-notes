#!/bin/sh
# Builds the desktop client as a Debian package: target/debian/open-notes-<version>-linux-debian-<arch>.deb
# (version from scripts/version.sh, e.g. v20261101-adecb1a)
# Usage: desktop/packaging/build-deb.sh   (from anywhere; needs cargo, dpkg-deb, dpkg-shlibdeps)
set -eu

HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
APP_ID=com.example.OpenNotes
PATH="$HOME/.cargo/bin:$PATH"

cd "$ROOT"
cargo build --release --locked -p opennotes-gtk -p opennotes-cli
VERSION=$("$ROOT/scripts/version.sh")
# Debian versions start with a digit: 20261101-adecb1a.
DEB_VERSION=${VERSION#v}
ARCH=$(dpkg --print-architecture)

OUT="$ROOT/target/debian"
PKG="$OUT/open-notes"
rm -rf "$PKG"
install -Dm755 target/release/open-notes "$PKG/usr/bin/open-notes"
strip "$PKG/usr/bin/open-notes"
# The command line client for scripts and AI agents (`opennotes mcp`, decision 0022).
install -Dm755 target/release/opennotes "$PKG/usr/bin/opennotes"
strip "$PKG/usr/bin/opennotes"
install -Dm644 "$HERE/$APP_ID.desktop" "$PKG/usr/share/applications/$APP_ID.desktop"
install -Dm644 "$HERE/$APP_ID.svg" "$PKG/usr/share/icons/hicolor/scalable/apps/$APP_ID.svg"
# Firewall profiles for LAN sync (spec/SYNC.md, "Connection"): `sudo ufw allow "Open Notes"`,
# `sudo firewall-cmd --permanent --add-service=open-notes`. Nothing is opened automatically.
install -Dm644 "$HERE/open-notes.ufw" "$PKG/etc/ufw/applications.d/open-notes"
install -Dm644 "$HERE/open-notes.firewalld.xml" "$PKG/usr/lib/firewalld/services/open-notes.xml"

# Runtime dependencies from the linked libraries (dpkg-shlibdeps wants a debian/control).
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
mkdir "$WORK/debian"
printf 'Source: open-notes\n\nPackage: open-notes\nArchitecture: any\n' > "$WORK/debian/control"
DEPENDS=$(cd "$WORK" && dpkg-shlibdeps --warnings=0 -O "$PKG/usr/bin/open-notes" "$PKG/usr/bin/opennotes" | sed 's/^shlibs:Depends=//')

mkdir -p "$PKG/DEBIAN"
cat > "$PKG/DEBIAN/control" <<CONTROL
Package: open-notes
Version: $DEB_VERSION
Architecture: $ARCH
Maintainer: nicop111 <82090042+nicop111@users.noreply.github.com>
Installed-Size: $(du -sk "$PKG/usr" | cut -f1)
Depends: $DEPENDS, adwaita-icon-theme
Recommends: gnome-keyring | org.freedesktop.secrets
Section: editors
Priority: optional
Homepage: https://github.com/nicop111/open-notes
Description: Encrypted, offline-first notes (GTK 4 / libadwaita)
 Open Notes keeps notes, folders and attachments encrypted on disk and syncs
 them end to end encrypted with a self-hosted Open Notes server.
CONTROL

echo /etc/ufw/applications.d/open-notes > "$PKG/DEBIAN/conffiles"

dpkg-deb --root-owner-group --build "$PKG" "$OUT/open-notes-${VERSION}-linux-debian-${ARCH}.deb"
