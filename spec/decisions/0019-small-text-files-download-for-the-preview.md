# 0019 – Small text files download for the preview

- Status: decided (requested by the owner, size chosen by Claude)
- Date: 2026-10-30

## Context

Decision 0018 downloads files other than images only when the user asks ("Download" or "Open"
in the preview). For a text file that meant opening the preview and pressing a button just to
read a few lines. The owner asked for text files to download automatically for the preview.

## Decision

- Opening the preview of a **text file** (FORMAT.md, "Files") of at most **1 MiB** that is not
  on the device downloads it right away and shows its content. 1 MiB is what the preview shows
  anyway, so a bigger download would be wasted on it.
- The rule is `files::downloads_for_preview(mimeType, fileName, byteSize)` in the core, checked
  by the `files` vectors (`previewDownloads`).
- Sync passes still download images only; this happens only when a preview opens.

## Consequences

- Opening the preview of a small text file costs one blob download; nothing changes in the
  format or protocol.
