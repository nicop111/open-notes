# opennotes-store

Encrypted local storage for Open Notes clients written in Rust (today the desktop app): one
SQLCipher database keyed with the device's data key, plus encrypted attachment files. It applies
the format's rules (folders, trash with 30 days, tombstones, revisions) and implements the sync
engine's `SyncStorage` trait, so `opennotes-sync-client` can sync it.

| Module | What it does |
| --- | --- |
| `lib.rs`, `schema.sql` | `Store`: notes, folders, smart folders, attachments, FTS5 full-text search, backups (import merges), migrations. |
| `clips.rs` | Expiring clipboard clips (text, or a file whose bytes are stored under the clip id; deleting or expiring a clip removes them) and the synced settings record. |
| `sync.rs` | `SyncStorage`: the sync account (its secrets are opaque bytes), per-record server revision and merge base, conditional writes, unreadable envelopes. |

Android stores the same data in Room and implements the same trait through `opennotes-ffi`
(decision [0009](../../spec/decisions/0009-shared-sync-engine.md)).

```bash
cargo test -p opennotes-store
```
