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
- `locked` – legacy only, see below.

### Legacy: locked notes

Version 0.1 could lock single notes (`"locked": {…}` with an empty `document`, AES-256-GCM with a
PBKDF2-SHA256 key from a per-note salt). This was replaced by encrypting all data (see
[Encryption at rest](#encryption-at-rest)). Clients must still read the field so such notes can be
converted with their old password; new data never contains it.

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

## Encryption at rest

All local data is always encrypted:

- **Data key**: a random 256 bit key per installation (later: per account).
- **Database**: SQLCipher 4 with the data key as raw key (`PRAGMA key = "x'<hex>'"`). This covers
  notes, folders, tags and the full text index.
- **Attachment files**: `nonce (12 bytes) || AES-256-GCM(dataKey, bytes) || tag (16 bytes)`.
- **Key file** `files/encryption.json`:

```json
{ "version": 1,
  "device":   { "nonce": "…", "wrappedKey": "…" },
  "password": { "kdf": "pbkdf2-sha256", "iterations": 210000, "salt": "…", "wrappedKey": "…", "hint": null } }
```

`device` is the data key encrypted (AES-GCM) with a non-exportable Android Keystore key, so the app
opens without a password. `password` (optional until the user sets it) is
`nonce || AES-256-GCM(PBKDF2-SHA256(password, salt, iterations, 32 bytes), dataKey) || tag`, all
Base64. It is the only copy usable on other devices; without the password the data cannot be
recovered elsewhere. Changing the password only rewrites this field.

## Encrypted backup (`.onbackup`)

```
OPENNOTES-ENCRYPTED-BACKUP\n
{"format":"open-notes-encrypted-backup","version":1,"key":<password object as above>}\n
<12 byte nonce><AES-256-GCM(dataKey, plain backup zip) with 16 byte tag appended>
```

To open: derive the password key, decrypt `key.wrappedKey` to get the data key, decrypt the body to
get the regular backup zip described above.
