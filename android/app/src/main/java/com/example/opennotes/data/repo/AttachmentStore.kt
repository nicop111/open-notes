package com.example.opennotes.data.repo

import android.content.Context
import android.net.Uri
import android.webkit.MimeTypeMap
import com.example.opennotes.core.model.newId
import com.example.opennotes.data.crypto.Aead
import com.example.opennotes.data.db.AttachmentDao
import com.example.opennotes.data.db.AttachmentEntity
import com.example.opennotes.ffi.maxFileBytes
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.onSubscription
import kotlinx.coroutines.withContext
import java.io.File
import java.security.MessageDigest

/**
 * Stores attachment bytes as files in app-private storage (`files/attachments/<id>`), with
 * metadata in the database. When encryption is on, every file is encrypted with the data key
 * ([key]); all reads and writes go through this class, so callers always see plain bytes.
 */
class AttachmentStore(
    private val context: Context,
    private val dao: AttachmentDao,
    private val key: ByteArray?,
    private val clock: () -> Long = System::currentTimeMillis,
) {
    private val dir: File get() = File(context.filesDir, "attachments").apply { mkdirs() }

    private fun file(id: String): File = File(dir, id)

    suspend fun get(id: String): AttachmentEntity? = dao.get(id)

    /** Whether the attachment's file exists. */
    fun exists(id: String): Boolean = file(id).exists()

    /** Removes the attachment's file (its record stays, e.g. as a tombstone). */
    fun deleteBytes(id: String) {
        file(id).delete()
    }

    /** Plain content of an attachment, or null if its file is missing. */
    suspend fun readBytes(id: String): ByteArray? = withContext(Dispatchers.IO) {
        val f = file(id)
        if (!f.exists()) return@withContext null
        val stored = f.readBytes()
        if (key == null) stored else Aead.decrypt(key, stored)
    }

    /** What the image loader should display: the file itself, or decrypted bytes when encrypted. */
    suspend fun imageModel(id: String): Any? = if (key == null) file(id).takeIf { it.exists() } else readBytes(id)

    /** Ids whose bytes were just written (sync downloads them after the record arrived). */
    private val written = MutableSharedFlow<String>(extraBufferCapacity = 64)

    /**
     * [imageModel], and once more when the bytes arrive later: sync writes a note and its
     * attachment records first and downloads the images afterwards.
     */
    fun imageModels(id: String): Flow<Any?> = flow {
        val first = imageModel(id)
        emit(first)
        if (first == null) {
            written.onSubscription { if (exists(id)) emit(id) }.first { it == id }
            emit(imageModel(id))
        }
    }

    /** Writes plain [bytes] for [id], encrypting them when encryption is on (atomic replace). */
    suspend fun writeBytes(id: String, bytes: ByteArray) {
        withContext(Dispatchers.IO) {
            val tmp = File(dir, "$id.tmp")
            tmp.writeBytes(if (key == null) bytes else Aead.encrypt(key, bytes))
            check(tmp.renameTo(file(id))) { "Could not write attachment $id" }
        }
        written.tryEmit(id)
    }

    /**
     * Copies the content behind [uri] into the store and returns the new attachment; files over
     * 100 MB throw [FileTooLargeException].
     */
    suspend fun import(noteId: String, uri: Uri): AttachmentEntity = withContext(Dispatchers.IO) {
        val file = readUserFile(context, uri)
        store(noteId, file.bytes, file.mimeType, file.width, file.height, file.fileName)
    }

    /** Saves bytes created in the app, e.g. a drawing or a scanned page. */
    suspend fun save(noteId: String, bytes: ByteArray, mimeType: String, width: Int?, height: Int?): AttachmentEntity =
        store(noteId, bytes, mimeType, width, height, fileName = null)

    private suspend fun store(
        noteId: String,
        bytes: ByteArray,
        mimeType: String,
        width: Int?,
        height: Int?,
        fileName: String?,
    ): AttachmentEntity {
        if (bytes.size.toULong() > maxFileBytes()) throw FileTooLargeException(fileName ?: "The file")
        val id = newId()
        writeBytes(id, bytes)
        val entity = AttachmentEntity(
            id = id,
            noteId = noteId,
            mimeType = mimeType,
            fileName = fileName ?: "$id.${MimeTypeMap.getSingleton().getExtensionFromMimeType(mimeType) ?: "bin"}",
            byteSize = bytes.size.toLong(),
            sha256 = MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) },
            width = width,
            height = height,
            createdAt = clock(),
            deletedAt = null,
        )
        dao.upsert(entity)
        return entity
    }

    /** A plain copy for sharing with other apps (cache/exports, served by the FileProvider). */
    suspend fun exportCopy(id: String, fileName: String): File? {
        val bytes = readBytes(id) ?: return null
        return withContext(Dispatchers.IO) {
            val exports = File(context.cacheDir, "exports").apply { mkdirs() }
            File(exports, fileName.ifBlank { id }).apply { writeBytes(bytes) }
        }
    }

    /**
     * Deletes one attachment: its record becomes a tombstone (synced). Its file goes too, unless
     * [keepBytes] keeps it for undo (decision 0015; [deleteBytes] removes it later).
     */
    suspend fun delete(id: String, keepBytes: Boolean = false) = withContext(Dispatchers.IO) {
        val attachment = dao.get(id) ?: return@withContext
        if (!keepBytes) file(id).delete()
        if (attachment.deletedAt == null) {
            dao.upsert(attachment.copy(deletedAt = clock(), revision = attachment.revision + 1))
        }
    }

    /**
     * Writes every attachment file re-encoded from [fromKey] to [toKey] (null = plain) into
     * [target]; the live folder is untouched until [EncryptionMigration] swaps the folders.
     */
    suspend fun recodeInto(target: File, fromKey: ByteArray?, toKey: ByteArray?) = withContext(Dispatchers.IO) {
        target.deleteRecursively()
        target.mkdirs()
        for (f in dir.listFiles().orEmpty()) {
            if (f.name.endsWith(".tmp")) continue
            val plain = f.readBytes().let { if (fromKey == null) it else Aead.decrypt(fromKey, it) }
            File(target, f.name).writeBytes(if (toKey == null) plain else Aead.encrypt(toKey, plain))
        }
    }

    companion object {
        /** Plain temporary copies made for sharing, camera captures and imports. */
        fun clearTemporaryFiles(context: Context) {
            for (name in listOf("exports", "captures", "import")) File(context.cacheDir, name).deleteRecursively()
        }
    }
}
