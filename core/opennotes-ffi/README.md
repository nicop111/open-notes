# opennotes-ffi

[UniFFI](https://mozilla.github.io/uniffi-rs/) bindings of the Rust core for Kotlin (Android) and
Swift (iOS, macOS later): Kotlin package `com.example.opennotes.ffi`, Swift module
`OpenNotesCore`. Types are converted at this boundary so the core stays free of FFI code.

| Module | What it exposes |
| --- | --- |
| `document.rs`, `records.rs` | Note documents and records, derived values, Markdown, smart filters, folder trees. |
| `crypto.rs`, `backup.rs` | AES-GCM, password wrapping, backup and `.opennote` files (streamed through callbacks). |
| `clips.rs` | Clips (text or file, `ClipFile`) and the synced settings record. |
| `files.rs` | File size limit and text previews (decision 0018). |
| `math.rs` | Formula rendering (from `opennotes-math`). |
| `sync.rs` | Sync: the `SyncStore` callback interface the app implements on its database, register/login/logout, devices and admin role, regenerate, pairing objects `PairingHost`/`PairingGuest`, QR codes, the WebSocket listener. |

```bash
cargo build -p opennotes-ffi --features cli
target/debug/uniffi-bindgen generate --library target/debug/libopennotes_ffi.so \
    --language kotlin --language swift --out-dir <dir>
cargo test -p opennotes-ffi             # includes the SyncStore adapter against a live server
```

Android generates the Kotlin bindings and cross-compiles the library itself (see
[android/README.md](../../android/README.md)).
