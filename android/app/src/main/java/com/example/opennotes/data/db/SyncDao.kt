package com.example.opennotes.data.db

import androidx.room.Dao
import androidx.room.Query
import androidx.room.Upsert
import kotlinx.coroutines.flow.Flow

private const val DIRTY_COUNT =
    "SELECT (SELECT COUNT(*) FROM folders WHERE revision > syncedRevision) + " +
        "(SELECT COUNT(*) FROM smart_folders WHERE revision > syncedRevision) + " +
        "(SELECT COUNT(*) FROM attachments WHERE revision > syncedRevision) + " +
        "(SELECT COUNT(*) FROM notes WHERE revision > syncedRevision) + " +
        "(SELECT COUNT(*) FROM clips WHERE revision > syncedRevision) + " +
        "(SELECT COUNT(*) FROM settings WHERE revision > syncedRevision)"

/**
 * Blocking queries for the sync engine, which calls [com.example.opennotes.data.sync.RoomSyncStore]
 * from a background thread (never the main thread).
 */
@Dao
interface SyncDao {
    @Query("SELECT * FROM sync_account WHERE id = 1")
    fun account(): SyncAccountEntity?

    @Query("SELECT * FROM sync_account WHERE id = 1")
    fun observeAccount(): Flow<SyncAccountEntity?>

    @Upsert
    fun saveAccount(account: SyncAccountEntity)

    @Query("DELETE FROM sync_account")
    fun deleteAccount()

    @Query("UPDATE sync_account SET lastSeq = :seq")
    fun setLastSeq(seq: Long)

    @Query("DELETE FROM sync_records")
    fun clearRecordStates()

    @Query("DELETE FROM sync_unreadable")
    fun clearUnreadable()

    @Query("UPDATE folders SET syncedRevision = 0")
    fun unsyncFolders()

    @Query("UPDATE smart_folders SET syncedRevision = 0")
    fun unsyncSmartFolders()

    @Query("UPDATE attachments SET syncedRevision = 0")
    fun unsyncAttachments()

    @Query("UPDATE notes SET syncedRevision = 0")
    fun unsyncNotes()

    @Query("UPDATE clips SET syncedRevision = 0")
    fun unsyncClips()

    @Query("UPDATE settings SET syncedRevision = 0")
    fun unsyncSettings()

    @Query("SELECT id FROM folders WHERE revision > syncedRevision ORDER BY rowid LIMIT :limit")
    fun dirtyFolders(limit: Int): List<String>

    @Query("SELECT id FROM smart_folders WHERE revision > syncedRevision ORDER BY rowid LIMIT :limit")
    fun dirtySmartFolders(limit: Int): List<String>

    @Query("SELECT id FROM attachments WHERE revision > syncedRevision ORDER BY rowid LIMIT :limit")
    fun dirtyAttachments(limit: Int): List<String>

    @Query("SELECT id FROM notes WHERE revision > syncedRevision ORDER BY rowid LIMIT :limit")
    fun dirtyNotes(limit: Int): List<String>

    @Query("SELECT id FROM clips WHERE revision > syncedRevision ORDER BY rowid LIMIT :limit")
    fun dirtyClips(limit: Int): List<String>

    @Query("SELECT id FROM settings WHERE revision > syncedRevision LIMIT :limit")
    fun dirtySettings(limit: Int): List<String>

    @Query(DIRTY_COUNT)
    fun dirtyCount(): Int

    /** Emits whenever one of the record tables changes. */
    @Query(DIRTY_COUNT)
    fun observeDirtyCount(): Flow<Int>

    @Query("UPDATE folders SET syncedRevision = MAX(syncedRevision, :revision) WHERE id = :id")
    fun markFolderSynced(id: String, revision: Long)

    @Query("UPDATE smart_folders SET syncedRevision = MAX(syncedRevision, :revision) WHERE id = :id")
    fun markSmartFolderSynced(id: String, revision: Long)

    @Query("UPDATE attachments SET syncedRevision = MAX(syncedRevision, :revision) WHERE id = :id")
    fun markAttachmentSynced(id: String, revision: Long)

    @Query("UPDATE notes SET syncedRevision = MAX(syncedRevision, :revision) WHERE id = :id")
    fun markNoteSynced(id: String, revision: Long)

    @Query("UPDATE clips SET syncedRevision = MAX(syncedRevision, :revision) WHERE id = :id")
    fun markClipSynced(id: String, revision: Long)

    @Query("UPDATE settings SET syncedRevision = MAX(syncedRevision, :revision) WHERE id = :id")
    fun markSettingsSynced(id: String, revision: Long)

    @Query("SELECT * FROM clips WHERE id = :id")
    fun clip(id: String): ClipEntity?

    @Query("SELECT * FROM settings WHERE id = :id")
    fun settings(id: String): SettingsEntity?

    @Upsert
    fun upsertClip(clip: ClipEntity)

    @Upsert
    fun upsertSettings(settings: SettingsEntity)

    @Query("SELECT * FROM folders WHERE id = :id")
    fun folder(id: String): FolderEntity?

    @Query("SELECT * FROM smart_folders WHERE id = :id")
    fun smartFolder(id: String): SmartFolderEntity?

