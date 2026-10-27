package com.example.opennotes.data.repo

import android.content.Context
import android.graphics.BitmapFactory
import android.net.Uri
import android.webkit.MimeTypeMap
import com.example.opennotes.ui.scan.ScanImaging
import com.example.opennotes.core.model.newId
import com.example.opennotes.data.crypto.Aead
import com.example.opennotes.data.db.AttachmentDao
import com.example.opennotes.data.db.AttachmentEntity
import kotlinx.coroutines.Dispatchers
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

    /** Writes plain [bytes] for [id], encrypting them when encryption is on (atomic replace). */
    suspend fun writeBytes(id: String, bytes: ByteArray) = withContext(Dispatchers.IO) {
        val tmp = File(dir, "$id.tmp")
        tmp.writeBytes(if (key == null) bytes else Aead.encrypt(key, bytes))
        check(tmp.renameTo(file(id))) { "Could not write attachment $id" }
    }

    /** Copies the content behind [uri] into the store and returns the new attachment. */
    suspend fun import(noteId: String, uri: Uri): AttachmentEntity = withContext(Dispatchers.IO) {
        val resolver = context.contentResolver
        var mimeType = resolver.getType(uri)
            ?: MimeTypeMap.getSingleton().getMimeTypeFromExtension(MimeTypeMap.getFileExtensionFromUrl(uri.toString()))
            ?: "application/octet-stream"
        val bytes = requireNotNull(resolver.openInputStream(uri)) { "Cannot open $uri" }.use { it.readBytes() }
        var width: Int? = null
        var height: Int? = null
        if (mimeType.startsWith("image/") || mimeType == "application/octet-stream") {
            // Also sniffs images whose type the source did not report (e.g. file:// URIs).
            val options = BitmapFactory.Options().apply { inJustDecodeBounds = true }
            BitmapFactory.decodeByteArray(bytes, 0, bytes.size, options)
            if (options.outWidth > 0) {
                // The size as shown: camera photos are often stored sideways with an EXIF turn.
                ScanImaging.uprightSize(bytes)?.let { (w, h) ->
                    width = w
                    height = h
                }
                options.outMimeType?.let { mimeType = it }
            }
        }
        val extension = MimeTypeMap.getSingleton().getExtensionFromMimeType(mimeType)
        val fileName = uri.lastPathSegment?.substringAfterLast('/')?.let { name ->
            if (extension != null && !name.contains('.')) "$name.$extension" else name
        }
        store(noteId, bytes, mimeType, width, height, fileName)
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

    /** Deletes one attachment: its file goes, its record becomes a tombstone (synced). */
    suspend fun delete(id: String) = withContext(Dispatchers.IO) {
        val attachment = dao.get(id) ?: return@withContext
        file(id).delete()
        if (attachment.deletedAt == null) {
            dao.upsert(attachment.copy(deletedAt = clock(), revision = attachment.revision + 1))
        }
    }

    suspend fun deleteForNote(noteId: String) = withContext(Dispatchers.IO) {
        for (attachment in dao.forNote(noteId)) {
            file(attachment.id).delete()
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
