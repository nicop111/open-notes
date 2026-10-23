package com.example.opennotes.data.clipboard

import android.content.Context
import com.example.opennotes.core.text.Links
import com.example.opennotes.data.db.AppDatabase
import com.example.opennotes.data.repo.toEntity
import com.example.opennotes.data.repo.toFfi
import com.example.opennotes.data.settings.SyncedSettingsRepository
import com.example.opennotes.ffi.Clip
import com.example.opennotes.ffi.clipDeleted
import com.example.opennotes.ffi.clipMaxBytes
import com.example.opennotes.ffi.clipPushedToTop
import com.example.opennotes.ffi.newClip
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch

/**
 * The clipboard pinboard (spec/FORMAT.md "Clip", decision 0010): immutable snippets that expire.
 * Expired clips are deleted for good – row and sync state – while the app runs (a timer at the
 * next expiry) and otherwise by [ClipPurgeWorker].
 */
class ClipboardRepository(
    private val context: Context,
    db: AppDatabase,
    private val settings: SyncedSettingsRepository,
    private val scope: CoroutineScope,
) {
    private val dao = db.clipDao()

    /** Living clips, newest first (callers drop those expired since, see [Clip.expiresAt]). */
    val clips: Flow<List<Clip>> = dao.observeClips().map { rows -> rows.map { it.toFfi() } }

    /**
     * Adds [text] with the lifetime from the settings; false if it is blank or too long. With
     * "Cleanup links" its web addresses lose their tracking parameters first.
     */
    suspend fun add(text: String): Boolean {
        val current = settings.current()
        val cleaned = if (current.cleanLinks) Links.cleanText(text) else text
        if (cleaned.isBlank() || cleaned.toByteArray().size > clipMaxBytes().toInt()) return false
        val clip = newClip(cleaned, System.currentTimeMillis(), current.clipLifetimeMinutes)
        dao.upsert(clip.toEntity())
        return true
    }

    /** Moves a clip to the top and restarts its lifetime. */
    suspend fun pushToTop(id: String) {
        val row = dao.get(id) ?: return
        val pushed = clipPushedToTop(row.toFfi(), System.currentTimeMillis(), settings.current().clipLifetimeMinutes)
        dao.upsert(pushed.toEntity(row.syncedRevision))
    }

    /** The text is gone at once; the tombstone tells other devices and expires with the clip. */
    suspend fun delete(id: String) {
        val row = dao.get(id) ?: return
        dao.upsert(clipDeleted(row.toFfi(), System.currentTimeMillis()).toEntity(row.syncedRevision))
    }

    suspend fun purgeExpired(): Int = dao.purgeExpired(System.currentTimeMillis())

    /** Purges at every expiry while the process lives and keeps [ClipPurgeWorker] scheduled. */
    fun start() {
        scope.launch {
            purgeExpired()
            dao.observeNextExpiry().distinctUntilChanged().collectLatest { next ->
                ClipPurgeWorker.schedule(context, next)
                if (next != null) {
                    delay((next - System.currentTimeMillis()).coerceAtLeast(0))
                    purgeExpired()
                }
            }
        }
    }
}
