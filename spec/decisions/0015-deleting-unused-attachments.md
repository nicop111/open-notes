# 0015 – Deleting attachments no note refers to

- Status: decided (requested by the owner, details by Claude)
- Date: 2026-10-28

## Context

Images removed from a note kept their attachment forever: the server showed 8 files for an
account with 3 images. Nothing deleted an attachment except a crop (0013) and deleting a note for
good – and that one also deleted images a copy of the note still used. The owner asked for
removed, cropped and replaced images to be deleted on the server right away, while undo can still
bring them back: until the note is closed on Android, until the app is closed on the desktop.

## Decision

- After every save the client deletes the attachments the stored document referred to before
  and no longer does, unless another note refers to them (tombstone, synced; the server deletes
  the blob). Locally the bytes stay for undo, until the note closes (Android) or the app closes
  (desktop); a start removes kept bytes left over.
- Undo that brings a block back whose attachment was deleted revives it as a **new
  attachment** with the kept bytes (attachments are immutable, tombstones final); the client
  maps each deleted id to one copy while the note is open.
- Deleting a note for good deletes its attachments and those it referred to only if no other
  note refers to them.
- A sweep after a complete sync pass (at start without sync) deletes leftovers: attachments of
  notes on the device, not referred to by any note, older than a day, not in an open editor.
- No automatic deletion while legacy locked notes exist (their references are encrypted).
- Implemented in `opennotes-store` (`delete_unused_attachments`, `revive_attachments`,
  `forget_deleted_attachment_bytes`, `sweep_unused_attachments`) for the desktop and in the
  Android repository on Room.

## Consequences

- Server storage follows what the notes show. Undoing a removal after the save costs one
  re-upload of the image.
- Another device that has the note open with the image in its undo history loses the bytes
  when the tombstone arrives; its undo then brings back a missing image. Accepted.
- The sweep's day of grace means leftovers of the last day stay until a later start.
