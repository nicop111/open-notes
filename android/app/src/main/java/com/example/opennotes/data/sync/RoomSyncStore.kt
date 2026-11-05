package com.example.opennotes.data.sync

import com.example.opennotes.core.model.NoteDocument
import com.example.opennotes.core.model.toFfi
import com.example.opennotes.core.model.toModel
import com.example.opennotes.data.db.AppDatabase
import com.example.opennotes.data.db.LanPeerEntity
import com.example.opennotes.data.db.LanPeerRecordEntity
import com.example.opennotes.data.db.NoteEntity
import com.example.opennotes.data.db.NoteTagEntity
import com.example.opennotes.data.db.SyncAccountEntity
import com.example.opennotes.data.db.SyncRecordStateEntity
import com.example.opennotes.data.db.SyncUnreadableEntity
import com.example.opennotes.data.repo.AttachmentStore
import com.example.opennotes.data.repo.NotesRepository
import com.example.opennotes.data.repo.SETTINGS_ID
import com.example.opennotes.data.repo.toEntity
import com.example.opennotes.data.repo.toFfi
import com.example.opennotes.data.repo.toModel
import com.example.opennotes.ffi.ChangedSince
import com.example.opennotes.ffi.DirtyRecord
import com.example.opennotes.ffi.PeerRecordState
import com.example.opennotes.ffi.LocalSyncRecord
import com.example.opennotes.ffi.RecordState
import com.example.opennotes.ffi.SyncAccount
import com.example.opennotes.ffi.SyncRecord
import com.example.opennotes.ffi.SyncStore
import kotlinx.coroutines.runBlocking

/**
 * The Room database as storage of the shared sync engine (decision 0009; the contract is
 * `opennotes_sync::storage::SyncStorage` in the Rust core). Called by the engine on the thread
 * that runs `syncOnce` & co. – always a background thread – so it uses blocking queries.
 */
