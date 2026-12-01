# 0023 – Updates from the GitHub releases

- Status: decided (by the owner, 2026-12-01: "Android: Obtainium and inside-app update, check
  once a day or not, auto update or just notify; desktop: check or not, for now just give the
  user the link; release files name the platform; an update icon next to the sync icon")
- Date: 2026-12-01

## Context

Releases (decision 0020) are published as GitHub releases with the APK, the Debian package, the
server package and – from the Windows workflow – the Windows installer and zip. Nothing told a
user that a new version exists, and the file names didn't say which file is for which device.

## Decision

1. **Release files name the platform**: `open-notes-<version>-android.apk`,
   `open-notes-<version>-linux-debian-<arch>.deb`, `open-notes-<version>-windows-x64-setup.exe`
   (the only Windows file on the release); the server package is
   `open-notes-server-<version>-docker-<arch>.tar.gz` (Docker on `linux/<arch>`, usually amd64).
2. **One check for every client, in the core** (`core/opennotes-updates`): fetch
   `GET api.github.com/repos/nicop111/open-notes/releases/latest` (drafts and pre-releases are
   left out by GitHub), decide whether it is newer and pick the platform's file:
   - newer = a later date in the tag; on the same day, published after the running build's
     commit (Android's versionCode, the desktop's `opennotes_version::COMMIT_MINUTES`);
   - builds that are no release (`-dirty`, `unknown`) are never offered an update;
   - the file: `-<platform>` in the name (the Windows installer before the zip), for older
     releases the only file with the platform's extension.
   Nothing about the user is sent – a generic user agent, no identifiers; GitHub sees the IP
   address, which is why the check can be switched off.
3. **At most once a day**, on by default (Settings → Updates → "Check for updates"): at app start
   and later (Android: a daily WorkManager job; desktop: hourly test whether a day passed). A found
   update is remembered until the running version changes, by any route.
4. **An update icon next to the sync icon** while an update is known (Android: folders, notes
   list, clipboard, note; desktop: note and clipboard headers).
5. **Android installs it itself**: the icon opens Settings → Updates with an "Update" button;
   the APK is downloaded through the core and installed with a `PackageInstaller` session
   (`REQUEST_INSTALL_PACKAGES`). Android checks the signature and the app refuses an APK of
   another package or with a lower versionCode. "Install updates automatically" (off by default)
   installs right away; the first update always needs the user's confirmation (and once the
   "install unknown apps" permission), after that Android lets the app update itself silently.
   **Obtainium** works on the same releases; Settings links to it (`obtainium://add/…`).
6. **The desktop links to the release page** for now (Linux needs root to install a `.deb`;
   Windows installers would need signing to avoid SmartScreen warnings); the icon's popover and
   Settings → Updates have "Open Release Page".

## Consequences

- The APK must always be signed with the same key: with another key, updates fail and the user
  can only uninstall, which loses the data (excluded from Android backups). The release key
  (roadmap item 7) has to be created and backed up before users rely on updates; the package
  name must not change after that either.
- Later options, not built: an APT repository or Flatpak (Flathub) for Linux updates through the
  system, a self-updating Windows installer (e.g. Velopack), Sparkle on macOS, the server image on
  GHCR. F-Droid's main repository would want the in-app updater behind a build flag.
