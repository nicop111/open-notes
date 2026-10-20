# Open Notes data format (v1)

This document specifies the platform-independent representation of notes. Every client
(Android today; iOS, desktop and web later) and the future sync server use these records.
The reference implementation is the Rust core (`core/opennotes-core`). Encryption is specified in [CRYPTO.md](CRYPTO.md), the planned
sync protocol in [SYNC.md](SYNC.md). Conformance fixtures are in [test-vectors/](test-vectors/).

All JSON is UTF-8. Clients must **ignore unknown fields** and must **preserve unknown block
types** when re-saving a note, so that older clients do not destroy content written by newer ones.

## Common rules

| Rule | Detail |
| --- | --- |
| Ids | Random UUID strings, created on the device. Never reused. |
| Timestamps | Unix epoch **milliseconds**, UTC. |
| Text offsets | **UTF-16 code units** (native indexing of Kotlin/JVM, JavaScript and Swift `NSString`). An offset inside a surrogate pair is invalid; readers treat it as the start of that character. |
| Whitespace | Where rules say "blank" or "trimmed": Unicode space separators (Zs, Zl, Zp, including no-break spaces), `\t \n \v \f \r` and U+001C–U+001F. Not U+0085 or U+200B. |
| Deletion | Records are never removed while they may exist elsewhere. `deletedAt` marks a tombstone; tombstones carry no content. |
| Revisions | `revision` is incremented on each local change of a record. |

## Note document

```json
{
  "version": 1,
  "blocks": [ Block, ... ]
}
```

`version` is the document format version. A client that sees a higher version than it knows
should open the note read-only (v1 Android currently opens it and preserves unknown parts).

The **title** of a note is the first non-blank line of its text, trimmed. It is derived, not
stored. Derived values (title, preview, search text, `#tags`, mentions, checklist progress, list
numbers, collapsed sections, Markdown export) are pinned down by the vectors in
[test-vectors/document/](test-vectors/document/).

**Tags**: `#` not preceded by an ASCII letter, digit, `_` or another `#`, followed by 1–64
letters, digits, `_`, `-` or `/` (a longer run is cut after 64 characters); compared lower-cased.

### Blocks

Every block is an object with a `"type"` discriminator and an `"id"`.

#### `text` – a paragraph

```json
{
  "type": "text",
  "id": "…",
  "style": "body",
  "content": RichText,
  "indent": 0,
  "checked": false,
  "collapsed": false
}
```

| Field | Values |
| --- | --- |
| `style` | `title`, `heading`, `subheading`, `body`, `monospaced`, `bullet`, `dashed`, `numbered`, `checklist`, `quote`. Unknown styles must be rendered as `body`. |
| `indent` | Nesting level `0..6` for lists and quotes. |
| `checked` | Only meaningful for `checklist`. |
| `collapsed` | Only meaningful for `heading` and `subheading`: the section below is collapsed. A section ends at the next heading of the same or higher level (`title` > `heading` > `subheading`). |

A paragraph never contains a line break (`\n`); each line is its own block.
Numbering of `numbered` items is derived: consecutive numbered items at the same indent
count up from 1; any non-list block restarts numbering.

#### `table`

```json
{
  "type": "table",
  "id": "…",
  "headerRow": false,
  "rows": [ { "id": "…", "cells": [ RichText, ... ] }, ... ]
}
```

Rows may have different cell counts; renderers pad to the widest row. Cells may contain `\n`.

#### `attachment`

```json
{ "type": "attachment", "id": "…", "attachmentId": "…", "caption": "" }
```

