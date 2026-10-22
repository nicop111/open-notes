# Open Notes core (Rust)

The platform independent logic shared by every Open Notes client and the server
(decision [0004](../spec/decisions/0004-shared-rust-core.md)). It implements
[spec/FORMAT.md](../spec/FORMAT.md) and [spec/CRYPTO.md](../spec/CRYPTO.md) and is the reference
implementation for [spec/test-vectors](../spec/test-vectors/).

| Crate | Purpose | Used by |
| --- | --- | --- |
| `opennotes-core` | Note model and JSON codec (forward compatible), derived values (title, preview, search text, tags, mentions, links, checklists), list numbering and collapsed sections, Markdown export, records, smart filters, folder trees, AES-256-GCM (one-shot and streaming), PBKDF2 and the password-wrapped key, backup archives and encrypted backups | everything below; the server directly |
| `opennotes-store` | Encrypted local storage: SQLCipher database keyed with the data key, FTS5 search, encrypted attachment files, folder/trash/tombstone rules, expiring clipboard clips and the synced settings record (`clips.rs`), backup import/export with merge, `SyncStorage` implementation (account, per-record server revision and base, conditional writes) | desktop client (Android later) |
| `opennotes-math` | Inline formulas (`math` spans): LaTeX (KaTeX syntax) laid out by [RaTeX](https://github.com/erweixin/RaTeX) with embedded KaTeX fonts, rendered to a transparent PNG with baseline (decision 0007). Separate crate so `opennotes-core` and the Wasm build stay small | desktop client; Android via `opennotes-ffi` |
| `opennotes-sync` | Sync protocol (spec/SYNC.md, decisions 0008 and 0011): API types, recovery passphrase (BIP-39 words, Argon2id + HKDF), keyring, X25519 device keys and key boxes, pairing (codes, SPAKE2, QR payload and matrix), envelope and blob encryption with key versions, zstd compression of payloads over 1 KB (pure Rust `ruzstd`), three-way merge of documents (by block) and records (by field). No I/O, Wasm-friendly | server, `opennotes-store`, `opennotes-sync-client` |
| `opennotes-sync-client` | Client sync engine over the `SyncStorage` trait (decision 0009): register (new passphrase), passphrase login, logout, devices, admin device, regenerate; `pairing` (`Host`/`Guest`, blocking and cancellable); `sync_once` (pull + merge, push with compare-and-swap, blobs, key refresh from the device's key box, re-encryption after a rotation; a removed device forgets its sync data), WebSocket listener (ureq/tungstenite, rustls with ring); `examples/sync_cli` is a second device for manual tests | desktop (on `opennotes-store`), Android (on Room via `opennotes-ffi`) |
| `opennotes-ffi` | UniFFI bindings: Kotlin package `com.example.opennotes.ffi`, Swift module `OpenNotesCore`; sync through the `SyncStore` callback interface (`sync.rs`) | Android (and later Compose Desktop, iOS, macOS) |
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
