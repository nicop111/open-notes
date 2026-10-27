package com.example.opennotes.core.model

import com.example.opennotes.ffi.Block as FfiBlock
import com.example.opennotes.ffi.BlockStyle as FfiBlockStyle
import com.example.opennotes.ffi.DateFilter as FfiDateFilter
import com.example.opennotes.ffi.FilterCandidate as FfiFilterCandidate
import com.example.opennotes.ffi.ImageCrop as FfiImageCrop
import com.example.opennotes.ffi.Mark as FfiMark
import com.example.opennotes.ffi.RichText as FfiRichText
import com.example.opennotes.ffi.Span as FfiSpan
import com.example.opennotes.ffi.TableRow as FfiTableRow
import com.example.opennotes.ffi.TagMatch as FfiTagMatch

/*
 * Conversions between the Kotlin model (what the editor and UI work with) and the types of the
 * generated bindings of the Rust core (`com.example.opennotes.ffi`).
 */

fun BlockStyle.toFfi(): FfiBlockStyle = when (this) {
    BlockStyle.Title -> FfiBlockStyle.TITLE
    BlockStyle.Heading -> FfiBlockStyle.HEADING
    BlockStyle.Subheading -> FfiBlockStyle.SUBHEADING
    BlockStyle.Body -> FfiBlockStyle.BODY
    BlockStyle.Monospaced -> FfiBlockStyle.MONOSPACED
    BlockStyle.BulletList -> FfiBlockStyle.BULLET
    BlockStyle.DashedList -> FfiBlockStyle.DASHED
    BlockStyle.NumberedList -> FfiBlockStyle.NUMBERED
    BlockStyle.Checklist -> FfiBlockStyle.CHECKLIST
    BlockStyle.Quote -> FfiBlockStyle.QUOTE
}

fun FfiBlockStyle.toModel(): BlockStyle = when (this) {
    FfiBlockStyle.TITLE -> BlockStyle.Title
    FfiBlockStyle.HEADING -> BlockStyle.Heading
    FfiBlockStyle.SUBHEADING -> BlockStyle.Subheading
    FfiBlockStyle.BODY -> BlockStyle.Body
    FfiBlockStyle.MONOSPACED -> BlockStyle.Monospaced
    FfiBlockStyle.BULLET -> BlockStyle.BulletList
    FfiBlockStyle.DASHED -> BlockStyle.DashedList
    FfiBlockStyle.NUMBERED -> BlockStyle.NumberedList
    FfiBlockStyle.CHECKLIST -> BlockStyle.Checklist
    FfiBlockStyle.QUOTE -> BlockStyle.Quote
}

fun Mark.toFfi(): FfiMark = when (this) {
    Mark.Bold -> FfiMark.BOLD
    Mark.Italic -> FfiMark.ITALIC
    Mark.Underline -> FfiMark.UNDERLINE
    Mark.Strikethrough -> FfiMark.STRIKE
    Mark.Code -> FfiMark.CODE
    Mark.Highlight -> FfiMark.HIGHLIGHT
    Mark.Link -> FfiMark.LINK
    Mark.Mention -> FfiMark.MENTION
    Mark.Math -> FfiMark.MATH
}

fun FfiMark.toModel(): Mark = when (this) {
    FfiMark.BOLD -> Mark.Bold
    FfiMark.ITALIC -> Mark.Italic
    FfiMark.UNDERLINE -> Mark.Underline
    FfiMark.STRIKE -> Mark.Strikethrough
    FfiMark.CODE -> Mark.Code
    FfiMark.HIGHLIGHT -> Mark.Highlight
    FfiMark.LINK -> Mark.Link
    FfiMark.MENTION -> Mark.Mention
    FfiMark.MATH -> Mark.Math
}

fun RichText.toFfi() = FfiRichText(text, spans.map { FfiSpan(it.start, it.end, it.mark.toFfi(), it.value) })

fun FfiRichText.toModel() = RichText(text, spans.map { Span(it.start, it.end, it.mark.toModel(), it.value) })

fun Block.toFfi(): FfiBlock = when (this) {
    is TextBlock -> FfiBlock.Text(id, style.toFfi(), content.toFfi(), indent, checked, collapsed)
    is TableBlock -> FfiBlock.Table(id, rows.map { row -> FfiTableRow(row.id, row.cells.map { it.toFfi() }) }, headerRow)
    is AttachmentBlock -> FfiBlock.Attachment(id, attachmentId, caption, width?.toUInt(), crop?.let { FfiImageCrop(it.sourceId, it.corners) })
    is DividerBlock -> FfiBlock.Divider(id)
    is UnknownBlock -> FfiBlock.Unknown(id, type, rawJson)
}

