# 0004 – One Rust core for all clients, native UIs

- Status: decided
- Date: 2026-10-18

## Context

Clients are planned for Android, Linux, Windows, iOS, macOS and the web, plus a sync server.
The format, encryption and (later) sync logic must behave identically everywhere; bugs there
lose data, and with end-to-end encryption the server cannot repair anything. Kotlin
Multiplatform was considered, but the core would then be used from Kotlin, Swift and
TypeScript, where Kotlin/Native and Kotlin/JS are the weakest targets.

## Decision

- The platform independent logic lives once in Rust: `core/opennotes-core` (format, derived
  values, Markdown export, records, smart filters, folder trees, encryption, backups; later
  sync engine and possibly storage).
- Bindings: `core/opennotes-ffi` (UniFFI → Kotlin for Android/desktop, Swift for iOS/macOS) and
  `core/opennotes-wasm` (wasm-bindgen → web).
- UIs are native per platform: Jetpack Compose (Android, and Compose Desktop for
  Linux/Windows), SwiftUI (iOS/macOS), TypeScript (web). Per-keystroke editing logic stays in
  each platform's editor; the core is called coarsely (load, save, encrypt, export, sync).
- Phase 1 (done): format, crypto and backups in Rust; Android uses them, Room stays.
  Phase 2 (together with sync): storage and the sync engine move into the core.
- The Rust core is the reference implementation that regenerates the shared test vectors.

## Consequences

- Android builds need the Rust toolchain, the Android targets and `cargo-ndk`; the APK grows by
  the native library (~1–2 MB per ABI) and JNA.
- Every binding runs the shared test vectors (Kotlin unit tests, `cargo test`, Node for Wasm).
- The core crate stays free of FFI code so the server can use it directly.
