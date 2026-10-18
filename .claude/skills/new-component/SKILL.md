---
name: new-component
description: Bootstrap a new Open Notes component (sync server, Linux, iOS/macOS, Windows or web client) in this monorepo. Use when starting work on a component folder that does not exist yet.
---

# Starting a new component

1. **Use the Rust core** (decision 0004): Rust frontends use the crates directly (see
   `desktop/`: `opennotes-store` for storage, an app layer like `opennotes-app`); Kotlin clients
   use the UniFFI Kotlin bindings like `android/core`; Apple clients the Swift bindings
   (`OpenNotesCore`, built as an XCFramework – needs a Mac); the web client `core/opennotes-wasm`.
   Confirm the UI toolkit with the owner. For `server/` (Rust, decision 0005) the sync design must
   be decided first (see `spec/SYNC.md`) – don't build a server unasked.
2. Create the top-level folder from the table in the root `CLAUDE.md` (`server/`, `linux/`,
   `apple/`, `windows/`, `web/`) with its native build inside it. No root build.
3. **First milestone: pass the test vectors through the bindings.** Wire up the core, then a test
   that loads every file in `spec/test-vectors/document/` and `spec/test-vectors/crypto/` (format:
   `spec/test-vectors/README.md`). Reference the folder by a path relative to the repo root; don't
   copy the vectors. Missing core functionality goes into the core, not the client.
4. Respect the cross-component rules in the root `CLAUDE.md` (forward compatibility, UUIDs,
   tombstones, always-on encryption with a platform key store, no proprietary platform services).
5. Add `<component>/CLAUDE.md` (layout, build/test commands, platform-specific decisions),
   modelled on `android/CLAUDE.md`, and a `README.md`.
6. Update the component table in the root `CLAUDE.md` and `README.md`, add the component's
   checker to the table in `spec/test-vectors/README.md`, and commit.
