# Open Notes

An offline-first, always-encrypted note app modelled on Apple Notes. End-to-end encrypted sync
and clients for every major platform are planned.

| Folder | Component | Status |
| --- | --- | --- |
| [`spec/`](spec/) | Note format, encryption, sync draft, decision records, test vectors | active |
| [`core/`](core/) | Rust core shared by all clients (bindings for Kotlin, Swift and the web) | active |
| [`android/`](android/) | Android app (Kotlin, Jetpack Compose, Material You) | prototype v0.1 |
| [`desktop/`](desktop/) | Desktop app for GNOME (GTK 4, libadwaita), Linux first | first version, syncs |
| [`server/`](server/) | End-to-end encrypted sync server (Rust, Docker + Caddy on one VPS) | v1 |
| `apple/` | iOS and macOS clients | planned |
| `web/` | Web interface | planned |

## Specifications

- [spec/FORMAT.md](spec/FORMAT.md) – notes, folders, attachments, smart folders, backups, `.opennote`
- [spec/CRYPTO.md](spec/CRYPTO.md) – encryption at rest, encrypted backups, sync accounts (passphrase, keys, pairing)
- [spec/SYNC.md](spec/SYNC.md) – end-to-end encrypted sync protocol (v1)
- [spec/decisions/](spec/decisions/) – decisions that affect several components
- [spec/test-vectors/](spec/test-vectors/) – fixtures every component must pass

Each client is built with its own native tooling inside its folder; the Rust crates form a Cargo
workspace at the root (`cargo test`). See each folder's README.
