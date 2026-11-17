#!/bin/sh
# Builds the desktop client for Windows as a portable folder and zip:
#   target/windows/open-notes-<version>-windows-x64.zip   (version from scripts/version.sh)
# The folder holds bin/open-notes.exe with the GTK 4 / libadwaita DLLs it needs from MSYS2,
# the image loaders, compiled GSettings schemas and the icon themes – nothing to install.
# Usage (Git Bash or MSYS2): desktop/packaging/build-windows.sh
set -eu

HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
APP_ID=com.example.OpenNotes
. "$HERE/windows-env.sh"

cd "$ROOT"
cargo build --release --locked -p opennotes-gtk -p opennotes-cli
VERSION=$("$ROOT/scripts/version.sh")
NAME="open-notes-$VERSION-windows-x64"
OUT="$ROOT/target/windows"
PKG="$OUT/$NAME"
rm -rf "$PKG" "$OUT/$NAME.zip"
mkdir -p "$PKG/bin" "$PKG/lib" "$PKG/share/glib-2.0/schemas" "$PKG/share/icons/hicolor/scalable/apps"

cp target/release/open-notes.exe target/release/opennotes.exe "$PKG/bin/"
cp -r "$UCRT64/lib/gdk-pixbuf-2.0" "$PKG/lib/"
rm -f "$PKG"/lib/gdk-pixbuf-2.0/2.10.0/loaders/*.a

# Every DLL the programs and image loaders load from MSYS2 (ldd lists them as /ucrt64/bin/…).
dlls() {
    "$MSYS2_ROOT/usr/bin/ldd" "$@" | sed -n 's|.*=> \(/ucrt64/bin/[^ ]*\.dll\).*|\1|p'
}
for dll in $(dlls "$PKG"/bin/*.exe "$PKG"/lib/gdk-pixbuf-2.0/2.10.0/loaders/*.dll | sort -u); do
    cp "$MSYS2_ROOT$dll" "$PKG/bin/"
done
# The loaders' cache, with paths relative to the folder (GTK resolves them from bin/).
sed 's|^".*/lib/gdk-pixbuf-2.0|"../lib/gdk-pixbuf-2.0|' \
    "$UCRT64/lib/gdk-pixbuf-2.0/2.10.0/loaders.cache" > "$PKG/lib/gdk-pixbuf-2.0/2.10.0/loaders.cache"

cp "$UCRT64"/share/glib-2.0/schemas/*.xml "$PKG/share/glib-2.0/schemas/" 2>/dev/null || true
glib-compile-schemas "$PKG/share/glib-2.0/schemas"
cp -r "$UCRT64/share/icons/Adwaita" "$PKG/share/icons/"
cp "$UCRT64/share/icons/hicolor/index.theme" "$PKG/share/icons/hicolor/"
cp "$HERE/$APP_ID.svg" "$PKG/share/icons/hicolor/scalable/apps/"
gtk4-update-icon-cache -q -t -f "$PKG/share/icons/hicolor" 2>/dev/null || true

cat > "$PKG/README.txt" <<README
Open Notes $VERSION for Windows

Start bin\\open-notes.exe. The notes live in %APPDATA%\\example\\OpenNotes\\data, encrypted with
a key kept in the Windows Credential Manager ("Open Notes / data-key").
bin\\opennotes.exe is the command line client (opennotes --help).
README

(cd "$OUT" && powershell.exe -NoProfile -Command "Compress-Archive -Path '$NAME' -DestinationPath '$NAME.zip' -Force")
echo "target/windows/$NAME.zip"

# The installer (per user, Start menu entry, uninstaller): open-notes-<version>-windows-x64-setup.exe
makensis -V2 -DVERSION="$VERSION" -DSOURCE="$(cygpath -w "$PKG")" \
    -DICON="$(cygpath -w "$HERE/$APP_ID.ico")" \
    -DOUTFILE="$(cygpath -w "$OUT/$NAME-setup.exe")" "$(cygpath -w "$HERE/open-notes.nsi")"
echo "target/windows/$NAME-setup.exe"
