# 0006 – Desktop client in Rust with GTK 4 / libadwaita; storage in the core

- Status: decided
- Date: 2026-10-18

## Context

The owner uses Linux (GNOME) and wants a desktop client in the GNOME design with three columns
(folders, notes, note), expandable to Windows and macOS later. The Rust core (decision 0004)
existed; local storage was still Android-only (Room).

## Decision

- The desktop client (`desktop/`) is written in Rust with GTK 4 and libadwaita, using the core
  directly (no bindings). Layout: `AdwOverlaySplitView` (folders) around an
  `AdwNavigationSplitView` (notes | note), adaptive on narrow windows.
- A toolkit independent layer (`desktop/opennotes-app`: data key, paths, sessions, backups) sits
  between the core and the GTK frontend so other frontends can reuse it.
- Local storage moves into the core as `core/opennotes-store` (SQLCipher + FTS5 + encrypted
  attachment files), following the Android repository's rules. This is the storage part of core
  phase 2; sync-specific tables follow with the sync design, and Android can migrate to it.
- The device copy of the data key lives in the system keyring via the cross-platform `keyring`
  crate (Secret Service; Keychain and Credential Manager on macOS/Windows later).

## Consequences

- Building needs `libgtk-4-dev` and `libadwaita-1-dev` (≥ 1.6) and Rust ≥ 1.92.
- On Windows/macOS the same client can be built with GTK (GNOME look) or replaced by a native
  frontend on top of `opennotes-app`.
- Until sync exists, desktop and phone exchange notes via backups and `.opennote` files.
