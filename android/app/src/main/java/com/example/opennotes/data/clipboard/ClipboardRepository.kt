package com.example.opennotes.data.clipboard

import android.content.Context
import android.net.Uri
import com.example.opennotes.core.text.Links
import com.example.opennotes.data.db.AppDatabase
import com.example.opennotes.data.repo.AttachmentStore
import com.example.opennotes.data.repo.readUserFile
import com.example.opennotes.data.repo.toEntity
import com.example.opennotes.data.repo.toFfi
import com.example.opennotes.data.settings.SyncedSettingsRepository
import com.example.opennotes.ffi.Clip
import com.example.opennotes.ffi.ClipFile
import com.example.opennotes.ffi.clipDeleted
import com.example.opennotes.ffi.clipMaxBytes
import com.example.opennotes.ffi.clipPushedToTop
import com.example.opennotes.ffi.newClip
import com.example.opennotes.ffi.newFileClip
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.security.MessageDigest

/**
 * The clipboard pinboard (spec/FORMAT.md "Clip", decisions 0010, 0018): immutable snippets –
 * text or a file – that expire. A file's bytes are stored like an attachment's, under the clip
 * id. Expired clips are deleted for good – row, file and sync state – while the app runs (a
 * timer at the next expiry) and otherwise by [ClipPurgeWorker].
 */
class ClipboardRepository(
    private val context: Context,
    db: AppDatabase,
    private val files: AttachmentStore,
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

    /**
     * Pins the files behind [uris]; returns the problems (e.g. a file over 100 MB), one per file
     * that was not added.
     */
    suspend fun addFiles(uris: List<Uri>): List<String> {
        val problems = mutableListOf<String>()
        for (uri in uris) {
            try {
                val file = withContext(Dispatchers.IO) { readUserFile(context, uri) }
                val sha = MessageDigest.getInstance("SHA-256").digest(file.bytes).joinToString("") { "%02x".format(it) }
                val clip = newFileClip(
                    ClipFile(file.fileName, file.mimeType, file.bytes.size.toLong(), sha, file.width, file.height),
                    System.currentTimeMillis(),
                    settings.current().clipLifetimeMinutes,
                )
                files.writeBytes(clip.id, file.bytes)
                dao.upsert(clip.toEntity())
            } catch (e: Exception) {
                problems += e.message ?: "Could not add the file"
            }
        }
        return problems
    }

    /** Moves a clip to the top and restarts its lifetime. */
    suspend fun pushToTop(id: String) {
        val row = dao.get(id) ?: return
        val pushed = clipPushedToTop(row.toFfi(), System.currentTimeMillis(), settings.current().clipLifetimeMinutes)
        dao.upsert(pushed.toEntity(row.syncedRevision))
    }

    /** Text and file are gone at once; the tombstone tells other devices and expires with the clip. */
    suspend fun delete(id: String) {
        val row = dao.get(id) ?: return
        dao.upsert(clipDeleted(row.toFfi(), System.currentTimeMillis()).toEntity(row.syncedRevision))
        files.deleteBytes(id)
    }

    suspend fun purgeExpired(): Int {
        val now = System.currentTimeMillis()
        dao.expiredFileClips(now).forEach(files::deleteBytes)
        return dao.purgeExpired(now)
    }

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
