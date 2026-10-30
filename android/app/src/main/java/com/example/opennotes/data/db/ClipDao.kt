package com.example.opennotes.data.db

import androidx.room.Dao
import androidx.room.Query
import androidx.room.Transaction
import androidx.room.Upsert
import kotlinx.coroutines.flow.Flow

/** Clipboard snippets and the synced settings record (decision 0010). */
@Dao
interface ClipDao {
    /** Living clips, newest first; callers still hide those expired since the last purge. */
    @Query("SELECT * FROM clips WHERE deletedAt IS NULL ORDER BY updatedAt DESC, id")
    fun observeClips(): Flow<List<ClipEntity>>

    @Query("SELECT * FROM clips WHERE id = :id")
    suspend fun get(id: String): ClipEntity?

    @Upsert
    suspend fun upsert(clip: ClipEntity)

    /** When the next clip (or clip tombstone) expires. */
    @Query("SELECT MIN(expiresAt) FROM clips")
    fun observeNextExpiry(): Flow<Long?>

    @Query("DELETE FROM clips WHERE expiresAt <= :now")
    suspend fun deleteExpired(now: Long): Int

    /** File clips that have expired (their bytes are deleted with them). */
    @Query("SELECT id FROM clips WHERE expiresAt <= :now AND file IS NOT NULL")
    suspend fun expiredFileClips(now: Long): List<String>

    @Query("DELETE FROM sync_records WHERE type = 'clip' AND id NOT IN (SELECT id FROM clips)")
    suspend fun deleteOrphanedClipStates()

    @Query("DELETE FROM sync_unreadable WHERE type = 'clip' AND id NOT IN (SELECT id FROM clips)")
    suspend fun deleteOrphanedClipEnvelopes()

    /** Deletes expired clips for good, with what sync kept about them. */
    @Transaction
    suspend fun purgeExpired(now: Long): Int {
        val n = deleteExpired(now)
        deleteOrphanedClipStates()
        deleteOrphanedClipEnvelopes()
        return n
    }

    @Query("SELECT * FROM settings WHERE id = 'settings'")
    fun observeSettings(): Flow<SettingsEntity?>

    @Query("SELECT * FROM settings WHERE id = 'settings'")
    suspend fun settings(): SettingsEntity?

    @Upsert
    suspend fun upsertSettings(settings: SettingsEntity)
}
