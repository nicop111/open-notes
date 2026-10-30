# opennotes-sync-client

The sync engine every Open Notes client runs ([spec/SYNC.md](../../spec/SYNC.md), "Client sync
engine"). It works on any storage that implements `opennotes_sync::storage::SyncStorage`:
`opennotes-store` on the desktop, Room on Android through `opennotes-ffi`. All calls block; apps
run them on a worker thread.

| Module | What it does |
| --- | --- |
| `account.rs` | Register (returns the new passphrase), passphrase login, logout, devices, admin device, regenerating passphrase and key. |
| `pairing.rs` | Adding a device with a one-time code: `Host` (signed-in side) and `Guest` (new side), cancellable. |
| `engine.rs` | `sync_once`: pull and merge, push with compare-and-swap (blobs first – attachments and file clips), download the blobs of images (other files: `download_blob` on demand, `download_all_blobs` before a backup; decision 0018), refresh keys, re-encrypt after a rotation; a removed device forgets its sync data. |
| `http.rs` | The HTTPS API (ureq, rustls). |
| `events.rs` | The `/v1/events` WebSocket with reconnects. |

```mermaid
sequenceDiagram
    participant App
    participant E as engine::sync_once
    participant S as SyncStorage (app's DB)
    participant Srv as Server
    App->>E: sync
    E->>Srv: pull since last seq
    E->>S: write / merge remote versions
    E->>S: dirty records?
    E->>Srv: push (compare-and-swap)
    E->>Srv: blobs up / down
    E-->>App: report (what changed)
```

`examples/sync_cli.rs` is a tiny second device for manual tests (register, login, pairing,
regenerate, add notes, list); see its header.

```bash
cargo test -p opennotes-sync-client     # two or three devices against a real in-process server
```
