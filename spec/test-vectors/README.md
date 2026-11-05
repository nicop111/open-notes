# Test vectors

Fixtures that **every** Open Notes component (clients and server) must pass in its own test suite.
They make the specs in this folder executable: if a client drifts from the format, its tests fail.

| Folder | Spec | Checked by (Android) |
| --- | --- | --- |
| `document/` | [FORMAT.md](../FORMAT.md) – note documents, derived values, Markdown export |
| `records/` | [FORMAT.md](../FORMAT.md#records) – folder, note, attachment, smart folder, clip, settings and manifest JSON |
| `crypto/` | [CRYPTO.md](../CRYPTO.md) – AES-256-GCM blobs, password-wrapped data key |
| `editing/` | [FORMAT.md](../FORMAT.md#text--a-paragraph) – moving list items up and down |
| `display/` | [FORMAT.md](../FORMAT.md#richtext) – code lines and formula lines |
| `links/` | [FORMAT.md](../FORMAT.md#links-in-text) – detected links in text, "Cleanup links" |
| `imaging/` | [FORMAT.md](../FORMAT.md#attachment) – cropping images: result size, perspective mapping, pixels |
| `files/` | [FORMAT.md](../FORMAT.md#files) – size limit, which files previews show as text |
| `sync/` | [SYNC.md](../SYNC.md), [CRYPTO.md](../CRYPTO.md#accounts-protocol-2) – passphrase, keyring, key boxes, pairing, envelopes and blobs, three-way merge |

Who runs them:

| Runner | Vectors |
| --- | --- |
| Rust core, `core/opennotes-core/tests/vectors.rs` (**reference**, `cargo test`) | all |
| Rust sync crate, `core/opennotes-sync/tests/vectors.rs` (**reference**, `cargo test`) | sync |
| Web bindings, `core/opennotes-wasm/tests/vectors.mjs` (`core/opennotes-wasm/test.sh`) | document, crypto, links (files: once the web client has files) |
| Android, `android/core/.../DocumentVectorsTest.kt` (Kotlin model ↔ core, display helpers) | document, links, editing, display (`LineDisplayVectorsTest.kt`), files (`FileVectorsTest.kt`) |
| Android, `android/app/.../CryptoVectorsTest.kt` | crypto |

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
| `attachmentIds` | Attachments the note refers to, in block order. |

A client may skip keys for features it doesn't have yet, but never `encoded`.

**Changing vectors:** add or edit the `input`, then regenerate the expected values from the
reference implementation with `UPDATE_VECTORS=1 cargo test --test vectors` (repo root) and
**review the diff** – a changed expectation is a format change and must match the spec text.

## `editing/*.json`

`list-move.json`: `cases` of `{ "blocks": [ [style, indent] … ], "queries": [ { "index", "up",
"expected" } ] }`. `expected` is `null` (the item can't move that way, or the block is no list
item) or `{ "start", "end", "to" }`: blocks `start..end` (the item and its children) move to
begin at index `to` of the resulting list. Regenerated with the document vectors.

## `display/*.json`

`lines.json`: `cases` of `{ "name", "block": TextBlock JSON, "expected" }` with `expected` one of
`"normal"`, `"code"` (part of a code block) or `"formula"` (a centered formula line).
Regenerated with the document vectors.

## `links/*.json`

- `detect.json`: `cases` of `{ "text", "links": [ { "start", "end", "url" } ] }` – the detected
  addresses (UTF-16 offsets, `url` to open).
- `clean.json`: `urls` of `{ "url", "cleaned" }` (one address) and `texts` of
  `{ "text", "cleanedText" }` (every address in a pasted text cleaned, `www.` ones keep their
  form).

Expected values are regenerated with the document vectors.

## `files/*.json`

`text.json`: `maxFileBytes` and `textPreviewBytes` (the core's constants), `types` of
`{ "mimeType", "fileName", "isText" }` (`files::is_text_file`) and `contents` of
`{ "hex", "text" }` – the text a preview shows of those bytes, `null` if they are not UTF-8
text. `previewDownloadBytes` (the core's constant) and `previewDownloads` of `{ "mimeType", "fileName", "byteSize", "downloads" }`: whether
opening the preview downloads the file by itself (`files::downloads_for_preview`, decision 0019).
Regenerated with the document vectors.

## `imaging/*.json`

`crop.json`: `cases` of `{ "corners", "points", "expected": { "size": [W, H], "valid",
"rectangle", "points" } }` – `points` maps positions `(s, t)` of the unit square (the result)
to pixel positions in the image, rounded to 3 decimals; `valid` = usable corners,
`rectangle` = a plain crop. `pixels` warps a small RGBA image (`source.rgba`, row by row) with
the given corners; `expected.rgba` must match exactly. Regenerated with the document vectors.

## `records/*.json`

```json
{ "description": "…", "type": "folder|note|attachment|smartFolder|clip|settings|manifest", "cases": [ { "input": {…}, "expected": { "encoded": {…} } } ] }
```

Decode `input` as the given record type and re-encode it; the result must equal `encoded` (as
JSON values). Optional fields that are `null` are omitted, defaults are written. Settings
vectors also expect `clipLifetimeMinutes`: the effective clip lifetime (default applied,
clamped). Expected values are regenerated together with the document vectors.

## `crypto/*.json`

Generated with fixed keys/nonces by `tools/gen_crypto_vectors.py` (Python `cryptography`, an
implementation independent of all clients): `python3 -I spec/test-vectors/tools/gen_crypto_vectors.py`.
All binary values are hex, except inside the `key` object, which is Base64 exactly as it appears
in key files and backups.

## `sync/*.json`

- `accounts.json`, `envelopes.json`, `lan.json` (LAN PSK, discovery tag, preamble, roles): generated by `tools/gen_sync_vectors.py` (Python
  `cryptography` and the word list `spec/bip39-english.txt`, independent of all clients):
  `python3 -I spec/test-vectors/tools/gen_sync_vectors.py`. Check:
  - `accounts.json`:
    - passphrase entropy ↔ words (also typed variants, and the invalid ones fail);
    - wrapping/auth keys and the auth key hash;
    - the wrapped keyring and the key box open to the keyring, and sealing with the given nonce
      and ephemeral key reproduces them;
    - code normalization, the pairing session key, the sealed request/response and the QR
      payload.
  - `envelopes.json`: each envelope opens to `payload` with the associated data from
    type/id/kind/revision/keyVersion (and fails with another revision); `payload` (encoding byte
    0 = JSON, 1 = zstd frame made by libzstd) reads to `record`; for encoding 0 sealing with the
    given nonce reproduces `ciphertext`; blobs carry their key version in front.
- `merge.json`: `documents` (base may be `null`) and `records` cases; merge base, local and remote
  and compare with `expected` as JSON values (block order matters, conflict copy ids are
  deterministic). Expectations come from the reference implementation:
  `UPDATE_VECTORS=1 cargo test -p opennotes-sync --test vectors` – review the diff.

Every client must pass these before it syncs with a server.
