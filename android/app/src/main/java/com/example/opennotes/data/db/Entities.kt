package com.example.opennotes.data.db

import androidx.room.ColumnInfo
import androidx.room.Entity
import androidx.room.Fts4
import androidx.room.FtsOptions
import androidx.room.Index
import androidx.room.PrimaryKey

/*
 * Sync bookkeeping shared by all tables:
 *  - revision: incremented on every local change,
 *  - syncedRevision: the revision last confirmed by the server (0 = never synced),
 *    so "dirty" rows are those where revision > syncedRevision,
 *  - deletedAt: tombstone timestamp; tombstoned rows keep only their id and metadata.
 */

@Entity(tableName = "folders", indices = [Index("parentId")])
data class FolderEntity(
    @PrimaryKey val id: String,
    val name: String,
    val parentId: String?,
    val sortOrder: Int,
    val createdAt: Long,
    val updatedAt: Long,
    val deletedAt: Long?,
    val revision: Long,
    val syncedRevision: Long = 0,
)

@Entity(
    tableName = "notes",
    indices = [Index("folderId"), Index("updatedAt"), Index("trashedAt"), Index("deletedAt")],
)
data class NoteEntity(
    @PrimaryKey val id: String,
    /** null = the default "Notes" folder that exists on every device. */
    val folderId: String?,
    /** [com.example.opennotes.core.model.NoteDocument] as JSON. */
    val content: String,
    // Derived from content for listing and searching without parsing JSON.
    val title: String,
    val preview: String,
    @ColumnInfo(name = "plainText") val plainText: String,
    val firstAttachmentId: String?,
    val checklistDone: Int,
    val checklistTotal: Int,
    val pinned: Boolean,
    val createdAt: Long,
    val updatedAt: Long,
    val trashedAt: Long?,
    val deletedAt: Long?,
    val revision: Long,
    val syncedRevision: Long = 0,
    /** [com.example.opennotes.core.model.LockedContent] as JSON for locked notes; [content] is then empty. */
    @ColumnInfo(defaultValue = "NULL") val locked: String? = null,
    @ColumnInfo(defaultValue = "0") val hasMentions: Boolean = false,
)

@Fts4(contentEntity = NoteEntity::class, tokenizer = FtsOptions.TOKENIZER_UNICODE61)
@Entity(tableName = "notes_fts")
data class NoteFtsEntity(
    val title: String,
    @ColumnInfo(name = "plainText") val plainText: String,
)

@Entity(tableName = "note_tags", primaryKeys = ["noteId", "tag"], indices = [Index("tag")])
data class NoteTagEntity(
    val noteId: String,
    val tag: String,
)

@Entity(tableName = "attachments", indices = [Index("noteId"), Index("sha256")])
data class AttachmentEntity(
    @PrimaryKey val id: String,
    val noteId: String,
    val mimeType: String,
    val fileName: String,
    val byteSize: Long,
    val sha256: String,
    val width: Int?,
    val height: Int?,
    val createdAt: Long,
    val deletedAt: Long?,
    val revision: Long = 1,
    val syncedRevision: Long = 0,
    @ColumnInfo(defaultValue = "0") val encrypted: Boolean = false,
)

@Entity(tableName = "smart_folders")
data class SmartFolderEntity(
    @PrimaryKey val id: String,
    val name: String,
    /** [com.example.opennotes.core.model.SmartFilter] as JSON. */
    val filter: String,
    val createdAt: Long,
    val updatedAt: Long,
    val deletedAt: Long?,
    val revision: Long,
    val syncedRevision: Long = 0,
)

/** Lightweight projection used by note lists. */
data class NoteSummary(
    val id: String,
    val folderId: String?,
    val title: String,
    val preview: String,
    val firstAttachmentId: String?,
    val checklistDone: Int,
    val checklistTotal: Int,
    val pinned: Boolean,
    val createdAt: Long,
    val updatedAt: Long,
    val trashedAt: Long?,
    val isLocked: Boolean = false,
    val hasMentions: Boolean = false,
)

