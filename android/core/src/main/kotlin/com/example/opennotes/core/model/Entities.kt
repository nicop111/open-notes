package com.example.opennotes.core.model

import com.example.opennotes.ffi.recordIsNewer

/*
 * Platform independent entities (spec/FORMAT.md, "Records"). Every entity follows the same
 * rules so that it can be synced later without schema changes:
 *  - ids are random UUIDs created on the device,
 *  - timestamps are Unix epoch milliseconds (UTC),
 *  - nothing is hard deleted while it may still exist on another device; instead
 *    [deletedAt] is set and the content is cleared (a "tombstone"),
 *  - [revision] is incremented locally on every change and lets a sync engine detect
 *    which records changed since the last sync.
 */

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

data class Note(
    val id: String = newId(),
    val folderId: String?,
    val document: NoteDocument,
    val pinned: Boolean = false,
    val createdAt: Long,
    val updatedAt: Long,
    /** Set while the note is in "Recently Deleted". */
    val trashedAt: Long? = null,
    /** Legacy locked note; [document] is then empty and the content lives here encrypted. */
    val locked: LockedContent? = null,
    val deletedAt: Long? = null,
    val revision: Long = 0,
) {
    val title: String get() = locked?.title ?: document.title

    /** Last-writer-wins merge rule used for imports (and, initially, for sync). */
    fun isNewerThan(other: Note): Boolean = recordIsNewer(updatedAt, revision, other.updatedAt, other.revision)
}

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
    /** Legacy: the bytes were encrypted with the key of a locked note, see spec/CRYPTO.md. */
    val encrypted: Boolean = false,
)
