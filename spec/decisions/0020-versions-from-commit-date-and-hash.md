# 0020 – Versions from the commit date and hash

- Status: decided (requested by the owner)
- Date: 2026-11-01

## Context

Builds carried the Cargo version `0.1.0` (desktop, server, the sync client's user agent) or
Android's `versionName 0.1.0` with the commit next to it, and file names used
`git describe --tags`. None of these changed between builds, so a version did not say which code
a build came from. The owner asked for one scheme for every build and for GitHub releases.

## Decision

- Every build and release is versioned **`v<commit date>-<commit hash>`**, e.g.
  `v20261101-adecb1a`: the committer date of `HEAD` in UTC as `YYYYMMDD` and the 7-character
  hash. A tree whose tracked files differ from the commit adds **`-dirty`**.
- `scripts/version.sh` is the only definition. Everything reads it:
  - Rust: the `opennotes-version` crate (`opennotes_version::VERSION`) – desktop Settings and
    About, the server's `/v1/info` and `--version`, the sync client's user agent.
  - Android: `versionName` = the version, `versionCode` = the commit time in minutes since 1970
    (`scripts/version.sh code`; grows with every commit, fits an `Int` for millennia).
  - File names name the platform (since decision 0023): `open-notes-<version>-android.apk`,
    `open-notes-<version>-linux-debian-<arch>.deb`, `open-notes-<version>-windows-x64.zip` /
    `-setup.exe`, `open-notes-server-<version>-docker-<arch>.tar.gz` and the server image tag.
  - Debian needs a leading digit, so the package's `Version` field drops the `v`
    (`20261101-adecb1a`).
  - Builds without `.git` (the server's Docker build) get the version through
    `$OPENNOTES_VERSION` (build argument); otherwise they say `unknown`.
- A GitHub release is a tag with the same name on that commit plus the APK, the `.deb` and the
  server package (`just release`, from a clean tree on `master`).
- The Cargo package versions stay `0.1.0`; they are not the app version.

## Consequences

- The version tells exactly which commit a build or bug report is from, and releases sort by
  date. Two commits of the same day are not ordered by the version (the hash is random); the
  Android `versionCode` still orders them, and `just install-deb` allows going back.
- The old tag `v0.1.0` stays; new tags follow this scheme.