/** A search hit; [snippet] marks matches with ⟦ and ⟧. */
data class SearchResult(
    @androidx.room.Embedded val note: NoteSummary,
    val snippet: String,
    /** The note's search text, to count its matches (core `search_count_matches`). */
    val plainText: String = "",
)

data class FolderWithCount(
    val id: String,
    val name: String,
    val parentId: String?,
    val sortOrder: Int,
    val noteCount: Int,
)

data class TagWithCount(val tag: String, val noteCount: Int)

// region Clipboard and synced settings (spec/FORMAT.md "Clip" / "Settings", decision 0010)

/** A clipboard snippet; removed completely (no tombstone) once [expiresAt] has passed. */
@Entity(tableName = "clips", indices = [Index("expiresAt")])
data class ClipEntity(
    @PrimaryKey val id: String,
    val text: String,
    val createdAt: Long,
    /** Creation or the last "push to top"; newest first. */
    val updatedAt: Long,
    val expiresAt: Long,
    val deletedAt: Long?,
    val revision: Long,
    val syncedRevision: Long = 0,
    /** The `file` of a file clip as JSON (decision 0018); its bytes are stored under the clip id. */
    val file: String? = null,
)

/** The one synced settings record (id `settings`) as its FORMAT.md JSON. */
@Entity(tableName = "settings")
data class SettingsEntity(
    @PrimaryKey val id: String,
    val content: String,
    val revision: Long,
    val syncedRevision: Long = 0,
)

// endregion

// region Sync (spec/SYNC.md, decision 0009) – the same tables as opennotes-store's sync.rs.

/** The server account this device syncs with (one row). Inside the encrypted database. */
@Entity(tableName = "sync_account")
data class SyncAccountEntity(
    @PrimaryKey val id: Int = 1,
    val serverUrl: String,
    val username: String,
    val accountId: String,
    val deviceId: String,
    val token: String,
    /** Keyring and device key (opaque bytes from the core); the column kept its old name. */
    @ColumnInfo(name = "accountKey") val secrets: ByteArray,
    val lastSeq: Long,
)

/** What the device knows about a record on the server; `base` is opaque (kept for merges). */
@Entity(tableName = "sync_records", primaryKeys = ["type", "id"])
data class SyncRecordStateEntity(
    val type: String,
    val id: String,
    val serverRevision: Long,
    val base: String?,
    val blobUploaded: Boolean,
)

/** Envelopes this version cannot read yet (unknown record type or encoding). */
@Entity(tableName = "sync_unreadable", primaryKeys = ["type", "id"])
data class SyncUnreadableEntity(
    val type: String,
    val id: String,
    val envelope: String,
)

// LAN sync (decision 0021) – the same tables as opennotes-store's lan.rs. `record_seq` and
// `lan_counter` are written by SQL triggers ([AppDatabase.LAN_TRIGGERS]) on every revision change.

/** The local change counter (one row). */
@Entity(tableName = "lan_counter")
data class LanCounterEntity(
    @PrimaryKey val id: Int = 1,
    val value: Long,
)

/** The counter value of a record's last write. */
@Entity(tableName = "record_seq", primaryKeys = ["type", "id"], indices = [Index("localSeq")])
data class RecordSeqEntity(
    val type: String,
    val id: String,
    val localSeq: Long,
)

/** A LAN host (by public key): its counter up to which this device pulled. */
@Entity(tableName = "lan_peers")
data class LanPeerEntity(
    @PrimaryKey val peer: String,
    val lastSeq: Long,
)

/** What this device knows about a record on one of its LAN hosts. */
@Entity(tableName = "lan_peer_records", primaryKeys = ["peer", "type", "id"])
data class LanPeerRecordEntity(
    val peer: String,
    val type: String,
    val id: String,
    val hostRevision: Long,
    val base: String?,
    val syncedLocalRevision: Long,
    val blobSent: Boolean,
)

// endregion
