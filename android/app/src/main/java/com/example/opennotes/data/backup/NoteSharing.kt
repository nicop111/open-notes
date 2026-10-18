package com.example.opennotes.data.backup

import android.content.Context
import android.net.Uri
import com.example.opennotes.core.model.AttachmentBlock
import com.example.opennotes.core.model.BackupManifest
import com.example.opennotes.core.model.toFfi
import com.example.opennotes.core.model.toModel
import com.example.opennotes.data.db.AppDatabase
import com.example.opennotes.data.repo.AttachmentStore
import com.example.opennotes.data.repo.NotesRepository
import com.example.opennotes.data.repo.toModel
import com.example.opennotes.ffi.AttachmentSink
import com.example.opennotes.ffi.AttachmentSource
import com.example.opennotes.ffi.BackupContents
import com.example.opennotes.ffi.BackupUnlock
import com.example.opennotes.ffi.CoreException
import com.example.opennotes.ffi.exportBackupFile
import com.example.opennotes.ffi.importBackupFile
import com.example.opennotes.ffi.noteFormat
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import java.io.File

class NotAnOpenNotesFileException(message: String) : Exception(message)

/**
 * Sharing single notes between Open Notes users as ".opennote" files (until sync exists).
 * The file uses the backup layout with one note; it is always decrypted, because the user
 * explicitly chose to share it. Importing creates an independent copy with new ids.
 */
class NoteSharing(
    private val context: Context,
    private val db: AppDatabase,
    private val notes: NotesRepository,
    private val attachments: AttachmentStore,
    private val clock: () -> Long = System::currentTimeMillis,
) {
    suspend fun exportNote(noteId: String): File = withContext(Dispatchers.IO) {
        val entity = db.noteDao().get(noteId) ?: error("Note not found")
        val document = notes.getDocument(noteId) ?: error("Note not found")
        val referenced = document.blocks.filterIsInstance<AttachmentBlock>().map { it.attachmentId }.toSet()
        val attachmentRecords = db.attachmentDao().forNote(noteId).filter { it.id in referenced }
        val note = entity.toModel().copy(document = document, locked = null, folderId = null, pinned = false, trashedAt = null)

        val dir = File(context.cacheDir, "exports").apply { mkdirs() }
        val name = note.title.replace(Regex("""[^\p{L}\p{N} _-]"""), "").trim().take(60).ifEmpty { "Note" }
        val file = File(dir, "$name.opennote")
        val manifest = BackupManifest(format = BackupManifest.NOTE_FORMAT, exportedAt = clock(), noteCount = 1)
        val contents = BackupContents(
            manifest = manifest.toFfi(),
            folders = emptyList(),
            notes = listOf(note.toFfi()),
            attachments = attachmentRecords.map { it.toModel().copy(encrypted = false).toFfi() },
            smartFolders = emptyList(),
        )
        val source = object : AttachmentSource {
            override fun read(attachmentId: String): ByteArray? = runBlocking { notes.attachmentBytes(attachmentId) }
        }
        exportBackupFile(file.path, contents, source, null)
        file
    }

    /** Imports a shared note as a new note in the default folder and returns its id. */
    suspend fun importNote(source: Uri): String = withContext(Dispatchers.IO) {
        val stagingDir = File(context.cacheDir, "import").apply { deleteRecursively(); mkdirs() }
        try {
            val copy = File(stagingDir, "source")
            val input = context.contentResolver.openInputStream(source) ?: error("Cannot read file")
            input.use { inp -> copy.outputStream().use { inp.copyTo(it) } }
            val blobs = mutableMapOf<String, ByteArray>()
            val sink = object : AttachmentSink {
                override fun write(attachmentId: String, data: ByteArray) {
                    blobs[attachmentId] = data
                }
            }
            val contents = try {
                importBackupFile(copy.path, noteFormat(), BackupUnlock.None, stagingDir.path, sink)
            } catch (e: CoreException) {
                throw NotAnOpenNotesFileException(
                    when (e) {
                        is CoreException.Unsupported -> "Shared from a newer app version"
                        else -> "Not an Open Notes file"
                    },
                )
            }
            val note = contents.notes.first().toModel()

            val newNoteId = notes.createNote(folderId = null)
            val idMap = mutableMapOf<String, String>()
            for (attachment in contents.attachments) {
                val bytes = blobs[attachment.id] ?: continue
                val saved = attachments.save(newNoteId, bytes, attachment.mimeType, attachment.width, attachment.height)
                idMap[attachment.id] = saved.id
            }
            notes.saveDocument(newNoteId, note.document.mapAttachmentIds { idMap[it] ?: it })
            newNoteId
        } finally {
            stagingDir.deleteRecursively()
        }
    }
}
