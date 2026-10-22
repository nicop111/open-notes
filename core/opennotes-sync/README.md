# opennotes-sync

The sync protocol ([spec/SYNC.md](../../spec/SYNC.md)) as a library shared by the **server and
every client**, so both sides always agree on messages and encryption. Pure logic, no I/O.

| Module | What it does |
| --- | --- |
| `protocol.rs` | Request and response types of the HTTP API and the WebSocket. |
| `keys.rs` | Recovery passphrase (12 BIP-39 words → Argon2id + HKDF), keyring, wrapped keyring, X25519 device keys and key boxes. |
| `pairing.rs` | One-time codes, QR payload and QR matrix, SPAKE2, sealed pairing request and response. |
| `envelope.rs` | Sealing and opening record envelopes (AES-256-GCM bound to type, id, revision, key version), zstd compression above 1 KB, attachment blobs. |
| `merge.rs` | Three-way merge of note documents (by block) and records (by field). |
| `records.rs`, `names.rs` | Normalizing records from other devices; valid ids, types, usernames. |
| `storage.rs` | The `SyncStorage` trait clients implement, and the sync account. |

```mermaid
flowchart LR
    rec["record JSON"] --> z["zstd (if > 1 KB<br/>and smaller)"]
    z --> aead["AES-256-GCM<br/>key = account key v(n)<br/>aad = type, id, kind, revision, n"]
    aead --> env["envelope<br/>{type, id, revision, keyVersion, ciphertext}"]
    env -->|"to the server"| srv[("server")]
```

The vectors in `spec/test-vectors/sync` come from an independent Python implementation
(`spec/test-vectors/tools/gen_sync_vectors.py`); merge expectations come from this crate.

```bash
cargo test -p opennotes-sync
python3 -I spec/test-vectors/tools/gen_sync_vectors.py   # regenerate the crypto vectors (Python ≥ 3.14)
```