    @Query("SELECT * FROM attachments WHERE id = :id")
    fun attachment(id: String): AttachmentEntity?

    @Query("SELECT * FROM notes WHERE id = :id")
    fun note(id: String): NoteEntity?

    @Upsert
    fun upsertFolder(folder: FolderEntity)

    @Upsert
    fun upsertSmartFolder(folder: SmartFolderEntity)

    @Upsert
    fun upsertAttachment(attachment: AttachmentEntity)

    @Upsert
    fun upsertNote(note: NoteEntity)

    @Query("DELETE FROM note_tags WHERE noteId = :noteId")
    fun clearTags(noteId: String)

    @Upsert
    fun insertTags(tags: List<NoteTagEntity>)

    // region LAN sync (decision 0021)

    @Query("SELECT value FROM lan_counter WHERE id = 1")
    fun localSeq(): Long?

    @Query("SELECT * FROM record_seq WHERE localSeq > :after ORDER BY localSeq LIMIT :limit")
    fun changedSince(after: Long, limit: Int): List<RecordSeqEntity>

    @Query("SELECT lastSeq FROM lan_peers WHERE peer = :peer")
    fun peerLastSeq(peer: String): Long?

    @Upsert
    fun savePeer(peer: LanPeerEntity)

    @Query("SELECT * FROM lan_peer_records WHERE peer = :peer AND type = :type AND id = :id")
    fun peerRecord(peer: String, type: String, id: String): LanPeerRecordEntity?

    @Upsert
    fun savePeerRecord(record: LanPeerRecordEntity)

    @Query("DELETE FROM lan_peer_records WHERE peer = :peer")
    fun clearPeerRecords(peer: String)

    @Query("DELETE FROM lan_peers WHERE peer = :peer")
    fun deletePeer(peer: String)

    @Query("DELETE FROM lan_peer_records")
    fun clearAllPeerRecords()

    @Query("DELETE FROM lan_peers")
    fun deleteAllPeers()

    @Query(
        "SELECT t.id FROM folders t LEFT JOIN lan_peer_records p ON p.peer = :peer AND p.type = 'folder' " +
            "AND p.id = t.id WHERE t.revision > COALESCE(p.syncedLocalRevision, 0) ORDER BY t.rowid LIMIT :limit",
    )
    fun peerDirtyFolders(peer: String, limit: Int): List<String>

    @Query(
        "SELECT t.id FROM settings t LEFT JOIN lan_peer_records p ON p.peer = :peer AND p.type = 'settings' " +
            "AND p.id = t.id WHERE t.revision > COALESCE(p.syncedLocalRevision, 0) ORDER BY t.rowid LIMIT :limit",
    )
    fun peerDirtySettings(peer: String, limit: Int): List<String>

    @Query(
        "SELECT t.id FROM clips t LEFT JOIN lan_peer_records p ON p.peer = :peer AND p.type = 'clip' " +
            "AND p.id = t.id WHERE t.revision > COALESCE(p.syncedLocalRevision, 0) ORDER BY t.rowid LIMIT :limit",
    )
    fun peerDirtyClips(peer: String, limit: Int): List<String>

    @Query(
        "SELECT t.id FROM smart_folders t LEFT JOIN lan_peer_records p ON p.peer = :peer AND p.type = 'smartFolder' " +
            "AND p.id = t.id WHERE t.revision > COALESCE(p.syncedLocalRevision, 0) ORDER BY t.rowid LIMIT :limit",
    )
    fun peerDirtySmartFolders(peer: String, limit: Int): List<String>

    @Query(
        "SELECT t.id FROM attachments t LEFT JOIN lan_peer_records p ON p.peer = :peer AND p.type = 'attachment' " +
            "AND p.id = t.id WHERE t.revision > COALESCE(p.syncedLocalRevision, 0) ORDER BY t.rowid LIMIT :limit",
    )
    fun peerDirtyAttachments(peer: String, limit: Int): List<String>

    @Query(
        "SELECT t.id FROM notes t LEFT JOIN lan_peer_records p ON p.peer = :peer AND p.type = 'note' " +
            "AND p.id = t.id WHERE t.revision > COALESCE(p.syncedLocalRevision, 0) ORDER BY t.rowid LIMIT :limit",
    )
    fun peerDirtyNotes(peer: String, limit: Int): List<String>

    // endregion

    @Query("SELECT id FROM attachments WHERE deletedAt IS NULL")
    fun livingAttachments(): List<String>

    @Query("SELECT id FROM clips WHERE deletedAt IS NULL AND file IS NOT NULL")
    fun livingFileClips(): List<String>

    @Query("SELECT * FROM sync_records WHERE type = :type AND id = :id")
    fun recordState(type: String, id: String): SyncRecordStateEntity?

    @Upsert
    fun setRecordState(state: SyncRecordStateEntity)

    @Upsert
    fun keepUnreadable(entry: SyncUnreadableEntity)

    @Query("SELECT envelope FROM sync_unreadable")
    fun unreadable(): List<String>

    @Query("DELETE FROM sync_unreadable WHERE type = :type AND id = :id")
    fun removeUnreadable(type: String, id: String)
}
