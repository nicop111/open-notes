#!/usr/bin/env bash
# Builds the server image on this machine and packs it with everything a VPS needs, so the
# VPS never compiles anything:
#
#   server/package.sh [platform]        # platform defaults to linux/amd64 (most VPS)
#
# Result: server/dist/open-notes-server-<version>-docker-<arch>.tar.gz (e.g. -docker-amd64; the
# folder inside is open-notes-server-<version>) – copy it to the VPS and follow the
# INSTALL.md inside (docker load + docker compose up -d).
set -euo pipefail
cd "$(dirname "$0")/.."

version=$(scripts/version.sh)
platform=${1:-linux/amd64}
name=open-notes-server-$version
out=server/dist/$name
# The archive names its platform (decision 0023): linux/amd64 → docker-amd64.
arch=${platform#linux/}
archive=server/dist/$name-docker-${arch//\//-}.tar.gz

echo "Building open-notes-server:$version for $platform …"
docker build --platform "$platform" -f server/Dockerfile --build-arg OPENNOTES_VERSION="$version" \
    -t "open-notes-server:$version" -t open-notes-server:latest .

rm -rf "$out" "$archive"
mkdir -p "$out"
echo "Saving the image …"
docker save "open-notes-server:$version" | gzip > "$out/open-notes-server-image.tar.gz"
cp server/deploy/docker-compose.yml server/deploy/Caddyfile server/deploy/INSTALL.md "$out/"
sed "s/^OPENNOTES_VERSION=.*/OPENNOTES_VERSION=$version/" server/deploy/env.example > "$out/env.example"
tar -C server/dist -czf "$archive" "$name"
rm -rf "$out"
echo "Done: $archive ($(du -h "$archive" | cut -f1))"
