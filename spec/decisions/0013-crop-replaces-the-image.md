# 0013 – Cropping replaces the image

- Status: decided (by the owner)
- Date: 2026-10-27
- Supersedes: the crop part of 0012 (the `crop` field and keeping the original)

## Context

0012 kept the original of a cropped image (`crop.sourceId` and the corners on the block), so a
crop could be changed or undone later, at the cost of storing and syncing both images. The owner
decided that a crop should simply replace the image.

## Decision

- Cropping writes the result as a new attachment, points the block's `attachmentId` at it and
  deletes the old attachment (tombstone, bytes removed) unless another note still refers to it
  (copies of a note share attachments).
- The attachment block has no `crop` field; `width` (display size) stays as in 0012. The crop
  geometry (corners in the upright image, result size, projective map, bilinear sampling) stays
  as in 0012, now applied to the image itself.

## Consequences

- No extra storage or sync traffic for crops; a crop can't be undone after the fact (Android
  clears the note's undo history after a crop, the desktop never had crops in its undo).
- The format never shipped with `crop`, so nothing has to be migrated.
