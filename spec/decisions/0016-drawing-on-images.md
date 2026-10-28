# 0016 – Drawing on images

- Status: decided (requested by the owner, details by Claude)
- Date: 2026-10-28

## Context

The owner asked to draw on images with the same tools as the drawing mode, with the image as
the background, and to bake the drawing into the image, replacing it.

## Decision

- The sketch pad opens with the upright image as its background; saving renders the strokes
  onto the image at its full size and stores the result as a new attachment (JPEG stays JPEG at
  quality 90, everything else becomes PNG). The block points at it, like a crop (0013); the old
  attachment is deleted by the save as in 0015, so undo can bring it back while the note is open.
- No strokes are stored as vectors, so drawings can't be edited later – the same as drawings
  and crops; every client can show the result.
- Desktop: "Draw on Image…" in an image's right-click menu. Android: "Draw on image" in the
  long-press menu and a button in the full screen viewer. Android's crop no longer resets the
  undo history (it is undoable now that the old bytes stay for undo, 0015).

## Consequences

- Each drawing session uploads the whole image again (the old one is deleted on the server).
- A JPEG is re-encoded on every drawing session (one generation of JPEG loss each time).
