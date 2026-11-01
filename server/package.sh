#!/usr/bin/env bash
# Builds the server image on this machine and packs it with everything a VPS needs, so the
# VPS never compiles anything:
#
#   server/package.sh [platform]        # platform defaults to linux/amd64 (most VPS)
#
# Result: server/dist/open-notes-server-<version>.tar.gz – copy it to the VPS and follow the
# INSTALL.md inside (docker load + docker compose up -d).
set -euo pipefail
cd "$(dirname "$0")/.."

version=$(scripts/version.sh)
platform=${1:-linux/amd64}
name=open-notes-server-$version
out=server/dist/$name

echo "Building open-notes-server:$version for $platform …"
docker build --platform "$platform" -f server/Dockerfile --build-arg OPENNOTES_VERSION="$version" \
    -t "open-notes-server:$version" -t open-notes-server:latest .

rm -rf "$out" "$out.tar.gz"
mkdir -p "$out"
echo "Saving the image …"
docker save "open-notes-server:$version" | gzip > "$out/open-notes-server-image.tar.gz"
cp server/deploy/docker-compose.yml server/deploy/Caddyfile server/deploy/INSTALL.md "$out/"
sed "s/^OPENNOTES_VERSION=.*/OPENNOTES_VERSION=$version/" server/deploy/env.example > "$out/env.example"
tar -C server/dist -czf "$out.tar.gz" "$name"
rm -rf "$out"
echo "Done: $out.tar.gz ($(du -h "$out.tar.gz" | cut -f1))"
