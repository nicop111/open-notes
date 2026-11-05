package com.example.opennotes.data.repo

import androidx.room.withTransaction
import com.example.opennotes.core.model.AttachmentBlock
import com.example.opennotes.core.model.DividerBlock
import com.example.opennotes.core.model.LockedContent
import com.example.opennotes.core.model.NoteCodec
import com.example.opennotes.data.crypto.NoteCrypto
import com.example.opennotes.core.model.NoteDocument
import com.example.opennotes.core.model.TableBlock
import com.example.opennotes.core.model.TextBlock
import com.example.opennotes.core.model.UnknownBlock
import com.example.opennotes.core.model.newId
import com.example.opennotes.data.db.AppDatabase
import com.example.opennotes.data.db.FolderEntity
import com.example.opennotes.data.db.FolderWithCount
import com.example.opennotes.data.db.NoteEntity
import com.example.opennotes.data.db.NoteSummary
import com.example.opennotes.data.db.SearchResult
import com.example.opennotes.data.db.TagWithCount
import com.example.opennotes.core.model.SmartFilter
import com.example.opennotes.core.model.SmartFolder
import kotlinx.coroutines.flow.Flow
import com.example.opennotes.core.model.folderSubtree
import com.example.opennotes.core.model.reorderFolders
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.flowOf
import java.util.concurrent.TimeUnit
import com.example.opennotes.ffi.listKeyAll
import com.example.opennotes.ffi.listKeyFolder
import com.example.opennotes.ffi.listKeyNotes
import com.example.opennotes.ffi.listKeySmartFolder
import com.example.opennotes.ffi.listKeyTag
import com.example.opennotes.ffi.listKeyTrash

data class SmartFolderWithCount(val folder: SmartFolder, val noteCount: Int)

/** Which notes a list shows. */
sealed interface NoteFilter {
    data object All : NoteFilter
    /** [folderId] null is the default "Notes" folder. */
    data class InFolder(val folderId: String?) : NoteFilter
    data class WithTag(val tag: String) : NoteFilter
    data object Trash : NoteFilter
    data class Smart(val smartFolderId: String) : NoteFilter

    /** Key of this list's sort and group in the synced settings (spec/FORMAT.md "Settings"). */
    val listKey: String
        get() = when (this) {
            All -> listKeyAll()
            Trash -> listKeyTrash()
            is InFolder -> folderId?.let { listKeyFolder(it) } ?: listKeyNotes()
            is WithTag -> listKeyTag(tag)
            is Smart -> listKeySmartFolder(smartFolderId)
        }
}

/**
 * Single entry point for reading and writing notes and folders. All writes go through here so
 * that derived columns, revisions and timestamps stay consistent – which is what a sync engine
 * will rely on later.
 */
/** A note locked with the per-note lock of older app versions; see [NotesRepository.convertLegacyLockedNotes]. */
class LegacyLockedNoteException : Exception("This note was locked with an older version of the app")

