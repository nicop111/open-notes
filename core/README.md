# Open Notes core (Rust)

The platform independent logic shared by every Open Notes client and the server
(decision [0004](../spec/decisions/0004-shared-rust-core.md)). It implements
[spec/FORMAT.md](../spec/FORMAT.md) and [spec/CRYPTO.md](../spec/CRYPTO.md) and is the reference
implementation for [spec/test-vectors](../spec/test-vectors/).

```mermaid
flowchart TB
    core["opennotes-core"]
    math["opennotes-math"]
    sync["opennotes-sync"]
    client["opennotes-sync-client"]
    store["opennotes-store"]
    ffi["opennotes-ffi → Kotlin / Swift"]
    wasm["opennotes-wasm → JavaScript"]
    server["opennotes-server (server/)"]
    desktop["opennotes-app (desktop/)"]
    sync --> core
    client --> sync
    store --> sync
    ffi --> client
    ffi --> math
    wasm --> core
    desktop --> store
    desktop --> client
    server --> sync
```

## How the core and the server communicate

The server links only `opennotes-sync`; clients run `opennotes-sync-client` on top of it. Both
use the same request types and envelope format, so they can't drift apart. The engine encrypts
before anything leaves the device:

```mermaid
sequenceDiagram
    participant Store as App storage<br/>(opennotes-store / Room)
    participant Eng as opennotes-sync-client
    participant Proto as opennotes-sync
    participant Srv as opennotes-server
    Store->>Eng: dirty record (JSON)
    Eng->>Proto: seal_snapshot(keyring, record)
    Proto-->>Eng: envelope (compressed, AES-256-GCM)
    Eng->>Srv: POST /v1/records [envelope, baseRevision]
    Srv->>Proto: protocol types only – never a key
    Srv-->>Eng: ok / conflict + current envelope
    Eng->>Proto: open_envelope + merge on conflict
    Eng->>Store: write merged record, mark synced
```

Pairing, account creation and key rotation are drawn in
[docs/ARCHITECTURE.md](../docs/ARCHITECTURE.md#how-a-client-talks-to-the-server).

## Crates

Each crate has its own README with its modules.

| Crate | Purpose | Used by |
| --- | --- | --- |
| `opennotes-core` | Note model and JSON codec (forward compatible), derived values (title, preview, search text, tags, mentions, links, checklists), list numbering and collapsed sections, Markdown export, cropped-image geometry (`imaging`: result size, perspective map, RGBA warp), files (`files`: the 100 MiB limit and which files previews show as text, decision 0018), records, smart filters, folder trees, AES-256-GCM (one-shot and streaming), PBKDF2 and the password-wrapped key, backup archives and encrypted backups | everything below; the server directly |
| `opennotes-store` | Encrypted local storage: SQLCipher database keyed with the data key, FTS5 search, encrypted attachment files, folder/trash/tombstone rules, expiring clipboard clips – text or file, a file's bytes stored under the clip id – and the synced settings record (`clips.rs`), backup import/export with merge, `SyncStorage` implementation (account, per-record server revision and base, conditional writes; LAN: a local change counter kept by triggers and per-host state, schema 5) | desktop client (Android later) |
| `opennotes-math` | Inline formulas (`math` spans): LaTeX (KaTeX syntax) laid out by [RaTeX](https://github.com/erweixin/RaTeX) with embedded KaTeX fonts, rendered to a transparent PNG with baseline (decision 0007). Separate crate so `opennotes-core` and the Wasm build stay small | desktop client; Android via `opennotes-ffi` |
| `opennotes-sync` | Sync protocol (spec/SYNC.md, decisions 0008 and 0011): API types, recovery passphrase (BIP-39 words, Argon2id + HKDF), keyring, X25519 device keys and key boxes, pairing (codes, SPAKE2, QR payload and matrix), envelope and blob encryption with key versions, zstd compression of payloads over 1 KB (pure Rust `ruzstd`), three-way merge of documents (by block) and records (by field); LAN sync pieces (`lan`: PSK, daily discovery tag, preamble, roles, peer messages) and local groups (`group`: signed epochs, additions, Ed25519 administrator key from the passphrase; decision 0021). No I/O, Wasm-friendly | server, `opennotes-store`, `opennotes-sync-client` |
| `opennotes-sync-client` | Client sync engine over the `SyncStorage` trait (decision 0009): register (new passphrase), passphrase login, logout, devices, admin device, regenerate; `pairing` (`Host`/`Guest`, blocking and cancellable); `sync_once` (pull + merge, push with compare-and-swap, blobs – only images are downloaded by a pass, other files by `download_blob` on demand and `download_all_blobs` before a backup (decision 0018), key refresh from the device's key box, re-encryption after a rotation; a removed device forgets its sync data), WebSocket listener (ureq/tungstenite, rustls with ring). The engine runs against the server or a LAN host (`Remote`, `Track`, `sync_with_peer`). `lan` (decision 0021): `LanNode` (listener, Noise `XXpsk3` transport via `snow`, host/client roles, `seq` notifications, group state in `hello`), the host's request handlers, LAN pairing over TCP, mDNS discovery (feature `mdns`, `mdns-sd`); `group` (local groups), `server_link` (connect a server to a local group, leave it); `examples/sync_cli` and `examples/lan_cli` are second devices for manual tests | desktop (on `opennotes-store`), Android (on Room via `opennotes-ffi`) |
| `opennotes-ffi` | UniFFI bindings: Kotlin package `com.example.opennotes.ffi`, Swift module `OpenNotesCore`; sync through the `SyncStore` callback interface (`sync.rs`, incl. the LAN methods); LAN sync, local groups and LAN pairing (`lan.rs`: `LanSession`, `LanPairingMember`/`LanPairingNew`, discovery tag helpers for `NsdManager`) | Android (and later Compose Desktop, iOS, macOS) |
| `opennotes-updates` | Update check against the GitHub releases (decision 0023): latest release, newer than the running build, the platform's file, download (`ureq`) | Android (via `opennotes-ffi`), desktop |
| `opennotes-wasm` | wasm-bindgen bindings taking plain JS objects in the FORMAT.md shape | web client |

## Build and test

Run from the repository root (needs Rust ≥ 1.88 via rustup):

```bash
cargo test                                   # unit tests + shared vectors (+ backup files)
cargo clippy --all-targets && cargo fmt --all
UPDATE_VECTORS=1 cargo test --test vectors   # regenerate document/record vector expectations
core/opennotes-wasm/test.sh                  # Wasm build, vectors in Node (needs wasm-bindgen-cli, node)
```

Bindings for other languages:

```bash
cargo build -p opennotes-ffi --features cli
target/debug/uniffi-bindgen generate --library target/debug/libopennotes_ffi.so \
    --language kotlin --language swift --out-dir <dir>
```

Android builds this automatically (`android/core` generates the Kotlin bindings, `android/app`
runs `cargo ndk` for arm64-v8a, armeabi-v7a and x86_64); see `android/CLAUDE.md`.

## Design rules

- Keep `opennotes-core` free of FFI and platform code; bindings convert at the boundary.
- Behaviour that other platforms depend on must be covered by a vector in `spec/test-vectors`.
- Text offsets are UTF-16 code units (`text.rs`); whitespace follows the format's definition,
  not Rust's `char::is_whitespace`.
- Never expose fixed-nonce encryption outside tests.