fun FfiBlock.toModel(): Block = when (this) {
    is FfiBlock.Text -> TextBlock(id, style.toModel(), content.toModel(), indent, checked, collapsed)
    is FfiBlock.Table -> TableBlock(id, rows.map { row -> TableRow(row.id, row.cells.map { it.toModel() }) }, headerRow)
    is FfiBlock.Attachment -> AttachmentBlock(id, attachmentId, caption, width?.toInt(), crop?.let { ImageCrop(it.sourceId, it.corners) })
    is FfiBlock.Divider -> DividerBlock(id)
    is FfiBlock.Unknown -> UnknownBlock(id, blockType, rawJson)
}

fun NoteDocument.toFfi() = com.example.opennotes.ffi.NoteDocument(version, blocks.map { it.toFfi() }, sortChecked)

fun com.example.opennotes.ffi.NoteDocument.toModel() = NoteDocument(version, blocks.map { it.toModel() }, sortChecked)

fun Folder.toFfi() = com.example.opennotes.ffi.Folder(id, name, parentId, sortOrder, createdAt, updatedAt, deletedAt, revision)

fun com.example.opennotes.ffi.Folder.toModel() = Folder(id, name, parentId, sortOrder, createdAt, updatedAt, deletedAt, revision)

fun LockedContent.toFfi() =
    com.example.opennotes.ffi.LockedContent(version, kdf, iterations, salt, cipher, nonce, ciphertext, title)

fun com.example.opennotes.ffi.LockedContent.toModel() =
    LockedContent(version, kdf, iterations, salt, cipher, nonce, ciphertext, title)

fun Note.toFfi() = com.example.opennotes.ffi.Note(
    id, folderId, document.toFfi(), pinned, createdAt, updatedAt, trashedAt, locked?.toFfi(), deletedAt, revision,
)

fun com.example.opennotes.ffi.Note.toModel() = Note(
    id, folderId, document.toModel(), pinned, createdAt, updatedAt, trashedAt, locked?.toModel(), deletedAt, revision,
)

fun Attachment.toFfi() = com.example.opennotes.ffi.Attachment(
    id, noteId, mimeType, fileName, byteSize, sha256, width, height, createdAt, deletedAt, encrypted,
)

fun com.example.opennotes.ffi.Attachment.toModel() =
    Attachment(id, noteId, mimeType, fileName, byteSize, sha256, width, height, createdAt, deletedAt, encrypted)

fun DateFilter.toFfi(): FfiDateFilter = when (this) {
    DateFilter.Today -> FfiDateFilter.TODAY
    DateFilter.Last7Days -> FfiDateFilter.LAST7_DAYS
    DateFilter.Last30Days -> FfiDateFilter.LAST30_DAYS
    DateFilter.LastYear -> FfiDateFilter.LAST_YEAR
}

fun FfiDateFilter.toModel(): DateFilter = when (this) {
    FfiDateFilter.TODAY -> DateFilter.Today
    FfiDateFilter.LAST7_DAYS -> DateFilter.Last7Days
    FfiDateFilter.LAST30_DAYS -> DateFilter.Last30Days
    FfiDateFilter.LAST_YEAR -> DateFilter.LastYear
}

fun SmartFilter.toFfi() = com.example.opennotes.ffi.SmartFilter(
    tags = tags,
    tagMatch = if (tagMatch == TagMatch.All) FfiTagMatch.ALL else FfiTagMatch.ANY,
    edited = edited?.toFfi(),
    created = created?.toFfi(),
    hasChecklist = hasChecklist,
    hasAttachments = hasAttachments,
    pinned = pinned,
    hasMentions = hasMentions,
    folderIds = folderIds,
)

fun com.example.opennotes.ffi.SmartFilter.toModel() = SmartFilter(
    tags = tags,
    tagMatch = if (tagMatch == FfiTagMatch.ALL) TagMatch.All else TagMatch.Any,
    edited = edited?.toModel(),
    created = created?.toModel(),
    hasChecklist = hasChecklist,
    hasAttachments = hasAttachments,
    pinned = pinned,
    hasMentions = hasMentions,
    folderIds = folderIds,
)

fun SmartFilter.Candidate.toFfi() = FfiFilterCandidate(
    folderId, tags.toList(), createdAt, updatedAt, hasChecklist, hasAttachments, pinned, hasMentions,
)

fun SmartFolder.toFfi() =
    com.example.opennotes.ffi.SmartFolder(id, name, filter.toFfi(), createdAt, updatedAt, deletedAt, revision)

fun com.example.opennotes.ffi.SmartFolder.toModel() =
    SmartFolder(id, name, filter.toModel(), createdAt, updatedAt, deletedAt, revision)

fun BackupManifest.toFfi() = com.example.opennotes.ffi.BackupManifest(format, version, exportedAt, noteCount, app)

fun com.example.opennotes.ffi.BackupManifest.toModel() = BackupManifest(format, version, exportedAt, noteCount, app)
