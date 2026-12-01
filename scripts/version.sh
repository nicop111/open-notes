#!/bin/sh
# The version of every Open Notes build and release (decision 0020):
#
#   v<commit date, UTC, YYYYMMDD>-<commit hash, 7 characters>[-dirty]   e.g. v20261101-adecb1a
#
# "-dirty": tracked files differ from the commit. `scripts/version.sh code` prints the Android
# versionCode instead (minutes since 1970 at the commit, so it grows with every commit).
# $OPENNOTES_VERSION overrides the version (builds without .git, like the server's Docker image),
# $OPENNOTES_VERSION_CODE the versionCode (e.g. to test the update check with an "old" build).
set -eu
cd "$(dirname "$0")/.."

if [ "${1:-}" = code ]; then
    if [ -n "${OPENNOTES_VERSION_CODE:-}" ]; then
        echo "$OPENNOTES_VERSION_CODE"
        exit
    fi
    seconds=$(git show -s --format=%ct HEAD 2>/dev/null || echo 0)
    echo $((seconds / 60))
    exit
fi
if [ -n "${OPENNOTES_VERSION:-}" ]; then
    echo "$OPENNOTES_VERSION"
    exit
fi
if ! git rev-parse --verify -q HEAD >/dev/null 2>&1; then
    echo unknown
    exit
fi
date=$(TZ=UTC0 git show -s --format=%cd --date=format-local:%Y%m%d HEAD)
hash=$(git rev-parse --short=7 HEAD)
dirty=$(git status --porcelain --untracked-files=no | head -c 1)
echo "v$date-$hash${dirty:+-dirty}"
