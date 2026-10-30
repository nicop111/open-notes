package com.example.opennotes.data.repo

import com.example.opennotes.core.model.Attachment
import com.example.opennotes.core.model.Folder
import com.example.opennotes.core.model.LockedContent
import com.example.opennotes.core.model.Note
import com.example.opennotes.core.model.NoteCodec
import com.example.opennotes.core.model.NoteDocument
import com.example.opennotes.core.model.SmartFilter
import com.example.opennotes.core.model.SmartFolder
import com.example.opennotes.data.db.AttachmentEntity
import com.example.opennotes.data.db.ClipEntity
import com.example.opennotes.data.db.SettingsEntity
import com.example.opennotes.ffi.Clip
import com.example.opennotes.ffi.ClipFile
import org.json.JSONObject
import com.example.opennotes.ffi.Settings
import com.example.opennotes.ffi.decodeSettings
import com.example.opennotes.ffi.encodeSettings
import com.example.opennotes.data.db.FolderEntity
import com.example.opennotes.data.db.NoteEntity
import com.example.opennotes.data.db.SmartFolderEntity

fun FolderEntity.toModel() = Folder(id, name, parentId, sortOrder, createdAt, updatedAt, deletedAt, revision)

fun Folder.toEntity(syncedRevision: Long = 0) =
    FolderEntity(id, name, parentId, sortOrder, createdAt, updatedAt, deletedAt, revision, syncedRevision)

fun NoteEntity.lockedContent(): LockedContent? = locked?.let { LockedContent.fromJson(it) }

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
    id, name, SmartFilter.fromJson(filter), createdAt, updatedAt, deletedAt, revision,
)

fun SmartFolder.toEntity() = SmartFolderEntity(
    id, name, filter.toJson(), createdAt, updatedAt, deletedAt, revision,
)

fun ClipEntity.toFfi() = Clip(id, text, file?.let(::decodeClipFile), createdAt, updatedAt, expiresAt, deletedAt, revision)

fun Clip.toEntity(syncedRevision: Long = 0) =
    ClipEntity(id, text, createdAt, updatedAt, expiresAt, deletedAt, revision, syncedRevision, file?.let(::encodeClipFile))

/** A clip's `file` as stored in the `clips.file` column (FORMAT.md JSON). */
fun encodeClipFile(file: ClipFile): String = JSONObject().apply {
    put("fileName", file.fileName)
    put("mimeType", file.mimeType)
    put("byteSize", file.byteSize)
    put("sha256", file.sha256)
    file.width?.let { put("width", it) }
    file.height?.let { put("height", it) }
}.toString()

fun decodeClipFile(json: String): ClipFile? = runCatching {
    val o = JSONObject(json)
    ClipFile(
        fileName = o.getString("fileName"),
        mimeType = o.getString("mimeType"),
        byteSize = o.getLong("byteSize"),
        sha256 = o.getString("sha256"),
        width = if (o.has("width") && !o.isNull("width")) o.getInt("width") else null,
        height = if (o.has("height") && !o.isNull("height")) o.getInt("height") else null,
    )
}.getOrNull()

/** The stored JSON with the row's revision (the row is authoritative). */
fun SettingsEntity.toFfi(): Settings = decodeSettings(content).copy(revision = revision)

fun Settings.toEntity(syncedRevision: Long = 0) =
    SettingsEntity(SETTINGS_ID, encodeSettings(this), revision, syncedRevision)

const val SETTINGS_ID = "settings"
