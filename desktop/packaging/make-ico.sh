#!/bin/sh
# Regenerates com.example.OpenNotes.ico (the Windows .exe icon, embedded by opennotes-gtk's
# build.rs) from the app icon com.example.OpenNotes.svg: PNG images of 16–256 px in one .ico.
# Needs rsvg-convert (MSYS2: mingw-w64-ucrt-x86_64-librsvg) and perl.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
SIZES="16 24 32 48 64 128 256"
for s in $SIZES; do
    rsvg-convert -w "$s" -h "$s" "$HERE/com.example.OpenNotes.svg" -o "$WORK/$s.png"
done
# ICONDIR, one ICONDIRENTRY per size, then the PNG data (Vista+ icons may hold PNGs).
perl -e '
    my ($dir, @sizes) = @ARGV;
    my @png = map { local $/; open my $f, "<:raw", "$dir/$_.png" or die; <$f> } @sizes;
    my $offset = 6 + 16 * @sizes;
    my $out = pack("vvv", 0, 1, scalar @sizes);
    for my $i (0 .. $#sizes) {
        my $s = $sizes[$i] >= 256 ? 0 : $sizes[$i];
        $out .= pack("CCCCvvVV", $s, $s, 0, 0, 1, 32, length $png[$i], $offset);
        $offset += length $png[$i];
    }
    binmode STDOUT;
    print $out, @png;
' "$WORK" $SIZES > "$HERE/com.example.OpenNotes.ico"
echo "$HERE/com.example.OpenNotes.ico"
