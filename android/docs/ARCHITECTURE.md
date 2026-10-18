# Architecture

```
open-notes/
├── core/            Rust core shared by all clients (format, derived values, Markdown, records,
│                    smart filters, encryption, backups) + UniFFI / Wasm bindings
└── android/
    ├── core/        Kotlin model used by the editor, conversions to the generated bindings
    └── app/         Android app – Room storage, attachment files, Jetpack Compose UI
```

## Layers (app)

| Package | Responsibility |
| --- | --- |
| `data/db` | Room entities, DAOs, FTS4 search index (`notes_fts`), tags table. |
| `data/repo` | `NotesRepository` – the only writer of notes/folders. Keeps derived columns (title, preview, plain text, tags), timestamps and revisions consistent. `AttachmentStore` – immutable files in `files/attachments/<id>`. |
| `data/backup` | Zip export/import of the canonical records. |
| `data/settings` | DataStore preferences. |
| `ui/*` | Compose screens: folders, note list, editor, search, settings. |

Dependencies are wired manually in `AppContainer`.

## Storage model

The note body is stored as the canonical JSON document (see [FORMAT.md](../../spec/FORMAT.md)) in
`notes.content`. Columns such as `title`, `preview`, `plainText`, `checklistDone` are
*derived* on every save so lists and search never parse JSON. They can always be rebuilt
from `content`, so they are not part of the sync/backup format.

## Editor

The editor is block based (`ui/editor`):

- `EditorState` owns a list of mutable `EditorBlock`s and implements all editing operations:
  splitting on Enter, merging on Backspace, list continuation/exit, Markdown shortcuts
  (`- `, `* `, `1. `, `[] `, `> `, `# `…), formatting, tables, undo/redo (document snapshots).
- Each paragraph is a `BasicTextField`. An invisible sentinel character (U+200B) sits at
  the start of every paragraph so that a Backspace at the start can be detected reliably on
  software keyboards. It never reaches the model.
- Inline styles are kept as spans in `RichText` (`:core`) and rendered with a
  `VisualTransformation`. `RichText.withText` diffs old/new text and moves spans with the edit.
- Changes are autosaved (debounced 400 ms) and on leaving the screen. Notes left empty are
  discarded, like in Apple Notes.

## Designed for sync and end-to-end encryption

The prototype is offline-only, but the data model is prepared for it:

1. **Client generated UUIDs** for every record → no id coordination with a server.
2. **Tombstones** (`deletedAt`) instead of hard deletes, so deletions propagate.
3. **`revision` / `syncedRevision`** columns on every table → a sync engine can push all rows
   where `revision > syncedRevision` and mark them synced afterwards.
4. **Record = unit of encryption.** A note, folder or attachment record serializes to a
   self-contained JSON blob (exactly what the backup contains). For E2EE each blob can be
   encrypted client-side (e.g. XChaCha20-Poly1305 with a per-account key derived from the user's
   password/recovery key), and the server only stores `{id, type, updatedAt, ciphertext}`.
   Attachment bytes are immutable blobs that can be encrypted the same way.
5. **Per-block ids** in documents allow a later move from last-writer-wins on the whole note to
   block-level merging (or to a CRDT) without changing the format.
6. **Forward compatibility**: unknown fields are ignored, unknown blocks preserved, enums fall
   back to safe defaults – mixed client versions can coexist during rollout.

Suggested next steps:

- The platform independent logic already lives in the Rust core (`../../core`, decision 0004);
  phase 2 moves storage and the sync engine there as well.
- Add a `SyncEngine` behind `NotesRepository` that exchanges encrypted records (draft protocol:
  [SYNC.md](../../spec/SYNC.md)).
- Local data is already encrypted at rest (SQLCipher + AES-GCM attachments, see
  [CRYPTO.md](../../spec/CRYPTO.md#encryption-at-rest)); the password-protected copy of the data key is
  what other devices will use to join sync.
