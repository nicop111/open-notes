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
| Ids | Random UUID strings, created on the device. Never reused. (Exception: the [settings](#settings) record's fixed id `settings`.) |
| Timestamps | Unix epoch **milliseconds**, UTC. |
| Text offsets | **UTF-16 code units** (native indexing of Kotlin/JVM, JavaScript and Swift `NSString`). An offset inside a surrogate pair is invalid; readers treat it as the start of that character. |
| Whitespace | Where rules say "blank" or "trimmed": Unicode space separators (Zs, Zl, Zp, including no-break spaces), `\t \n \v \f \r` and U+001C–U+001F. Not U+0085 or U+200B. |
| Deletion | Records are never removed while they may exist elsewhere. `deletedAt` marks a tombstone; tombstones carry no content. (Exception: [clips](#clip) are removed completely once they expire.) |
| Revisions | `revision` is incremented on each local change of a record. |

## Note document

```json
{
  "version": 1,
  "blocks": [ Block, ... ],
  "sortChecked": true
}
```

`sortChecked` (optional) – the note's own choice for moving checked checklist items to the end of
their list: `true` on, `false` off, missing (or `null`) follows the `sortCheckedItems`
[setting](#settings). Apps offer it per note as "Standard / Off / On". Writers omit it when it is
missing.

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

**Moving list items** (an editing rule, so every app behaves alike). Consecutive blocks with a
list style (`bullet`, `dashed`, `numbered`, `checklist`, mixed) form a list. A list item's
children are the list items right after it that are indented deeper. Moving an item up or down
swaps it, children included, with its previous or next sibling (the nearest item at the same
indent before or after it, with that sibling's children), so an item never leaves its list or its
parent: the first sibling can't move up, the last can't move down. Ids, styles and checked states
travel with the blocks. Pinned down by [test-vectors/editing/](test-vectors/editing/).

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
{ "type": "attachment", "id": "…", "attachmentId": "…", "caption": "", "width": 50 }
```

References an [attachment record](#attachment) by id. Images (including drawings, stored as PNG)
are displayed inline; other files are shown as a file card that opens a preview
([Files](#files)).

| Field | Values |
| --- | --- |
| `width` | Optional (images only). Display width in percent of the text column, an integer `10..100`; readers clamp other values into that range. Absent: the image's natural size, at most as wide as the text. Clients offer it as the image's size and keep the aspect ratio. Omitted when absent; readers that don't know it may drop it when they rewrite the block. |

**Cropping images** (decisions 0012, 0013). Cropping **replaces** the image: attachments are
immutable, so the client writes the result as a new attachment of the same note and points
`attachmentId` at it; the old attachment is then deleted like any image a note no longer refers
to (see [Attachment](#attachment)). The original is not kept beyond undo; cropping again works on
the cropped image.

- The cut-out is a quadrilateral given by four integer pixel positions in the **upright image**
  (EXIF orientation applied), in the order top left, top right, bottom right, bottom left. A
  plain crop is an upright rectangle (`tl.y = tr.y`, `bl.y = br.y`, `tl.x = bl.x`,
  `tr.x = br.x`); any other convex quadrilateral is a perspective crop ("scan": the four corners
  of a page photographed at an angle). Corners must be convex and clockwise on screen with an
  area of at least one pixel.
- The result is `W × H` pixels with `W = max(|tr − tl|, |br − bl|)` and
  `H = max(|bl − tl|, |br − tr|)` (Euclidean lengths, rounded, at least 1). The quadrilateral
  is mapped onto it by the projective map that sends the result's corners to the four corners
  in order; each result pixel samples the image at the mapped position of its center
  (`(i + 0.5) / W`, `(j + 0.5) / H`), bilinear. So a rectangle crop at integer corners copies
  pixels exactly.
- The result is stored as JPEG if the image was JPEG, otherwise as PNG, with `width` and
  `height` of the attachment record set to `W` and `H`. The block's `width` stays.

Pinned down by [test-vectors/imaging/](test-vectors/imaging/) (size, mapping and a pixel
example) and `document/images.json` (encoding of `width`).

**Drawing on images** (decision 0016). Like a crop, drawing on an image **replaces** it: the
client draws the strokes over the upright image (EXIF orientation applied) with the sketch pad's
tools (same inks and pen widths as drawings), bakes them in at the image's full size (strokes
scale with the image as shown while drawing) and writes the result as a new attachment of the
note – JPEG (quality 90) if the image was JPEG, otherwise PNG, with `width` and `height` of the
result – and points `attachmentId` at it; the block's `width` stays. The old image is deleted
like any dropped one (undo brings it back while the note is open, see
[Attachment](#attachment)). Saving without strokes keeps the image. No vector data is stored.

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

**Code lines and formula lines** (a display rule, so every app looks alike; nothing extra is
stored). A `body` paragraph with at least one non-whitespace character is
- a **formula line** if it has exactly one `math` span and every non-whitespace character lies
  inside it: the formula is shown centered, with a little space above and below;
- otherwise a **code line** if every non-whitespace character lies inside a `code` span: the
  line is shown as a code block – a box with rounded corners across the full text width.
  Consecutive code lines share one box.

A character counts as inside a span only with all its UTF-16 code units. Other styles (lists,
quotes, headings, `monospaced`) keep their own look. Pinned down by
[test-vectors/display/](test-vectors/display/).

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

The bytes are stored separately (one immutable blob per attachment id).

**Deleting attachments** (decision 0015). An attachment lives as long as a note refers to it
(an `attachment` block with its id in a note that is not a tombstone – notes in Recently
Deleted count; copies of a note share attachments):

- When a save drops a reference (an image removed, cropped or otherwise replaced), the client
  compares the stored document before and after the save and deletes each dropped attachment no
  note refers to any more: a tombstone (`deletedAt`, synced, so the server drops the blob).
- The client may keep the deleted attachment's **local bytes for undo** while the note is open
  (Android) or until the app closes (desktop), then removes them – also on the next start after
  a crash. If undo brings a deleted attachment's block back, the client writes the kept bytes as
  a **new attachment** of the note and points the block at it (a deleted attachment never comes
  back; the copy uploads like a new image). It reuses one copy per deleted id while the note is
  open.
- Deleting a note permanently deletes its own attachments and those it referred to, each only
  if no other note refers to it.
- Leftovers (no note refers to them, e.g. from versions before this rule) are deleted by a sweep
  after a complete sync pass (or at start without sync): only attachments whose own note is on
  the device, older than a day (a note version that refers to it may still be on its way), and
  not shown in an open editor.
- Nothing is deleted automatically while legacy locked notes exist on the device: their
  references can't be read. `sha256` allows
integrity checks after decryption/download. Images are stored as they were added (camera photos
in full resolution; scans as JPEG of at most 2400 px). Smaller synced copies of photos are
considered in [SYNC.md](SYNC.md#future-attachment-compression); one of the variants would add a
second checksum and size for the synced copy here.

### Files

Rules for every file – attachments of notes and file clips (decision 0018):

- **Size limit**: at most **100 MiB** (104 857 600 bytes, `MAX_FILE_BYTES` in the core) – the
  server's default blob limit. Clients refuse bigger files with a message and add nothing.
- **Downloaded on demand**: with sync, a device downloads the bytes of images (`mimeType`
  `image/*`) automatically and of every other file only when the user asks for it (SYNC.md,
  "Blobs"). Until then the file shows as a card with its name, type and size and a
  "Download" action.
- **Preview**: opening a file (a file card in a note, a file clip) shows a preview with its name,
  type, size and date and a "Download" action that saves a copy (fetching the bytes first if they
  are not on the device). Images open the image viewer. **Text files** also show their content:
  a file is text if its MIME type is `text/*`, a known text type (`application/json`, `…+json`,
  `…+xml`, YAML, TOML, SQL, shell, JavaScript, SubRip, TeX, `image/svg+xml`, …) or – for any
  other type – its name or extension is a known text one (`.txt`, `.md`, `.csv`, `.log`, source
  code, `Makefile`, …); `files::is_text_file` in the core is the reference and
  [test-vectors/files/](test-vectors/files/) pins it down. The content must be UTF-8 without NUL
  characters (a leading byte order mark is dropped), otherwise the preview shows the details
  only; at most the first 1 MiB is shown, with a note that the file is longer.
- **Small text files download for the preview** (decision 0019): opening the preview of a text
  file of at most 100 KiB (102 400 bytes, `byteSize`) that is not on the device downloads it at once and shows its
  content (`files::downloads_for_preview`); every other file still waits for "Download".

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

### Clip

A snippet on the clipboard pinboard – a text or a file: something to move between devices
quickly (links, codes, addresses, a document). It lives for a limited time and is then removed
everywhere for good.

```json
{ "id": "…", "text": "https://example.org", "createdAt": 0, "updatedAt": 0,
  "expiresAt": 3600000, "deletedAt": null, "revision": 1 }
```

- `text` is immutable (plain text, may contain line breaks; clients refuse more than 1 MiB of
  UTF-8). Clients show clips newest `updatedAt` first (ties by `id`).
- **File clips** (decision 0018) have an empty `text` and a `file` object; its bytes are the
  blob with the **clip's id** (stored and synced like an attachment's bytes, SYNC.md "Blobs"),
  limited like every file ([Files](#files)):

  ```json
  { "id": "…", "text": "", "file": { "fileName": "report.pdf", "mimeType": "application/pdf",
    "byteSize": 52133, "sha256": "hex", "width": null, "height": null }, "createdAt": 0, … }
  ```

  `width` / `height` only for images (omitted otherwise). `file` is immutable like `text`.
  Clients show the file as a card (images as a thumbnail) with a preview ([Files](#files)) and
  can put it into a note (a new attachment with a copy of the bytes) or the system clipboard.
  Older clients ignore `file` and show an empty clip.
- **Lifetime**: a new clip gets `expiresAt = createdAt + lifetime`, with the lifetime from the
  settings (`clipLifetimeMinutes`, 1 to 43200 = 30 days, default 1440 = 24 hours). **Push to top** sets
  `updatedAt = now` and `expiresAt = now + lifetime` (a normal edit, `revision` + 1).
- **Expiry**: once `expiresAt` has passed, a client deletes the clip completely – the record, its
  tombstone and anything sync kept about it – without writing a tombstone. Expired clips are never
  shown, synced or applied. The sync server deletes them too (SYNC.md, "Expiring records").
- **Deletion** before expiry: a tombstone (`deletedAt` set, `text` empty, no `file`) that keeps
  `expiresAt`, so it disappears at the same time. Deleting or expiring a file clip removes its
  bytes on every device and on the server.
- Clips are not part of backup archives.

### Settings

Preferences that follow the user to every device. There is exactly one settings record per
user, with the fixed id `settings`.

```json
{ "id": "settings", "createdAt": 0, "updatedAt": 0, "revision": 3,
  "clipLifetimeMinutes": 30, "showSubfolderNotes": false, "startWithTitle": true,
  "sortCheckedItems": false, "cleanLinks": true,
  "views": { "folder:4f1…": { "sort": "title", "group": true }, "all": { "sort": "created", "group": false } } }
```

| Field | Meaning | Default |
| --- | --- | --- |
| `clipLifetimeMinutes` | Lifetime of new and pushed clips; values outside 1–43200 (30 days) are clamped. Clients offer 1, 5, 15 and 30 minutes, 1, 2, 6 and 12 hours, 1, 2 and 3 days, 1 and 2 weeks and 1 month (30 days). | 1440 |
| `showSubfolderNotes` | A folder also lists (and counts) the notes of its subfolders. | `true` |
| `startWithTitle` | New notes start with a title line. | `true` |
| `sortCheckedItems` | Checked checklist items move to the end of their list (a note's own `sortChecked` overrides it). | `false` |
| `cleanLinks` | "Cleanup links": remove tracking parameters from web addresses pasted into a note or the clipboard ([Links in text](#links-in-text)). | `true` |
| `views` | Sort and grouping per note list (see below). | `{}` |

- **Every field is optional**; a missing field means the default. A device creates the record
  only when the user changes a setting and writes only the fields that were changed, so a device
  joining an account never resets the others to its defaults.
- **`views`** maps a list key to `{ "sort", "group" }`. Keys: `folder:<folderId>`, `notes` (the
  default folder), `all` (All Notes), `smart:<smartFolderId>`, `tag:<tag>` (lower-cased, without
  `#`), `trash`. `sort` is `edited` (date edited, the default), `created` (date created) or
  `title`; unknown values are read as `edited`. `group` (default `true`) groups the list by the
  sort field: date sections (labels are up to each client) or the first letter of the title (upper-cased; `#` for anything that is not a
  letter). Pinned notes always come first. Lists without an entry use the defaults; entries of
  deleted folders may be left behind and are ignored.
- The record is never deleted.
- Unknown fields of newer clients are dropped like on every record; device-specific preferences
  (theme, text size, …) are not part of it.

## Links in text

Apps make web addresses in note text and clips clickable, also where the text has no `link`
span. Detection is derived at display time and never written into the document. Both rules below
are pinned down by [test-vectors/links/](test-vectors/links/).

**Detection.** An address starts with `https://`, `http://` (both case-insensitive) or `www.`,
not directly after a letter, digit, `_`, `-`, `.`, `/` or `@`, and is followed by a letter or
digit. It runs up to the next whitespace, control character, `<`, `>`, `"` or `` ` ``. Then
trailing `. , : ; ! ? ' * …` are cut, and closing `)`, `]`, `}` while the address holds more of
them than of their opening counterpart (repeated until nothing changes). Offsets are UTF-16. A
`www.` address opens as `https://` + the address.

**Cleanup links** (setting `cleanLinks`, on by default). When text is pasted into a note or the
clipboard, every detected `http`/`https` address loses its tracking query parameters. Everything
else of the address stays byte for byte (no re-encoding; the fragment is kept; an empty query
loses its `?`; empty `&&` parts are dropped). Removed parameters, names compared
case-insensitively:

- on every site: names starting with `utm_`, and `fbclid gclid gclsrc dclid gbraid wbraid msclkid
  yclid twclid ttclid li_fat_id mc_cid mc_eid igshid igsh _hsenc _hsmi __hssc __hstc __hsfp
  hsctatracking mkt_tok oly_anon_id oly_enc_id rb_clickid s_cid vero_id vero_conv wickedid
  _openstat ref_src ref_url srsltid epik`;
- per site (the domain and its subdomains): `youtube.com` – `si feature pp`; `youtu.be` – `si
  feature`; `spotify.com` – `si context`; `x.com`, `twitter.com` – `s t`; `instagram.com` – `igsh
  igshid img_index`; `tiktok.com` – `_r _t is_from_webapp sender_device`; `linkedin.com` – `trk
  trackingid lipi rcm`; `reddit.com` – `share_id rdt`; any host with a label `amazon` – `ref ref_
  _encoding content-id psc qid sr sprefix crid dib dib_tag th`, names starting with `pd_rd_` or
  `pf_rd_`, and a `/ref=…` path segment.

Tracking parameters tie a click to the place it came from and, once the address is synced to
your other devices and opened there, link those devices together for the tracker. The list may
grow; apps get it from the shared core.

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
