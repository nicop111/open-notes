package com.example.opennotes.data.backup

import android.content.Context
import android.net.Uri
import com.example.opennotes.core.model.Attachment
import com.example.opennotes.core.model.AttachmentBlock
import com.example.opennotes.core.model.BackupManifest
import com.example.opennotes.core.model.Note
import com.example.opennotes.core.model.NoteJson
import com.example.opennotes.data.db.AppDatabase
import com.example.opennotes.data.repo.AttachmentStore
import com.example.opennotes.data.repo.NotesRepository
import com.example.opennotes.data.repo.toModel
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.builtins.ListSerializer
import java.io.File
import java.util.zip.ZipEntry
import java.util.zip.ZipInputStream
import java.util.zip.ZipOutputStream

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
        ZipOutputStream(file.outputStream().buffered()).use { zip ->
            fun put(path: String, bytes: ByteArray) {
                zip.putNextEntry(ZipEntry(path))
                zip.write(bytes)
                zip.closeEntry()
            }
            val manifest = BackupManifest(format = BackupManifest.NOTE_FORMAT, exportedAt = clock(), noteCount = 1)
            put("manifest.json", NoteJson.encodeToString(BackupManifest.serializer(), manifest).toByteArray())
            put("notes.json", NoteJson.encodeToString(ListSerializer(Note.serializer()), listOf(note)).toByteArray())
            put(
                "attachments.json",
                NoteJson.encodeToString(
                    ListSerializer(Attachment.serializer()),
                    attachmentRecords.map { it.toModel().copy(encrypted = false) },
                ).toByteArray(),
            )
            for (attachment in attachmentRecords) {
                val bytes = notes.attachmentBytes(attachment.id) ?: continue
                put("attachments/${attachment.id}", bytes)
            }
        }
        file
    }

    /** Imports a shared note as a new note in the default folder and returns its id. */
    suspend fun importNote(source: Uri): String = withContext(Dispatchers.IO) {
        var manifest: BackupManifest? = null
        var noteList = emptyList<Note>()
        var attachmentList = emptyList<Attachment>()
        val blobs = mutableMapOf<String, ByteArray>()
        val input = context.contentResolver.openInputStream(source) ?: error("Cannot read file")
        try {
            ZipInputStream(input.buffered()).use { zip ->
                while (true) {
                    val entry = zip.nextEntry ?: break
                    when {
                        entry.name == "manifest.json" ->
                            manifest = NoteJson.decodeFromString(BackupManifest.serializer(), zip.readBytes().decodeToString())
                        entry.name == "notes.json" ->
                            noteList = NoteJson.decodeFromString(ListSerializer(Note.serializer()), zip.readBytes().decodeToString())
                        entry.name == "attachments.json" ->
                            attachmentList = NoteJson.decodeFromString(ListSerializer(Attachment.serializer()), zip.readBytes().decodeToString())
                        entry.name.startsWith("attachments/") -> blobs[entry.name.removePrefix("attachments/")] = zip.readBytes()
                    }
                }
            }
        } catch (e: Exception) {
            throw NotAnOpenNotesFileException("Not an Open Notes file")
        }
        val m = manifest ?: throw NotAnOpenNotesFileException("Not an Open Notes file")
        if (m.format != BackupManifest.NOTE_FORMAT) throw NotAnOpenNotesFileException("Not a shared note (${m.format})")
        if (m.version > BackupManifest.VERSION) throw NotAnOpenNotesFileException("Shared from a newer app version")
        val note = noteList.firstOrNull() ?: throw NotAnOpenNotesFileException("The file contains no note")

        val newNoteId = notes.createNote(folderId = null)
        val idMap = mutableMapOf<String, String>()
        for (attachment in attachmentList) {
            val bytes = blobs[attachment.id] ?: continue
            val saved = attachments.save(newNoteId, bytes, attachment.mimeType, attachment.width, attachment.height)
            idMap[attachment.id] = saved.id
        }
        notes.saveDocument(newNoteId, note.document.mapAttachmentIds { idMap[it] ?: it })
        newNoteId
    }
}
