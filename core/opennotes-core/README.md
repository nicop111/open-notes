# opennotes-core

The heart of Open Notes: the note format and everything derived from it, plus local encryption
and backups. It's the reference implementation of [spec/FORMAT.md](../../spec/FORMAT.md) and
[spec/CRYPTO.md](../../spec/CRYPTO.md), checked against [spec/test-vectors](../../spec/test-vectors/).
It has no FFI or platform code; bindings live in `opennotes-ffi` and `opennotes-wasm`.

| Module | What it does |
| --- | --- |
| `model.rs`, `codec.rs` | Note documents (blocks, rich text, spans) and their JSON, forward compatible (unknown fields and blocks survive). |
| `records.rs` | Folders, notes, attachments, smart folders, clips, the settings record. |
| `derived.rs`, `structure.rs`, `text.rs` | Title, preview, search text, tags, mentions, note links, checklist state; list numbering and collapsed sections; UTF-16 offsets. |
| `markdown.rs` | Markdown export. |
| `smart_filter.rs`, `folders.rs` | Smart folder rules; folder trees and ordering. |
| `crypto.rs`, `gcm_stream.rs` | AES-256-GCM (one-shot and streaming for big files), PBKDF2 password wrapping. |
| `backup.rs` | Backup archives (`.zip`), encrypted backups (`.onbackup`), `.opennote` files. |

```bash
cargo test -p opennotes-core            # unit tests, vectors, backup files
UPDATE_VECTORS=1 cargo test --test vectors   # regenerate document/record expectations (review the diff)
```
