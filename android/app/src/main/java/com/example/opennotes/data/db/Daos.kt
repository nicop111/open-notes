package com.example.opennotes.data.db

import androidx.room.Dao
import androidx.room.Insert
import androidx.room.OnConflictStrategy
import androidx.room.Query
import androidx.room.Transaction
import androidx.room.Upsert
import kotlinx.coroutines.flow.Flow

private const val SUMMARY_COLUMNS =
    "n.id, n.folderId, n.title, n.preview, n.firstAttachmentId, n.checklistDone, n.checklistTotal, " +
        "n.pinned, n.createdAt, n.updatedAt, n.trashedAt, (n.locked IS NOT NULL) AS isLocked, n.hasMentions"

@Dao
interface FolderDao {
    @Query(
        """
        SELECT f.id, f.name, f.parentId, f.sortOrder,
          (SELECT COUNT(*) FROM notes n WHERE n.folderId = f.id AND n.trashedAt IS NULL AND n.deletedAt IS NULL) AS noteCount
        FROM folders f WHERE f.deletedAt IS NULL
        ORDER BY f.sortOrder, f.name COLLATE NOCASE
        """,
    )
    fun observeFolders(): Flow<List<FolderWithCount>>

    @Query("SELECT * FROM folders WHERE id = :id")
    suspend fun get(id: String): FolderEntity?

    @Query("SELECT * FROM folders WHERE deletedAt IS NULL")
    suspend fun getAll(): List<FolderEntity>

    @Query("SELECT * FROM folders")
    suspend fun getAllIncludingDeleted(): List<FolderEntity>

    @Upsert
    suspend fun upsert(folder: FolderEntity)

    @Query("SELECT COALESCE(MAX(sortOrder), 0) FROM folders")
    suspend fun maxSortOrder(): Int
}

@Dao
interface NoteDao {
    @Query("SELECT * FROM notes WHERE id = :id")
    suspend fun get(id: String): NoteEntity?

    /** Notes (also in Recently Deleted) whose document contains [text]. */
    @Query("SELECT COUNT(*) FROM notes WHERE deletedAt IS NULL AND content LIKE '%' || :text || '%'")
    suspend fun countContaining(text: String): Int

    /** Notes still locked with the per-note lock of older app versions (their references can't be read). */
    @Query("SELECT COUNT(*) FROM notes WHERE locked IS NOT NULL AND deletedAt IS NULL")
    suspend fun countLegacyLocked(): Int

    @Query("SELECT * FROM notes WHERE id = :id")
    fun observe(id: String): Flow<NoteEntity?>

    @Query("SELECT * FROM notes")
    suspend fun getAllIncludingDeleted(): List<NoteEntity>

    @Query("SELECT $SUMMARY_COLUMNS FROM notes n WHERE n.trashedAt IS NULL AND n.deletedAt IS NULL")
    fun observeAll(): Flow<List<NoteSummary>>

    @Query(
        "SELECT $SUMMARY_COLUMNS FROM notes n WHERE n.trashedAt IS NULL AND n.deletedAt IS NULL " +
            "AND ((:folderId IS NULL AND n.folderId IS NULL) OR n.folderId = :folderId)",
    )
    fun observeInFolder(folderId: String?): Flow<List<NoteSummary>>

    @Query(
        "SELECT $SUMMARY_COLUMNS FROM notes n WHERE n.trashedAt IS NULL AND n.deletedAt IS NULL " +
            "AND n.folderId IN (:folderIds)",
    )
    fun observeInFolders(folderIds: List<String>): Flow<List<NoteSummary>>

    @Query("SELECT $SUMMARY_COLUMNS FROM notes n WHERE n.trashedAt IS NOT NULL AND n.deletedAt IS NULL")
    fun observeTrash(): Flow<List<NoteSummary>>

    @Query(
        "SELECT $SUMMARY_COLUMNS FROM notes n JOIN note_tags t ON t.noteId = n.id " +
            "WHERE t.tag = :tag AND n.trashedAt IS NULL AND n.deletedAt IS NULL",
    )
    fun observeWithTag(tag: String): Flow<List<NoteSummary>>

    @Query(
        "SELECT $SUMMARY_COLUMNS, snippet(notes_fts, '⟦', '⟧', '…', 1, 12) AS snippet, n.plainText AS plainText " +
            "FROM notes n JOIN notes_fts ON notes_fts.rowid = n.rowid " +
            "WHERE notes_fts MATCH :match AND n.trashedAt IS NULL AND n.deletedAt IS NULL ORDER BY n.updatedAt DESC",
    )
    fun search(match: String): Flow<List<SearchResult>>

