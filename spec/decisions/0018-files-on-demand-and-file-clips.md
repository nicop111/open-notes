# 0018 – Files: size limit, downloads on demand, previews and file clips

- Status: decided (requested by the owner, structure chosen by Claude)
- Date: 2026-10-30

## Context

The owner asked, for all clients: files over 100 MB are refused; files can be put on the
clipboard; every file type gets a preview (text files show their content, other files their
details, both with a download); the sync indicator shows uploads; and files are **not**
downloaded on every device automatically, only when the user downloads them – images still are.
On the desktop, files can be dropped into a note and onto the clipboard, and Ctrl+V on the
clipboard page pins what is on the system clipboard right away unless the text field has the
focus.

## Decision

- **Limit**: 100 MiB per file (attachments and clip files), `MAX_FILE_BYTES` in the core – the
  server's default blob limit (`OPENNOTES_MAX_BLOB_BYTES`), so a file a client accepts always
  syncs. Clients check before storing anything.
- **File clips**: the `clip` record gets an optional immutable `file`
  (`fileName`, `mimeType`, `byteSize`, `sha256`, `width`/`height` for images) and an empty `text`.
  The bytes are a blob keyed by the **clip id** – no separate attachment record. A second record
  would need its own expiry, would have to be pushed to the top with the clip, and would be seen
  by the attachment cleanup of decision 0015; one record keeps "push to top", deletion and expiry
  exactly as they are. The engine treats a clip with a file like an attachment for blobs (upload
  before the record, `sha256` check after download).
- **Server**: deletes the blob when a clip tombstone is accepted (as for attachments) and when the
  sweep removes an expired record. Only the blob id and size are visible to it, as before.
- **Downloads on demand**: the engine's pass downloads the blobs of images only (attachments and
  file clips with `image/*`). Other files are fetched by `download_blob(type, id)` when the user
  asks (preview → "Download"). Before a backup export, clients fetch all missing files, so a
  backup made on any device stays complete.
- **Previews**: one rule for "text file" in the core (`files::is_text_file`, MIME type, then name
  or extension; content must be UTF-8 without NUL, at most 1 MiB shown) with test vectors in
  `spec/test-vectors/files/`, so every client shows the same files as text.
- **Sync indicator**: a pass that uploads (or downloads) files shows as syncing for its whole
  duration on both clients; a local save of a file starts a pass at once.

## Consequences

- Same format and protocol versions: `file` is a new optional field; the blob endpoints are
  unchanged. Older clients show file clips as empty clips and keep downloading every blob.
- Older servers keep a deleted or expired clip's blob until an account reset; they never serve
  it to anyone but the account. Updating the server fixes it for new deletions.
- A device without the bytes of a non-image file cannot open it offline; its card says so and
  offers the download.
- The clipboard can now hold up to 100 MiB per clip; clip blobs count against the storage quota
  like attachments (decision 0014) until they expire.
