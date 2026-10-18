package com.example.opennotes.core.model

import kotlinx.serialization.Serializable

/*
 * Platform independent entities. Every entity follows the same rules so that it can be
 * synced later without schema changes:
 *  - ids are random UUIDs created on the device,
 *  - timestamps are Unix epoch milliseconds (UTC),
 *  - nothing is hard deleted while it may still exist on another device; instead
 *    [deletedAt] is set and the content is cleared (a "tombstone"),
 *  - [revision] is incremented locally on every change and lets a sync engine detect
 *    which records changed since the last sync.
 */

@Serializable
data class Folder(
    val id: String = newId(),
    val name: String,
    val parentId: String? = null,
    val sortOrder: Int = 0,
    val createdAt: Long,
    val updatedAt: Long,
    val deletedAt: Long? = null,
    val revision: Long = 0,
)

@Serializable
data class Note(
    val id: String = newId(),
    val folderId: String?,
    val document: NoteDocument,
    val pinned: Boolean = false,
    val createdAt: Long,
    val updatedAt: Long,
    /** Set while the note is in "Recently Deleted". */
    val trashedAt: Long? = null,
    /** Set for locked notes; [document] is then empty and the content lives here encrypted. */
    val locked: LockedContent? = null,
    val deletedAt: Long? = null,
    val revision: Long = 0,
) {
    val title: String get() = locked?.title ?: document.title

    /** Last-writer-wins merge rule used for imports (and, initially, for sync). */
    fun isNewerThan(other: Note): Boolean =
        updatedAt > other.updatedAt || (updatedAt == other.updatedAt && revision > other.revision)
}

@Serializable
data class Attachment(
    val id: String = newId(),
    val noteId: String,
    val mimeType: String,
    val fileName: String,
    val byteSize: Long,
    /** Hex SHA-256 of the content, for de-duplication and integrity checks. */
    val sha256: String,
    val width: Int? = null,
    val height: Int? = null,
    val createdAt: Long,
    val deletedAt: Long? = null,
    /** The bytes are encrypted with the key of the (locked) note, see spec/CRYPTO.md. */
    val encrypted: Boolean = false,
)
