package com.example.opennotes.data.repo

import com.example.opennotes.core.model.Attachment
import com.example.opennotes.core.model.Folder
import com.example.opennotes.core.model.LockedContent
import com.example.opennotes.core.model.Note
import com.example.opennotes.core.model.NoteCodec
import com.example.opennotes.core.model.NoteDocument
import com.example.opennotes.core.model.NoteJson
import com.example.opennotes.core.model.SmartFilter
import com.example.opennotes.core.model.SmartFolder
import com.example.opennotes.data.db.AttachmentEntity
import com.example.opennotes.data.db.FolderEntity
import com.example.opennotes.data.db.NoteEntity
import com.example.opennotes.data.db.SmartFolderEntity

fun FolderEntity.toModel() = Folder(id, name, parentId, sortOrder, createdAt, updatedAt, deletedAt, revision)

fun Folder.toEntity(syncedRevision: Long = 0) =
    FolderEntity(id, name, parentId, sortOrder, createdAt, updatedAt, deletedAt, revision, syncedRevision)

fun NoteEntity.lockedContent(): LockedContent? = locked?.let { NoteJson.decodeFromString(LockedContent.serializer(), it) }

fun NoteEntity.toModel() = Note(
    id = id,
    folderId = folderId,
    document = if (deletedAt != null || locked != null) NoteDocument() else NoteCodec.decode(content),
    locked = lockedContent(),
    pinned = pinned,
    createdAt = createdAt,
    updatedAt = updatedAt,
    trashedAt = trashedAt,
    deletedAt = deletedAt,
    revision = revision,
)

fun AttachmentEntity.toModel() =
    Attachment(id, noteId, mimeType, fileName, byteSize, sha256, width, height, createdAt, deletedAt, encrypted)

fun Attachment.toEntity() = AttachmentEntity(
    id, noteId, mimeType, fileName, byteSize, sha256, width, height, createdAt, deletedAt, encrypted = encrypted,
)

fun SmartFolderEntity.toModel() = SmartFolder(
    id, name, NoteJson.decodeFromString(SmartFilter.serializer(), filter), createdAt, updatedAt, deletedAt, revision,
)

fun SmartFolder.toEntity() = SmartFolderEntity(
    id, name, NoteJson.encodeToString(SmartFilter.serializer(), filter), createdAt, updatedAt, deletedAt, revision,
)
