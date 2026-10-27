# 0012 – Image size and cropping (rectangle or perspective)

- Status: decided (requested by the owner, structure chosen by Claude); the crop part (keeping
  the original, `crop` field) is superseded by 0013
- Date: 2026-10-27

## Context

The owner asked for images in notes to be resizable ("zoom") and croppable afterwards, from the
full-screen viewer, either as a rectangle or in perspective like a scan app (drag the four
corners of a page). This must look the same on every client and survive sync, backups and older
clients.

## Decision

- **Size** is a property of the block, not the image: optional `width` on attachment blocks, an
  integer percent (10–100) of the text column. Absent = the natural size as before.
- **Cropping writes a new attachment** with the result and keeps the original: the block's
  `attachmentId` points to the result and the optional `crop` object holds `sourceId` (the
  original) and the four `corners` in pixels of the upright original. Rectangle and perspective
  crops are the same thing (a rectangle is an upright quadrilateral), so one rule covers both.
- Not chosen: a crop applied at display time from the original (every renderer, thumbnail,
  export and older client would need the projective warp, and older clients would show the
  uncropped image) and a destructive crop (no way back, no re-adjusting).
- The geometry (result size, projective map, sampling at pixel centers, bilinear) is in the Rust
  core (`opennotes_core::imaging`) with test vectors; clients may warp with platform code (Android
  `Matrix.setPolyToPoly`) as long as size and mapping follow the vectors.

## Consequences

- Old clients show the cropped image and may drop `width`/`crop` when they rewrite the block
  (the original then becomes an unreferenced attachment, like a deleted image).
- A cropped image costs the storage (and sync traffic) of the original plus the result.
- `attachment_ids()` lists originals too, so exports and shared notes carry them.
- Changing a crop leaves the previous result unreferenced; there is no cleanup of unreferenced
  attachments yet (the same holds for deleted image blocks).
