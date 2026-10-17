# Open Notes data format (v1)

This document specifies the platform-independent representation of notes. Every client
(Android today; iOS, desktop and web later) and the future sync server use these records.
The reference implementation is the `:core` module (`com.example.opennotes.core.model`).

All JSON is UTF-8. Clients must **ignore unknown fields** and must **preserve unknown block
types** when re-saving a note, so that older clients do not destroy content written by newer ones.

## Common rules

| Rule | Detail |
| --- | --- |
| Ids | Random UUID strings, created on the device. Never reused. |
| Timestamps | Unix epoch **milliseconds**, UTC. |
| Text offsets | **UTF-16 code units** (native indexing of Kotlin/JVM, JavaScript and Swift `NSString`). |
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

The **title** of a note is the first non-blank line of its text. It is derived, not stored.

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

Links between notes use the URL `opennotes://note/<noteId>`. Clients open the referenced note
instead of a browser; a link to a deleted note is shown as broken.

Spans of different types may overlap. Writers should normalize spans (sorted by start, no empty
spans, touching spans of the same type and value merged). Unknown span types are dropped.

## Records

These are the units of storage, backup and (later) sync.

### Folder

```json
{ "id": "…", "name": "Work", "parentId": null, "sortOrder": 1,
  "createdAt": 0, "updatedAt": 0, "deletedAt": null, "revision": 1 }
```

`parentId` makes folders nestable. The default **"Notes"** folder is implicit: notes with
`folderId: null` belong to it, so no device ever has to create it (avoids duplicates on sync).

### Note

```json
{ "id": "…", "folderId": null, "document": NoteDocument, "pinned": false,
  "createdAt": 0, "updatedAt": 0, "trashedAt": null, "locked": null, "deletedAt": null, "revision": 3 }
```

- `trashedAt` set → the note is in *Recently Deleted* (recoverable; purged after 30 days).
- `deletedAt` set → tombstone; `document` is empty.
- `locked` set → locked note; `document` is empty and the content is in `locked` (see below).

### Locked notes

```json
"locked": {
  "version": 1,
  "kdf": "pbkdf2-sha256", "iterations": 210000, "salt": "<base64, 16 bytes>",
  "cipher": "aes-256-gcm", "nonce": "<base64, 12 bytes>",
  "ciphertext": "<base64, ciphertext || 16 byte GCM tag>",
  "title": "Trip"
}
```

1. `key = PBKDF2-HMAC-SHA256(password UTF-8, salt, iterations, 32 bytes)`
2. `plaintext = UTF-8 JSON of the NoteDocument`
3. `ciphertext = AES-256-GCM(key, nonce, plaintext)` without additional authenticated data;
   the 128-bit tag is appended (Java/WebCrypto convention).

A note keeps its salt while locked; every save uses a fresh random nonce. All locked notes use one
"notes password" (like Apple Notes), but each note carries its own parameters, so a client only
needs the password to open any locked note. `title` is stored in clear so locked notes can be
listed; nothing else (preview, tags, search text, attachment thumbnails) is derived from locked
content.

Attachments of a locked note are encrypted too (`"encrypted": true` on the attachment record):
the blob is `nonce (12 bytes) || AES-256-GCM ciphertext || tag (16 bytes)`, using the key derived
from the password and the **note's** `salt`/`iterations`. `sha256`/`byteSize` describe the
plaintext.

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
now. In `folderIds`, `""` stands for the default "Notes" folder.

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
`application/vnd.opennotes.note+zip`. The content is always plaintext (a locked note is decrypted
when the user shares it). Importing creates a new note with new note and attachment ids in the
default folder; it never overwrites existing notes.
