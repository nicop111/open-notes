# Test vectors

Fixtures that **every** Open Notes component (clients and server) must pass in its own test suite.
They make the specs in this folder executable: if a client drifts from the format, its tests fail.

| Folder | Spec | Checked by (Android) |
| --- | --- | --- |
| `document/` | [FORMAT.md](../FORMAT.md) – note documents, derived values, Markdown export | `android/core/.../DocumentVectorsTest.kt` |
| `records/` | [FORMAT.md](../FORMAT.md#records) – folder, note, attachment, smart folder and manifest JSON | `android/core/.../RecordVectorsTest.kt` |
| `crypto/` | [CRYPTO.md](../CRYPTO.md) – AES-256-GCM blobs, password-wrapped data key | `android/app/.../CryptoVectorsTest.kt` |

The Rust core (`core/opennotes-core/tests/vectors.rs`) runs all of them.

## `document/*.json`

```json
{ "description": "…", "input": NoteDocument, "expected": { … } }
```

Decode `input`, then compare each key present in `expected`:

| Key | Meaning |
| --- | --- |
| `encoded` | The document re-encoded after decoding, compared as JSON values (key order does not matter). Writers emit every v1 field, including defaults. Unknown blocks must come back unchanged. |
| `title`, `plainText`, `preview` | Derived text (FORMAT.md: title = first non-blank line; table rows joined by spaces). |
| `tags`, `mentions` | Sorted. Tags lower-cased without `#`. |
| `checklist` | `{done, total}` over checklist paragraphs. |
| `numbering` | Number per block for `numbered` paragraphs, `null` otherwise. |
| `hidden` | Per block: hidden by a collapsed heading above it. |
| `markdown` | Markdown export. Clients without Markdown export may skip it. |

A client may skip keys for features it doesn't have yet, but never `encoded`.

**Changing vectors:** add or edit the `input`, then regenerate the expected values from the
reference implementation with `cd android && ./gradlew :core:test -PupdateVectors` and **review
the diff** – a changed expectation is a format change and must match the spec text.

## `records/*.json`

```json
{ "description": "…", "type": "folder|note|attachment|smartFolder|manifest", "cases": [ { "input": {…}, "expected": { "encoded": {…} } } ] }
```

Decode `input` as the given record type and re-encode it; the result must equal `encoded` (as
JSON values). Optional fields that are `null` are omitted, defaults are written. Expected values
are regenerated together with the document vectors (`-PupdateVectors`).

## `crypto/*.json`

Generated with fixed keys/nonces by `tools/gen_crypto_vectors.py` (Python `cryptography`, an
implementation independent of all clients): `python3 -I spec/test-vectors/tools/gen_crypto_vectors.py`.
All binary values are hex, except inside the `key` object, which is Base64 exactly as it appears
in key files and backups.
