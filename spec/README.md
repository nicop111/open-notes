# Specifications

The source of truth for everything more than one component reads or writes. Code follows the
spec, never the other way round: a change starts here, together with its test vectors (see the
`spec-change` skill in `.claude/skills/`).

| Document | Covers |
| --- | --- |
| [FORMAT.md](FORMAT.md) | Records (notes, folders, attachments, smart folders, clips, the settings record), the note document (blocks, rich text, spans), backups, `.opennote` files, forward compatibility. |
| [CRYPTO.md](CRYPTO.md) | Encryption at rest (data key, database, attachments), encrypted backups, sync accounts: recovery passphrase, keyring, device keys and key boxes, pairing. |
| [SYNC.md](SYNC.md) | The end-to-end encrypted sync protocol (protocol 2): accounts and admin device, envelopes, compression, HTTP API, pairing, key rotation, conflict handling, deployment, open questions. |
| [bip39-english.txt](bip39-english.txt) | The word list of the recovery passphrase (the official BIP-39 English list). |
| [decisions/](decisions/) | Why things are the way they are – one record per decision. |
| [test-vectors/](test-vectors/) | Executable fixtures; every component runs them in its own test suite. |

```mermaid
flowchart LR
    spec["spec text<br/>FORMAT · CRYPTO · SYNC"] --> vec["test vectors"]
    py["independent Python generator<br/>(crypto, envelopes, accounts)"] --> vec
    ref["Rust core<br/>(reference for format and merge)"] --> vec
    vec --> core["Rust core tests"]
    vec --> kt["Android (Kotlin) tests"]
    vec --> js["Wasm / Node tests"]
```

## Decisions

| # | Decision |
| --- | --- |
| [0001](decisions/0001-monorepo-with-shared-spec.md) | One repository with a shared spec |
| [0002](decisions/0002-always-on-local-encryption.md) | Local data is always encrypted |
| [0003](decisions/0003-no-proprietary-platform-services.md) | No proprietary platform services (no Google Play services) |
| [0004](decisions/0004-shared-rust-core.md) | A shared Rust core for all clients |
| [0005](decisions/0005-self-hostable-rust-server.md) | A self-hostable sync server in Rust |
| [0006](decisions/0006-gnome-desktop-client.md) | The desktop client in GTK 4 / libadwaita |
| [0007](decisions/0007-inline-formulas-latex-ratex.md) | Inline formulas: LaTeX rendered with RaTeX |
| [0008](decisions/0008-sync-v1.md) | Sync v1: envelopes, compare-and-swap, block merging |
| [0009](decisions/0009-shared-sync-engine.md) | One sync engine in Rust for all clients |
| [0010](decisions/0010-clipboard-and-synced-settings.md) | Expiring clipboard clips and a synced settings record |
| [0011](decisions/0011-passphrase-device-pairing-admin-device.md) | Recovery passphrase, pairing with one-time codes, admin device, key rotation |

## Rules for every format

- Unknown fields are ignored but kept; unknown block types are preserved; unknown enum values fall
  back to a safe default. A field is never reused for something else.
- Ids are client-generated UUIDs; deletions are tombstones (`deletedAt`); every record has a
  `revision`.
- Anything that changes how older clients read data needs a decision record.
