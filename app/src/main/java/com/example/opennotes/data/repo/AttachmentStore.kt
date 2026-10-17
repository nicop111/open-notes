package com.example.opennotes.data.repo

import android.content.Context
import android.graphics.BitmapFactory
import android.net.Uri
import android.webkit.MimeTypeMap
import com.example.opennotes.core.model.newId
import com.example.opennotes.data.db.AttachmentDao
import com.example.opennotes.data.db.AttachmentEntity
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File
import java.security.MessageDigest

/**
 * Stores attachment bytes as plain files in app-private storage (`files/attachments/<id>`),
 * with metadata in the database. Files are immutable once written, which keeps future
 * encrypted upload/download simple (one blob per attachment id).
 */
class AttachmentStore(
    private val context: Context,
    private val dao: AttachmentDao,
    private val clock: () -> Long = System::currentTimeMillis,
) {
    private val dir: File get() = File(context.filesDir, "attachments").apply { mkdirs() }

    fun file(id: String): File = File(dir, id)

    suspend fun get(id: String): AttachmentEntity? = dao.get(id)

    /** Copies the content behind [uri] into the store and returns the new attachment. */
    suspend fun import(noteId: String, uri: Uri): AttachmentEntity = withContext(Dispatchers.IO) {
        val resolver = context.contentResolver
        var mimeType = resolver.getType(uri)
            ?: MimeTypeMap.getSingleton().getMimeTypeFromExtension(MimeTypeMap.getFileExtensionFromUrl(uri.toString()))
            ?: "application/octet-stream"
        val id = newId()
        val target = file(id)
        val digest = MessageDigest.getInstance("SHA-256")
        var size = 0L
        resolver.openInputStream(uri).use { input ->
            requireNotNull(input) { "Cannot open $uri" }
            target.outputStream().use { output ->
                val buffer = ByteArray(64 * 1024)
                while (true) {
                    val read = input.read(buffer)
                    if (read < 0) break
                    digest.update(buffer, 0, read)
                    output.write(buffer, 0, read)
                    size += read
                }
            }
        }
        var width: Int? = null
        var height: Int? = null
        if (mimeType.startsWith("image/") || mimeType == "application/octet-stream") {
            // Also sniffs images whose type the source did not report (e.g. file:// URIs).
            val options = BitmapFactory.Options().apply { inJustDecodeBounds = true }
            BitmapFactory.decodeFile(target.path, options)
            if (options.outWidth > 0) {
                width = options.outWidth
                height = options.outHeight
                options.outMimeType?.let { mimeType = it }
            }
        }
        val extension = MimeTypeMap.getSingleton().getExtensionFromMimeType(mimeType)
        val entity = AttachmentEntity(
            id = id,
            noteId = noteId,
            mimeType = mimeType,
            fileName = uri.lastPathSegment?.substringAfterLast('/')?.let { name ->
                if (extension != null && !name.contains('.')) "$name.$extension" else name
            } ?: id,
            byteSize = size,
            sha256 = digest.digest().joinToString("") { "%02x".format(it) },
            width = width,
            height = height,
            createdAt = clock(),
            deletedAt = null,
        )
        dao.upsert(entity)
        entity
    }

    /** Saves raw bytes, e.g. a drawing rendered to PNG. */
    suspend fun save(noteId: String, bytes: ByteArray, mimeType: String, width: Int?, height: Int?): AttachmentEntity =
        withContext(Dispatchers.IO) {
            val id = newId()
            file(id).writeBytes(bytes)
            val entity = AttachmentEntity(
                id = id,
                noteId = noteId,
                mimeType = mimeType,
                fileName = "$id.${MimeTypeMap.getSingleton().getExtensionFromMimeType(mimeType) ?: "bin"}",
                byteSize = bytes.size.toLong(),
                sha256 = MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) },
                width = width,
                height = height,
                createdAt = clock(),
                deletedAt = null,
            )
            dao.upsert(entity)
            entity
        }

    /** Overwrites the stored bytes atomically (write to a temp file, then rename). */
    suspend fun replaceBytes(id: String, bytes: ByteArray) = withContext(Dispatchers.IO) {
        val tmp = File(dir, "$id.tmp")
        tmp.writeBytes(bytes)
        check(tmp.renameTo(file(id))) { "Could not replace attachment $id" }
    }

    /** A plain copy for sharing with other apps (cache/exports, served by the FileProvider). */
    suspend fun exportCopy(id: String, bytes: ByteArray, fileName: String): File = withContext(Dispatchers.IO) {
        val exports = File(context.cacheDir, "exports").apply { mkdirs() }
        File(exports, fileName.ifBlank { id }).apply { writeBytes(bytes) }
    }

    suspend fun deleteForNote(noteId: String) = withContext(Dispatchers.IO) {
        for (attachment in dao.forNote(noteId)) {
            file(attachment.id).delete()
            dao.upsert(attachment.copy(deletedAt = clock(), revision = attachment.revision + 1))
        }
    }
}