class NotesRepository(
    private val db: AppDatabase,
    private val attachments: AttachmentStore,
    private val clock: () -> Long = System::currentTimeMillis,
) {
    private val folders = db.folderDao()
    private val notes = db.noteDao()
    private val tags = db.tagDao()
    private val smartFolders = db.smartFolderDao()
    private val attachmentDao = db.attachmentDao()

    // region Folders

    fun observeFolders(): Flow<List<FolderWithCount>> = folders.observeFolders()
    fun observeDefaultFolderCount(): Flow<Int> = notes.observeDefaultFolderCount()
    fun observeAllCount(): Flow<Int> = notes.observeAllCount()
    fun observeTrashCount(): Flow<Int> = notes.observeTrashCount()
    fun observeTags(): Flow<List<TagWithCount>> = tags.observeTags()

    suspend fun getFolder(id: String): FolderEntity? = folders.get(id)

    suspend fun createFolder(name: String, parentId: String? = null): String {
        val now = clock()
        val id = newId()
        folders.upsert(
            FolderEntity(
                id = id,
                name = name.trim(),
                parentId = parentId,
                sortOrder = folders.maxSortOrder() + 1,
                createdAt = now,
                updatedAt = now,
                deletedAt = null,
                revision = 1,
            ),
        )
        return id
    }

    suspend fun renameFolder(id: String, name: String) {
        val folder = folders.get(id) ?: return
        folders.upsert(folder.copy(name = name.trim(), updatedAt = clock(), revision = folder.revision + 1))
    }

    suspend fun moveFolder(id: String, parentId: String?) {
        val folder = folders.get(id) ?: return
        if (parentId == id || (parentId != null && isDescendant(parentId, id))) return
        folders.upsert(folder.copy(parentId = parentId, updatedAt = clock(), revision = folder.revision + 1))
    }

    /** Moves a folder to position [to] among the folders with the same parent (display order). */
    suspend fun reorderFolder(id: String, to: Int) = db.withTransaction {
        val folder = folders.get(id) ?: return@withTransaction
        val siblings = folders.getAll()
            .filter { it.parentId == folder.parentId }
            .sortedWith(compareBy<FolderEntity> { it.sortOrder }.thenBy(String.CASE_INSENSITIVE_ORDER) { it.name })
        val now = clock()
        for ((fid, order) in reorderFolders(siblings.map { it.id to it.sortOrder }, id, to)) {
            val f = siblings.first { it.id == fid }
            folders.upsert(f.copy(sortOrder = order, updatedAt = now, revision = f.revision + 1))
        }
    }

    private suspend fun isDescendant(candidate: String, ancestor: String): Boolean {
        var current = folders.get(candidate)?.parentId
        while (current != null) {
            if (current == ancestor) return true
            current = folders.get(current)?.parentId
        }
        return false
    }

    /** Like Apple Notes: deleting a folder moves its notes (and those of subfolders) to Recently Deleted. */
    suspend fun deleteFolder(id: String) = db.withTransaction {
        val now = clock()
        val all = folders.getAll()
        val toDelete = mutableSetOf(id)
        var changed = true
        while (changed) {
            changed = false
            for (f in all) if (f.parentId in toDelete && toDelete.add(f.id)) changed = true
        }
        for (folderId in toDelete) {
            for (noteId in notes.idsInFolder(folderId)) {
                val note = notes.get(noteId) ?: continue
                notes.upsert(
                    note.copy(
                        folderId = null,
                        trashedAt = note.trashedAt ?: now,
                        updatedAt = now,
                        revision = note.revision + 1,
                    ),
                )
            }
            val folder = folders.get(folderId) ?: continue
            folders.upsert(folder.copy(deletedAt = now, updatedAt = now, revision = folder.revision + 1))
        }
    }

    // endregion

    // region Notes

    @OptIn(ExperimentalCoroutinesApi::class)
    fun observeNotes(filter: NoteFilter, includeSubfolders: Boolean = true): Flow<List<NoteSummary>> = when (filter) {
        NoteFilter.All -> notes.observeAll()
        // A folder shows its own notes and (by default) those of all its subfolders.
        is NoteFilter.InFolder -> if (filter.folderId == null || !includeSubfolders) {
            notes.observeInFolder(filter.folderId)
        } else {
            folders.observeFolders()
                .map { all -> folderSubtree(filter.folderId, all.associate { it.id to it.parentId }) }
                .distinctUntilChanged()
                .flatMapLatest { ids -> notes.observeInFolders(ids.toList()) }
        }
        is NoteFilter.WithTag -> notes.observeWithTag(filter.tag)
        NoteFilter.Trash -> notes.observeTrash()
        is NoteFilter.Smart -> combine(
            smartFolders.observe(filter.smartFolderId),
            notes.observeAll(),
            tags.observeAllNoteTags(),
            folders.observeFolders(),
        ) { folder, all, noteTags, allFolders ->
            if (folder == null || folder.deletedAt != null) emptyList()
            else applySmartFilter(folder.toModel().filter, all, noteTags, allFolders.associate { it.id to it.parentId })
        }
    }

    // region Smart folders

    fun observeSmartFolders(): Flow<List<SmartFolderWithCount>> = combine(
        smartFolders.observeAll(),
        notes.observeAll(),
        tags.observeAllNoteTags(),
        folders.observeFolders(),
    ) { smart, all, noteTags, allFolders ->
        val parents = allFolders.associate { it.id to it.parentId }
        smart.map { entity ->
            val folder = entity.toModel()
            SmartFolderWithCount(folder, applySmartFilter(folder.filter, all, noteTags, parents).size)
        }
    }

    suspend fun getSmartFolder(id: String): SmartFolder? = smartFolders.get(id)?.toModel()

    suspend fun saveSmartFolder(id: String?, name: String, filter: SmartFilter): String {
        val now = clock()
        val existing = id?.let { smartFolders.get(it) }?.toModel()
        val folder = existing?.copy(name = name.trim(), filter = filter, updatedAt = now, revision = existing.revision + 1)
            ?: SmartFolder(name = name.trim(), filter = filter, createdAt = now, updatedAt = now, revision = 1)
        smartFolders.upsert(folder.toEntity())
        return folder.id
    }

    suspend fun deleteSmartFolder(id: String) {
        val folder = smartFolders.get(id)?.toModel() ?: return
        val now = clock()
        smartFolders.upsert(folder.copy(deletedAt = now, updatedAt = now, revision = folder.revision + 1).toEntity())
    }

    private fun applySmartFilter(
        filter: SmartFilter,
        all: List<NoteSummary>,
        noteTags: List<com.example.opennotes.data.db.NoteTagEntity>,
        parents: Map<String, String?>,
    ): List<NoteSummary> {
        val tagsByNote = noteTags.groupBy({ it.noteId }, { it.tag })
        val now = clock()
        // Selecting a folder also selects its subfolders.
        val effective = if (filter.folderIds.isEmpty()) filter else {
            filter.copy(folderIds = filter.folderIds.flatMap { id -> if (id.isEmpty()) listOf(id) else folderSubtree(id, parents) }.distinct())
        }
        return all.filter { note ->
            effective.matches(
                SmartFilter.Candidate(
                    folderId = note.folderId,
                    tags = tagsByNote[note.id].orEmpty().toSet(),
                    createdAt = note.createdAt,
                    updatedAt = note.updatedAt,
                    hasChecklist = note.checklistTotal > 0,
                    hasAttachments = note.firstAttachmentId != null,
                    pinned = note.pinned,
                    hasMentions = note.hasMentions,
                ),
                now,
            )
        }
    }

    // endregion

    fun search(query: String): Flow<List<SearchResult>> {
        val match = ftsQuery(query) ?: return flowOf(emptyList())
        return notes.search(match)
    }

    fun observeNote(id: String): Flow<NoteEntity?> = notes.observe(id)

    suspend fun getNote(id: String): NoteEntity? = notes.get(id)

    /** The note's document. Throws [LegacyLockedNoteException] for notes still locked by an old version. */
    suspend fun getDocument(id: String): NoteDocument? = notes.get(id)?.let { documentOf(it) }

    private fun documentOf(entity: NoteEntity): NoteDocument {
        if (entity.locked != null) throw LegacyLockedNoteException()
        return NoteCodec.decode(entity.content)
    }

    suspend fun createNote(folderId: String?, document: NoteDocument = NoteDocument.new()): String {
        val now = clock()
        val id = newId()
        db.withTransaction {
            notes.upsert(derive(blankEntity(id, folderId, now), document))
            tags.replace(id, document.tags())
        }
        return id
    }

    /** Saves new content. Does nothing if the content did not change. */
    suspend fun saveDocument(id: String, document: NoteDocument) = db.withTransaction {
        val existing = notes.get(id) ?: return@withTransaction
        if (existing.locked != null) throw LegacyLockedNoteException()
        val updated = derive(existing, document)
        if (updated.content == existing.content) return@withTransaction
        notes.upsert(updated.copy(updatedAt = clock(), revision = existing.revision + 1))
        tags.replace(id, document.tags())
    }

    // region Notes locked by older versions

    /** Number of notes still locked with the old per-note lock. */
    suspend fun legacyLockedCount(): Int = notes.lockedNotes().size

    /**
     * Converts notes locked with the old per-note lock into normal notes (all data is encrypted
     * now anyway). Returns how many were converted; throws [WrongPasswordException] if the
     * password does not open them.
     */
    suspend fun convertLegacyLockedNotes(password: String): Int = db.withTransaction {
        val crypto = NoteCrypto()
        var converted = 0
        for (note in notes.lockedNotes()) {
            val params = note.lockedContent() ?: continue
            val document = crypto.decrypt(params, password)
            for (attachment in attachmentDao.forNote(note.id)) {
                if (!attachment.encrypted) continue
                val stored = attachments.readBytes(attachment.id) ?: continue
                attachments.writeBytes(attachment.id, crypto.decryptBytes(stored, password, params))
                attachmentDao.upsert(attachment.copy(encrypted = false, revision = attachment.revision + 1))
            }
            notes.upsert(derive(note.copy(locked = null), document).copy(revision = note.revision + 1))
            tags.replace(note.id, document.tags())
            converted++
        }
        converted
    }

    /** Plain bytes of an attachment. */
    suspend fun attachmentBytes(id: String): ByteArray? = attachments.readBytes(id)

    // endregion

    suspend fun setPinned(id: String, pinned: Boolean) = update(id, touch = false) { it.copy(pinned = pinned) }

    suspend fun moveToFolder(id: String, folderId: String?) =
        update(id, touch = false) { it.copy(folderId = folderId, trashedAt = null) }

    suspend fun trash(id: String) = update(id, touch = false) { it.copy(trashedAt = clock()) }

    suspend fun restore(id: String) = db.withTransaction {
        val note = notes.get(id) ?: return@withTransaction
        // Restore into the original folder unless it was deleted meanwhile.
        val folderAlive = note.folderId?.let { folders.get(it)?.deletedAt == null } ?: true
        notes.upsert(
            note.copy(
                trashedAt = null,
                folderId = if (folderAlive) note.folderId else null,
                revision = note.revision + 1,
            ),
        )
    }

    /** Attachments the open editors show: the sweep leaves them alone. */
    private val held = java.util.Collections.synchronizedSet(mutableSetOf<String>())

    fun holdAttachments(ids: Collection<String>) { held.addAll(ids) }

    fun releaseAttachments(ids: Collection<String>) { held.removeAll(ids.toSet()) }

    /**
     * Deletes those of [ids] no note (also one in Recently Deleted) refers to – a synced
     * tombstone, so the server drops the blob. With [keepBytes] the file stays for undo: an
     * image removed, cropped or drawn on while the note is open (FORMAT.md "Attachment",
     * decision 0015). Nothing while legacy locked notes exist: their references can't be read.
     */
    suspend fun deleteUnusedAttachments(ids: Collection<String>, keepBytes: Boolean = false): Int {
        if (notes.countLegacyLocked() > 0) return 0
        var deleted = 0
        for (id in ids.toSet()) {
            if (attachmentDao.get(id)?.deletedAt != null || isAttachmentUsed(id)) continue
            attachments.delete(id, keepBytes)
            deleted++
        }
        return deleted
    }

    /**
     * Undo brought back images whose attachments were deleted meanwhile (bytes kept for undo):
     * attachments are immutable and the server dropped the blob, so each comes back as a new
     * attachment of [noteId] with the same bytes. [revived] maps deleted ids to their copies
     * while the note is open, so undoing back and forth doesn't copy again. Returns the ids to
     * replace in the document (empty if nothing needed reviving).
     */
    suspend fun reviveAttachments(noteId: String, document: NoteDocument, revived: MutableMap<String, String>): Map<String, String> {
        val replace = mutableMapOf<String, String>()
        for (id in document.blocks.filterIsInstance<AttachmentBlock>().map { it.attachmentId }.toSet()) {
            val old = attachmentDao.get(id) ?: continue
            if (old.deletedAt == null) continue
            val copy = revived[id]?.takeIf { attachmentDao.get(it)?.deletedAt == null }
                ?: run {
                    val bytes = attachments.readBytes(id) ?: return@run null
                    attachments.save(noteId, bytes, old.mimeType, old.width, old.height).id
                }
                ?: continue
            revived[id] = copy
            replace[id] = copy
        }
        return replace
    }

    /** Removes the files kept for undo of deleted attachments: those among [ids], or all. */
    suspend fun forgetDeletedAttachmentBytes(ids: Collection<String>? = null) {
        val keep = ids?.toSet()
        for (id in attachmentDao.deletedIds()) {
            if (keep == null || id in keep) attachments.deleteBytes(id)
        }
    }

    /**
     * Deletes attachments no note refers to that were left behind (versions before decision
     * 0015, or the app ended before a save): those of notes on this device, older than a day (a
     * note referring to one may still be on its way) and not shown by an open editor. Run after
     * a complete sync pass.
     */
    suspend fun sweepUnusedAttachments(): Int {
        val candidates = attachmentDao.liveIdsWithNoteCreatedBefore(clock() - TimeUnit.DAYS.toMillis(1))
        val keep = synchronized(held) { held.toSet() }
        return deleteUnusedAttachments(candidates.filter { it !in keep })
    }

    /** Whether a note (also one in Recently Deleted) refers to the attachment; copies of a note share them. */
    suspend fun isAttachmentUsed(attachmentId: String): Boolean =
        notes.countContaining("\"attachmentId\":\"$attachmentId\"") > 0

    suspend fun duplicate(id: String): String? {
        val doc = getDocument(id) ?: return null
        val folderId = notes.get(id)?.folderId
        // Fresh block ids so the copy is independent for future merging.
        val copy = doc.copy(blocks = doc.blocks.map { block ->
            when (block) {
                is TextBlock -> block.copy(id = newId())
                is TableBlock -> block.copy(id = newId())
                is AttachmentBlock -> block.copy(id = newId())
                is DividerBlock -> block.copy(id = newId())
                is UnknownBlock -> block
            }
        })
        return createNote(folderId, copy)
    }

    /**
     * Permanently deletes a note. It becomes a tombstone (content wiped) so the deletion can be
     * propagated to other devices. Its images and files go too, unless another note (e.g. a
     * copy) still refers to them.
     */
    suspend fun deletePermanently(id: String) = db.withTransaction {
        val note = notes.get(id) ?: return@withTransaction
        val now = clock()
        // Owned by the note, or (in a copy) by the note it was copied from.
        val attachmentIds = attachmentDao.forNote(id).map { it.id } +
            if (note.locked == null && note.deletedAt == null) {
                NoteCodec.decode(note.content).blocks.filterIsInstance<AttachmentBlock>().map { it.attachmentId }
            } else {
                emptyList()
            }
        // With sync set up a LAN peer may have it although the server never saw it (decision 0021).
        if (note.syncedRevision == 0L && db.syncDao().account() == null) {
            // Never left this device: nothing to propagate.
            notes.hardDelete(id)
        } else {
            notes.upsert(
                derive(note.copy(locked = null), NoteDocument()).copy(deletedAt = now, updatedAt = now, revision = note.revision + 1),
            )
        }
        tags.clear(id)
        deleteUnusedAttachments(attachmentIds)
    }

    /** Writes a note record as-is (used by backup import and, later, sync). */
    suspend fun importNote(note: com.example.opennotes.core.model.Note) = db.withTransaction {
        val existing = notes.get(note.id)
        val base = blankEntity(note.id, note.folderId, note.createdAt)
        val derived = note.locked?.let { deriveLocked(base, it) } ?: derive(base, note.document) // legacy backups
        val entity = derived.copy(
            pinned = note.pinned,
            updatedAt = note.updatedAt,
            trashedAt = note.trashedAt,
            deletedAt = note.deletedAt,
            revision = maxOf(note.revision, (existing?.revision ?: 0) + 1),
            syncedRevision = existing?.syncedRevision ?: 0,
        )
        notes.upsert(entity)
        if (note.deletedAt == null && note.locked == null) tags.replace(note.id, note.document.tags()) else tags.clear(note.id)
    }

    /** Removes a note that was created but never written to. */
    suspend fun discardIfEmpty(id: String): Boolean {
        val entity = notes.get(id) ?: return false
        if (entity.locked != null) return false
        val doc = NoteCodec.decode(entity.content)
        if (!doc.isEmpty()) return false
        deletePermanently(id)
        return true
    }

    suspend fun emptyTrash() {
        for (id in notes.allTrashed()) deletePermanently(id)
    }

    /** Apple Notes keeps deleted notes for 30 days. */
    suspend fun purgeExpiredTrash() {
        val cutoff = clock() - TimeUnit.DAYS.toMillis(TRASH_RETENTION_DAYS)
        for (id in notes.trashedBefore(cutoff)) deletePermanently(id)
    }

    private suspend fun update(id: String, touch: Boolean, transform: (NoteEntity) -> NoteEntity) {
        db.withTransaction {
            val note = notes.get(id) ?: return@withTransaction
            val now = clock()
            notes.upsert(transform(note).copy(updatedAt = if (touch) now else note.updatedAt, revision = note.revision + 1))
        }
    }

    // endregion

    companion object {
        const val TRASH_RETENTION_DAYS = 30L

        private fun blankEntity(id: String, folderId: String?, now: Long) = NoteEntity(
            id = id, folderId = folderId, content = "", title = "", preview = "", plainText = "",
            firstAttachmentId = null, checklistDone = 0, checklistTotal = 0, pinned = false,
            createdAt = now, updatedAt = now, trashedAt = null, deletedAt = null, revision = 1,
        )

        internal fun derive(entity: NoteEntity, document: NoteDocument): NoteEntity {
            val (done, total) = document.checklistProgress()
            return entity.copy(
                content = NoteCodec.encode(document),
                title = document.title,
                preview = document.previewText(),
                plainText = document.plainText(),
                firstAttachmentId = document.blocks.filterIsInstance<AttachmentBlock>().firstOrNull()?.attachmentId,
                checklistDone = done,
                checklistTotal = total,
                hasMentions = document.mentions().isNotEmpty(),
            )
        }

        /** Notes locked by older versions only expose their title. */
        internal fun deriveLocked(entity: NoteEntity, locked: LockedContent) = entity.copy(
            content = NoteCodec.encode(NoteDocument()),
            title = locked.title,
            preview = "",
            plainText = "",
            firstAttachmentId = null,
            checklistDone = 0,
            checklistTotal = 0,
            hasMentions = false,
            locked = locked.toJson(),
        )

        /** Turns user input into an FTS prefix query: every word must match the start of a word. */
        internal fun ftsQuery(query: String): String? {
            val terms = query.split(Regex("""[^\p{L}\p{N}]+""")).filter { it.isNotBlank() }
            if (terms.isEmpty()) return null
            return terms.joinToString(" ") { it.lowercase() + "*" }
        }
    }
}
