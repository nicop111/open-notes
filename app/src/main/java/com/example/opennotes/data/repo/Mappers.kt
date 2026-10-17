package com.example.opennotes.data.repo

import com.example.opennotes.core.model.Attachment
import com.example.opennotes.core.model.Folder
import com.example.opennotes.core.model.Note
import com.example.opennotes.core.model.NoteCodec
import com.example.opennotes.core.model.NoteDocument
import com.example.opennotes.data.db.AttachmentEntity
import com.example.opennotes.data.db.FolderEntity
import com.example.opennotes.data.db.NoteEntity

fun FolderEntity.toModel() = Folder(id, name, parentId, sortOrder, createdAt, updatedAt, deletedAt, revision)

fun Folder.toEntity(syncedRevision: Long = 0) =
    FolderEntity(id, name, parentId, sortOrder, createdAt, updatedAt, deletedAt, revision, syncedRevision)

fun NoteEntity.toModel() = Note(
    id = id,
    folderId = folderId,
    document = if (deletedAt != null) NoteDocument() else NoteCodec.decode(content),
    pinned = pinned,
    createdAt = createdAt,
    updatedAt = updatedAt,
    trashedAt = trashedAt,
    deletedAt = deletedAt,
    revision = revision,
)

fun AttachmentEntity.toModel() =
    Attachment(id, noteId, mimeType, fileName, byteSize, sha256, width, height, createdAt, deletedAt)

fun Attachment.toEntity() = AttachmentEntity(
    id, noteId, mimeType, fileName, byteSize, sha256, width, height, createdAt, deletedAt,
)
