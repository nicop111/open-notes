# Open Notes

An offline-first note app where **everything is encrypted**: notes
are encrypted on the device at all times, and the optional sync is end-to-end encrypted through
a server you host yourself. Android and desktop apps exist today – the desktop app is a GNOME app
that also runs on Windows; iOS, macOS and the web are planned.

- **Rich notes:** titles and headings, checklists, lists, tables, links between notes, inline
  formulas (LaTeX), photos (resizable, cropped as a rectangle or straightened in perspective),
  drawings, scanned documents, tags and smart folders.
- **Always encrypted:** the local database and attachments are encrypted with a key that never
  leaves the device.
- **End-to-end encrypted sync** with your own server: the server stores only ciphertext. New
  devices join with a one-time code (QR code or 8 characters); a 12-word recovery passphrase
  is shown once for emergencies.
- **Clipboard:** text snippets that expire (after a day by default, up to a month), synced
  between your devices.
- **No proprietary platform services**, no tracking, documented open formats.

### Android

A Material You app in all five color themes – Amber, Forest, Ocean (dark), Lavender and Rose:
folders, smart folders and tags; a note with a checklist and a table; formulas written in LaTeX
right in the text; the note list, encrypted on the device; and the clipboard, whose snippets
expire and sync between your devices.

<p align="center">
  <img src="docs/screenshots/android.png" alt="The Android app in all five color themes: folders, a note with a checklist and a table, formulas in dark mode, the note list and the clipboard" width="100%">
</p>

### Linux & Windows

A Linux-native GTK 4 / libadwaita app with folders, notes and the editor side by side: a travel note
with a checklist and a table in the light Amber theme, and a note with formulas in the dark
Lavender theme. The windwos client is portet from the Linux version, a native App is considered.

<p align="center">
  <img src="docs/screenshots/desktop.png" alt="The desktop app for GNOME: a travel note with a checklist and a table in the Amber theme, and a note with formulas in the dark Lavender theme" width="100%">
</p>

## Repository

| Folder | Component | Status |
| --- | --- | --- |
| [`spec/`](spec/) | Note format, encryption, sync protocol, decision records, test vectors – the source of truth | active |
| [`core/`](core/) | Rust core shared by all apps and the server (bindings for Kotlin, Swift and the web) | active |
| [`android/`](android/) | Android app (Kotlin, Jetpack Compose, Material You) | prototype, syncs |
| [`desktop/`](desktop/) | Desktop app for GNOME (Rust, GTK 4, libadwaita) – Linux, and Windows with the same code | first version, syncs |
| [`server/`](server/) | End-to-end encrypted sync server (Rust, Docker + Caddy) | ready for one VPS |
| [`design/`](design/) | The colour palette all apps generate their themes from | active |
| [`docs/`](docs/) | [Architecture overview with diagrams](docs/ARCHITECTURE.md) | – |
| `apple/`, `web/` | iOS/macOS and web clients (Windows: see `desktop/`) | planned |

```mermaid
flowchart LR
    A["Android app"] --> C["Rust core<br/>format · crypto · merge · sync engine"]
    D["Desktop app"] --> C
    W["Web app (planned)"] -.-> C
    C <-->|"HTTPS + WebSocket<br/>ciphertext only"| S["Sync server<br/>(your VPS, Docker)"]
    SPEC[["spec/ + test vectors"]] -.-> C
    SPEC -.-> S
```

More diagrams – crates, keys, and how a sync pass, pairing and key rotation work – are in
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Getting started

- **Use the apps:** build the Android app ([android/README.md](android/README.md)) or the
  desktop app ([desktop/README.md](desktop/README.md)).
- **Host your own sync server:** [server/README.md](server/README.md#self-hosting-with-docker)
  – one Docker image plus Caddy for HTTPS; the image can be built on your computer and copied to
  the VPS, so the VPS never compiles anything.
- **Develop:** the Rust crates form one Cargo workspace at the root:

  ```bash
  cargo test                 # core, server, desktop and all shared test vectors
  cargo clippy --all-targets && cargo fmt --all
  ```

  Each app builds with its own tooling inside its folder; the root [`justfile`](justfile) wraps
  the common commands ([just](https://github.com/casey/just), `just` lists them):

  ```bash
  just test          # Rust, Wasm and Android tests
  just desktop       # run the desktop app          just deb    # Debian package
  just windows       # the desktop app on Windows   just windows-package  # portable .zip
  just android       # emulator + install + launch  just apk    # signed release APK
  just server        # local sync server for testing
  ```

## Specifications

- [spec/FORMAT.md](spec/FORMAT.md) – notes, folders, attachments, smart folders, clips, settings, backups, `.opennote`
- [spec/CRYPTO.md](spec/CRYPTO.md) – encryption at rest, encrypted backups, sync accounts (passphrase, keys, pairing)
- [spec/SYNC.md](spec/SYNC.md) – the end-to-end encrypted sync protocol (protocol 2)
- [spec/decisions/](spec/decisions/) – decisions that affect several components
- [spec/test-vectors/](spec/test-vectors/) – fixtures every component must pass

Contributors and AI assistants: start with [CLAUDE.md](CLAUDE.md) (shared rules) and the
`CLAUDE.md` of the component you work on.

## License

Open Notes is free software: you can redistribute it and/or modify it under the terms of the
[GNU General Public License](LICENSE) as published by the Free Software Foundation, either
version 3 of the License, or (at your option) any later version.

It is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the
implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the
[GNU General Public License](LICENSE) for more details.