    @Query("SELECT COUNT(*) FROM notes WHERE folderId IS NULL AND trashedAt IS NULL AND deletedAt IS NULL")
    fun observeDefaultFolderCount(): Flow<Int>

    @Query("SELECT COUNT(*) FROM notes WHERE trashedAt IS NULL AND deletedAt IS NULL")
    fun observeAllCount(): Flow<Int>

    @Query("SELECT COUNT(*) FROM notes WHERE trashedAt IS NOT NULL AND deletedAt IS NULL")
    fun observeTrashCount(): Flow<Int>

    @Query("SELECT * FROM notes WHERE locked IS NOT NULL AND deletedAt IS NULL")
    suspend fun lockedNotes(): List<NoteEntity>

    @Query("SELECT id FROM notes WHERE folderId = :folderId AND deletedAt IS NULL")
    suspend fun idsInFolder(folderId: String): List<String>

    @Query("SELECT id FROM notes WHERE trashedAt IS NOT NULL AND trashedAt < :before AND deletedAt IS NULL")
    suspend fun trashedBefore(before: Long): List<String>

    @Query("SELECT id FROM notes WHERE trashedAt IS NOT NULL AND deletedAt IS NULL")
    suspend fun allTrashed(): List<String>

    @Upsert
    suspend fun upsert(note: NoteEntity)

    @Query("DELETE FROM notes WHERE id = :id")
    suspend fun hardDelete(id: String)
}

@Dao
interface TagDao {
    @Query(
        """
        SELECT t.tag AS tag, COUNT(*) AS noteCount FROM note_tags t JOIN notes n ON n.id = t.noteId
        WHERE n.trashedAt IS NULL AND n.deletedAt IS NULL
        GROUP BY t.tag ORDER BY t.tag
        """,
    )
    fun observeTags(): Flow<List<TagWithCount>>

    @Query("SELECT * FROM note_tags")
    fun observeAllNoteTags(): Flow<List<NoteTagEntity>>

    @Query("DELETE FROM note_tags WHERE noteId = :noteId")
    suspend fun clear(noteId: String)

    @Insert(onConflict = OnConflictStrategy.IGNORE)
    suspend fun insert(tags: List<NoteTagEntity>)

    @Transaction
    suspend fun replace(noteId: String, tags: Collection<String>) {
        clear(noteId)
        insert(tags.map { NoteTagEntity(noteId, it) })
    }
}

@Dao
interface AttachmentDao {
    @Query("SELECT * FROM attachments WHERE id = :id")
    suspend fun get(id: String): AttachmentEntity?

    @Query("SELECT * FROM attachments WHERE noteId = :noteId AND deletedAt IS NULL")
    suspend fun forNote(noteId: String): List<AttachmentEntity>

    @Query("SELECT * FROM attachments")
    suspend fun getAllIncludingDeleted(): List<AttachmentEntity>

    @Query("SELECT id FROM attachments WHERE deletedAt IS NOT NULL")
    suspend fun deletedIds(): List<String>

    /** Live attachments created before [before] whose note is on this device. */
    @Query(
        "SELECT a.id FROM attachments a JOIN notes n ON n.id = a.noteId " +
            "WHERE a.deletedAt IS NULL AND a.createdAt < :before",
    )
    suspend fun liveIdsWithNoteCreatedBefore(before: Long): List<String>

    @Upsert
    suspend fun upsert(attachment: AttachmentEntity)
}

@Dao
interface SmartFolderDao {
    @Query("SELECT * FROM smart_folders WHERE deletedAt IS NULL ORDER BY name COLLATE NOCASE")
    fun observeAll(): Flow<List<SmartFolderEntity>>

    @Query("SELECT * FROM smart_folders WHERE id = :id")
    fun observe(id: String): Flow<SmartFolderEntity?>

    @Query("SELECT * FROM smart_folders WHERE id = :id")
    suspend fun get(id: String): SmartFolderEntity?

    @Query("SELECT * FROM smart_folders")
    suspend fun getAllIncludingDeleted(): List<SmartFolderEntity>

    @Upsert
    suspend fun upsert(folder: SmartFolderEntity)
}