class RoomSyncStore(
    private val db: AppDatabase,
    private val attachments: AttachmentStore,
) : SyncStore {
    private val dao = db.syncDao()

    override fun account(): SyncAccount? = dao.account()?.let {
        SyncAccount(it.serverUrl, it.username, it.accountId, it.deviceId, it.token, it.secrets, it.lastSeq)
    }

    override fun saveAccount(account: SyncAccount) = dao.saveAccount(
        SyncAccountEntity(
            serverUrl = account.serverUrl,
            username = account.username,
            accountId = account.accountId,
            deviceId = account.deviceId,
            token = account.token,
            secrets = account.secrets,
            lastSeq = account.lastSeq,
        ),
    )

    override fun deleteAccount() = db.runInTransaction {
        dao.deleteAccount()
        dao.clearAllPeerRecords()
        dao.deleteAllPeers()
    }

    override fun setLastSeq(seq: Long) = dao.setLastSeq(seq)

    override fun resetSyncState() = db.runInTransaction {
        dao.clearRecordStates()
        dao.clearUnreadable()
        dao.unsyncFolders()
        dao.unsyncSmartFolders()
        dao.unsyncAttachments()
        dao.unsyncNotes()
        dao.unsyncClips()
        dao.unsyncSettings()
    }

    override fun dirtyRecords(limit: UInt): List<DirtyRecord> {
        val out = mutableListOf<DirtyRecord>()
        val queries = listOf<Pair<String, (Int) -> List<String>>>(
            FOLDER to dao::dirtyFolders,
            SETTINGS to dao::dirtySettings,
            CLIP to dao::dirtyClips,
            SMART_FOLDER to dao::dirtySmartFolders,
            ATTACHMENT to dao::dirtyAttachments,
            NOTE to dao::dirtyNotes,
        )
        for ((type, query) in queries) {
            val left = limit.toInt() - out.size
            if (left <= 0) break
            query(left).mapTo(out) { DirtyRecord(type, it) }
        }
        return out
    }

    override fun dirtyCount(): UInt = dao.dirtyCount().toUInt()

    override fun record(recordType: String, id: String): LocalSyncRecord? = when (recordType) {
        FOLDER -> dao.folder(id)?.let {
            LocalSyncRecord(SyncRecord.Folder(it.toModel().toFfi()), it.revision, it.syncedRevision)
        }
        SMART_FOLDER -> dao.smartFolder(id)?.let {
            LocalSyncRecord(SyncRecord.SmartFolder(it.toModel().toFfi()), it.revision, it.syncedRevision)
        }
        ATTACHMENT -> dao.attachment(id)?.let {
            LocalSyncRecord(SyncRecord.Attachment(it.toModel().toFfi()), it.revision, it.syncedRevision)
        }
        NOTE -> dao.note(id)?.let {
            LocalSyncRecord(SyncRecord.Note(it.toModel().toFfi()), it.revision, it.syncedRevision)
        }
        CLIP -> dao.clip(id)?.let { LocalSyncRecord(SyncRecord.Clip(it.toFfi()), it.revision, it.syncedRevision) }
        SETTINGS -> dao.settings(id)?.let {
            LocalSyncRecord(SyncRecord.Settings(it.toFfi()), it.revision, it.syncedRevision)
        }
        else -> null
    }

    private fun revisions(recordType: String, id: String): Pair<Long, Long>? = when (recordType) {
        FOLDER -> dao.folder(id)?.let { it.revision to it.syncedRevision }
        SMART_FOLDER -> dao.smartFolder(id)?.let { it.revision to it.syncedRevision }
        ATTACHMENT -> dao.attachment(id)?.let { it.revision to it.syncedRevision }
        NOTE -> dao.note(id)?.let { it.revision to it.syncedRevision }
        CLIP -> dao.clip(id)?.let { it.revision to it.syncedRevision }
        SETTINGS -> dao.settings(id)?.let { it.revision to it.syncedRevision }
        else -> null
    }

    override fun writeRecord(record: SyncRecord, expectedRevision: Long?, clean: Boolean): Boolean {
        val (type, id) = when (record) {
            is SyncRecord.Folder -> FOLDER to record.folder.id
            is SyncRecord.SmartFolder -> SMART_FOLDER to record.folder.id
            is SyncRecord.Attachment -> ATTACHMENT to record.attachment.id
            is SyncRecord.Note -> NOTE to record.note.id
            is SyncRecord.Clip -> CLIP to record.clip.id
            is SyncRecord.Settings -> SETTINGS to SETTINGS_ID
        }
        var deleteBytes = false
        val written = db.runInTransaction<Boolean> {
            val current = revisions(type, id)
            if (current?.first != expectedRevision) return@runInTransaction false
            val revision = (expectedRevision ?: 0) + 1
            val synced = if (clean) revision else current?.second ?: 0
            when (record) {
                is SyncRecord.Folder ->
                    dao.upsertFolder(record.folder.toModel().toEntity(synced).copy(revision = revision))
                is SyncRecord.SmartFolder ->
                    dao.upsertSmartFolder(
                        record.folder.toModel().toEntity().copy(revision = revision, syncedRevision = synced),
                    )
                is SyncRecord.Attachment -> {
                    val attachment = record.attachment.toModel()
                    dao.upsertAttachment(attachment.toEntity().copy(revision = revision, syncedRevision = synced))
                    deleteBytes = attachment.deletedAt != null
                }
                is SyncRecord.Note -> writeNote(record.note.toModel(), revision, synced)
                is SyncRecord.Clip -> {
                    dao.upsertClip(record.clip.copy(revision = revision).toEntity(synced))
                    // A deleted file clip's bytes go at once (decision 0018).
                    deleteBytes = record.clip.deletedAt != null
                }
                is SyncRecord.Settings ->
                    dao.upsertSettings(record.settings.copy(revision = revision).toEntity(synced))
            }
            true
        }
        if (written && deleteBytes) attachments.deleteBytes(id)
        return written
    }

    /** A note record with its derived columns and tags, like [NotesRepository.importNote]. */
    private fun writeNote(note: com.example.opennotes.core.model.Note, revision: Long, synced: Long) {
        val base = NoteEntity(
            id = note.id, folderId = note.folderId, content = "", title = "", preview = "", plainText = "",
            firstAttachmentId = null, checklistDone = 0, checklistTotal = 0, pinned = note.pinned,
            createdAt = note.createdAt, updatedAt = note.updatedAt, trashedAt = note.trashedAt,
            deletedAt = note.deletedAt, revision = revision, syncedRevision = synced,
        )
        val entity = when {
            note.locked != null -> NotesRepository.deriveLocked(base, note.locked!!)
            note.deletedAt != null -> NotesRepository.derive(base, NoteDocument())
            else -> NotesRepository.derive(base, note.document)
        }
        dao.upsertNote(entity)
        dao.clearTags(note.id)
        if (note.deletedAt == null && note.locked == null) {
            dao.insertTags(note.document.tags().map { NoteTagEntity(note.id, it) })
        }
    }

    override fun markSynced(recordType: String, id: String, revision: Long) = when (recordType) {
        FOLDER -> dao.markFolderSynced(id, revision)
        SMART_FOLDER -> dao.markSmartFolderSynced(id, revision)
        ATTACHMENT -> dao.markAttachmentSynced(id, revision)
        NOTE -> dao.markNoteSynced(id, revision)
        CLIP -> dao.markClipSynced(id, revision)
        SETTINGS -> dao.markSettingsSynced(id, revision)
        else -> Unit
    }

    override fun recordState(recordType: String, id: String): RecordState? =
        dao.recordState(recordType, id)?.let { RecordState(it.serverRevision, it.base, it.blobUploaded) }

    override fun setRecordState(recordType: String, id: String, state: RecordState) =
        dao.setRecordState(SyncRecordStateEntity(recordType, id, state.serverRevision, state.base, state.blobUploaded))

    override fun attachmentBytes(id: String): ByteArray? = runBlocking { attachments.readBytes(id) }

    override fun hasAttachmentBytes(id: String): Boolean = attachments.exists(id)

    override fun putAttachmentBytes(id: String, bytes: ByteArray) = runBlocking { attachments.writeBytes(id, bytes) }

    override fun livingAttachments(): List<String> = dao.livingAttachments()

    override fun livingFileClips(): List<String> = dao.livingFileClips()

    override fun keepUnreadable(recordType: String, id: String, envelopeJson: String) =
        dao.keepUnreadable(SyncUnreadableEntity(recordType, id, envelopeJson))

    override fun unreadable(): List<String> = dao.unreadable()

    override fun removeUnreadable(recordType: String, id: String) = dao.removeUnreadable(recordType, id)

    // LAN sync (decision 0021)

    override fun localSeq(): Long = dao.localSeq() ?: 0

    override fun changedSince(after: Long, limit: UInt): List<ChangedSince> =
        dao.changedSince(after, limit.toInt()).map { ChangedSince(it.type, it.id, it.localSeq) }

    override fun peerLastSeq(peer: String): Long = dao.peerLastSeq(peer) ?: 0

    override fun setPeerLastSeq(peer: String, seq: Long) = dao.savePeer(LanPeerEntity(peer, seq))

    override fun peerRecordState(peer: String, recordType: String, id: String): PeerRecordState? =
        dao.peerRecord(peer, recordType, id)?.let {
            PeerRecordState(it.hostRevision, it.base, it.syncedLocalRevision, it.blobSent)
        }

    override fun setPeerRecordState(peer: String, recordType: String, id: String, state: PeerRecordState) =
        dao.savePeerRecord(
            LanPeerRecordEntity(
                peer, recordType, id, state.hostRevision, state.base, state.syncedLocalRevision, state.blobSent,
            ),
        )

    override fun peerDirtyRecords(peer: String, limit: UInt): List<DirtyRecord> {
        val out = mutableListOf<DirtyRecord>()
        val queries = listOf<Pair<String, (String, Int) -> List<String>>>(
            FOLDER to dao::peerDirtyFolders,
            SETTINGS to dao::peerDirtySettings,
            CLIP to dao::peerDirtyClips,
            SMART_FOLDER to dao::peerDirtySmartFolders,
            ATTACHMENT to dao::peerDirtyAttachments,
            NOTE to dao::peerDirtyNotes,
        )
        for ((type, query) in queries) {
            val left = limit.toInt() - out.size
            if (left <= 0) break
            query(peer, left).mapTo(out) { DirtyRecord(type, it) }
        }
        return out
    }

    override fun resetPeer(peer: String) = db.runInTransaction {
        dao.clearPeerRecords(peer)
        dao.deletePeer(peer)
    }

    companion object {
        const val FOLDER = "folder"
        const val SMART_FOLDER = "smartFolder"
        const val ATTACHMENT = "attachment"
        const val NOTE = "note"
        const val CLIP = "clip"
        const val SETTINGS = "settings"
    }
}
