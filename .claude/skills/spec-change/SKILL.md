---
name: spec-change
description: Change anything shared between Open Notes components – the note/record JSON format, backups, .opennote files, encryption or the sync protocol. Use whenever a change would alter what one component writes and another reads, or when a component's behaviour disagrees with spec/.
---

# Changing a shared spec

The spec in `spec/` is the source of truth; code follows it. Work through these steps in order
and keep the change in as few commits as possible (spec + vectors + code together).

1. **Classify the change.**
   - Additive and forward compatible (new optional field, new block/span type that old clients
     can ignore or preserve) → same format version.
   - Anything an older client would misread or destroy → needs a version bump and a decision
     record. Stop and ask the owner before doing this.
   - Sync/E2EE design → owner decides. Write it as a proposal in `spec/SYNC.md` or a `proposed`
     decision record, don't implement unasked.
2. **Edit the spec text** (`spec/FORMAT.md`, `spec/CRYPTO.md`, `spec/SYNC.md`). State the rule
   precisely: field names, types, defaults, what readers do with unknown values.
3. **Add or update test vectors** in `spec/test-vectors/` so the new rule is executable:
   - Document format / records: add/edit the `input` of a file in `document/` or `records/`, then
     regenerate expectations from the Rust reference with `UPDATE_VECTORS=1 cargo test --test
     vectors` (repo root). Read the resulting diff line by line – every changed expectation must
     follow from the spec text.
   - Crypto: extend `tools/gen_crypto_vectors.py` (independent implementation) and run
     `python3 -I spec/test-vectors/tools/gen_crypto_vectors.py`.
   - New kind of vector: document it in `spec/test-vectors/README.md`.
4. **Implement it in the Rust core** (`core/opennotes-core`), expose it in the bindings if clients
   need it (`core/opennotes-ffi`, `core/opennotes-wasm`), then adapt every client that exists
   (see the table in the root `CLAUDE.md`), e.g. `android/core/.../Ffi.kt` for new fields. Each
   must pass the vectors in its own tests.
   For components that don't exist yet, nothing to do – they start from the vectors.
5. **Record the decision** in `spec/decisions/NNNN-title.md` if it affects more than one
   component or changes compatibility.
6. **Run all test suites**: `cargo test` and `core/opennotes-wasm/test.sh` in the root, Android
   `cd android && ./gradlew :core:test :app:testDebugUnitTest --max-workers=2`.
7. **Commit** with a `spec:` subject (or the component prefix if the code change dominates) and
   update the root/component `CLAUDE.md` if the state or roadmap changed.