References an [attachment record](#attachment) by id. Images (including drawings, stored as PNG)
are displayed inline; other files are shown as a file card.

#### `divider`

```json
{ "type": "divider", "id": "…" }
```

### RichText

```json
{
  "text": "Hello world",
  "spans": [ { "start": 0, "end": 5, "type": "bold" }, { "start": 6, "end": 11, "type": "link", "value": "https://…" } ]
}
```

Spans are half-open ranges `[start, end)`. Span types:

| `type` | Meaning | `value` |
| --- | --- | --- |
| `bold`, `italic`, `underline`, `strike` | Text styles | – |
| `code` | Inline monospaced code | – |
| `highlight` | Highlighted text | optional color name |
| `link` | Hyperlink | URL |
| `mention` | @mention of a person (covers the whole `@Name` text) | display name |
| `math` | Inline formula; the covered text is its LaTeX source (KaTeX syntax, without `$`) | – |

Links between notes use the URL `opennotes://note/<noteId>`. Clients open the referenced note
instead of a browser; a link to a deleted note is shown as broken.

**Formulas.** Clients render the text of a `math` span as one formula and edit it as a whole
(they never split it or type into it). Because the source is ordinary text, clients without
formula support show the LaTeX source, and title, preview, search text and tags see the source.
Other spans overlapping a formula are kept but need not be rendered inside it. The Markdown
export writes `$source$`. Each `math` span is its own formula: touching `math` spans are not
merged (overlapping ones are).

Spans of different types may overlap. Writers should normalize spans (sorted by start, no empty
spans, touching spans of the same type and value merged – except `math`, see above). Unknown span
types are dropped.

## Records

These are the units of storage, backup and (later) sync.

### Folder

```json
{ "id": "…", "name": "Work", "parentId": null, "sortOrder": 1,
  "createdAt": 0, "updatedAt": 0, "deletedAt": null, "revision": 1 }
```

`parentId` makes folders nestable. `sortOrder` orders folders among their siblings (ascending,
ties by name); reordering renumbers the siblings 1, 2, 3 …, each changed folder as a normal
edit (new `updatedAt`, `revision` + 1). The default **"Notes"** folder is implicit: notes with
`folderId: null` belong to it, so no device ever has to create it (avoids duplicates on sync).

### Note

```json
{ "id": "…", "folderId": null, "document": NoteDocument, "pinned": false,
  "createdAt": 0, "updatedAt": 0, "trashedAt": null, "locked": null, "deletedAt": null, "revision": 3 }
```

- `trashedAt` set → the note is in *Recently Deleted* (recoverable; purged after 30 days).
- `deletedAt` set → tombstone; `document` is empty.
- `locked` – legacy only, see [CRYPTO.md](CRYPTO.md#legacy-locked-notes).

### Attachment

```json
{ "id": "…", "noteId": "…", "mimeType": "image/png", "fileName": "…", "byteSize": 1234,
  "sha256": "hex", "width": 800, "height": 600, "createdAt": 0, "deletedAt": null, "encrypted": false }
```

The bytes are stored separately (one immutable blob per attachment id). `sha256` allows
integrity checks after decryption/download.

### Smart folder

```json
{ "id": "…", "name": "Weekend", "createdAt": 0, "updatedAt": 0, "deletedAt": null, "revision": 1,
  "filter": { "tags": ["weekend"], "tagMatch": "any", "edited": "7d", "created": null,
              "hasChecklist": null, "hasAttachments": null, "pinned": null, "hasMentions": null,
              "folderIds": [] } }
```

A smart folder is a saved query evaluated on each device; it does not own notes. All criteria
that are set must match. `edited`/`created` are one of `today`, `7d`, `30d`, `365d` relative to
now; unknown values written by newer clients are treated as "not set". In `folderIds`, `""`
stands for the default "Notes" folder.

## Backup archive

A `.zip` with `manifest.json`, `folders.json`, `notes.json`, `attachments.json`, `smartFolders.json` and
`attachments/<id>` blobs. `manifest.json`:

```json
{ "format": "open-notes-backup", "version": 1, "exportedAt": 0, "noteCount": 12, "app": "open-notes-android" }
```

Import merges by id; the record with the newer `updatedAt` (then higher `revision`) wins.

## Shared note file (`.opennote`)

Same zip layout as a backup, with `"format": "open-notes-note"` in the manifest, exactly one note
in `notes.json`, and only the attachments that note references. MIME type
`application/vnd.opennotes.note+zip`. The content is always plaintext. Importing creates a new note with new note and attachment ids in the
default folder; it never overwrites existing notes.
