---
name: new-component
description: Bootstrap a new Open Notes component (sync server, Linux, iOS/macOS, Windows or web client) in this monorepo. Use when starting work on a component folder that does not exist yet.
---

# Starting a new component

1. **Confirm the tech choice with the owner** (language, UI toolkit, whether to reuse the Kotlin
   `core` via Kotlin Multiplatform or reimplement natively). For `server/`, the sync design must
   be decided first (see `spec/SYNC.md`) – don't build a server unasked.
2. Create the top-level folder from the table in the root `CLAUDE.md` (`server/`, `linux/`,
   `apple/`, `windows/`, `web/`) with its native build inside it. No root build.
3. **First milestone: pass the test vectors.** Implement the note model and codec (or wire up the
   shared core), then a test that loads every file in `spec/test-vectors/document/` and
   `spec/test-vectors/crypto/` (format: `spec/test-vectors/README.md`). Reference the folder by a
   path relative to the repo root; don't copy the vectors.
4. Respect the cross-component rules in the root `CLAUDE.md` (forward compatibility, UUIDs,
   tombstones, always-on encryption with a platform key store, no proprietary platform services).
5. Add `<component>/CLAUDE.md` (layout, build/test commands, platform-specific decisions),
   modelled on `android/CLAUDE.md`, and a `README.md`.
6. Update the component table in the root `CLAUDE.md` and `README.md`, add the component's
   checker to the table in `spec/test-vectors/README.md`, and commit.
