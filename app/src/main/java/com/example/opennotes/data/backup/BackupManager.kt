package com.example.opennotes.data.backup

import android.content.Context
import android.net.Uri
import androidx.room.withTransaction
import com.example.opennotes.core.model.Attachment
import com.example.opennotes.core.model.BackupManifest
import com.example.opennotes.core.model.Folder
import com.example.opennotes.core.model.Note
import com.example.opennotes.core.model.NoteJson
import com.example.opennotes.core.model.SmartFolder
import com.example.opennotes.data.db.AppDatabase
import com.example.opennotes.data.repo.AttachmentStore
import com.example.opennotes.data.repo.NotesRepository
import com.example.opennotes.data.repo.toEntity
import com.example.opennotes.data.repo.toModel
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.builtins.ListSerializer
import java.io.File
import java.util.zip.ZipEntry
import java.util.zip.ZipInputStream
import java.util.zip.ZipOutputStream

data class ImportResult(val notesAdded: Int, val notesUpdated: Int, val folders: Int)

/** Exports everything to / imports from a zip archive described in [BackupManifest]. */
class BackupManager(
    private val context: Context,
    private val db: AppDatabase,
    private val notes: NotesRepository,
    private val attachments: AttachmentStore,
    private val clock: () -> Long = System::currentTimeMillis,
) {
    suspend fun export(target: Uri): Int = withContext(Dispatchers.IO) {
        val folders = db.folderDao().getAllIncludingDeleted().map { it.toModel() }
        val noteList = db.noteDao().getAllIncludingDeleted().map { it.toModel() }
        val attachmentList = db.attachmentDao().getAllIncludingDeleted().map { it.toModel() }
        val smartFolders = db.smartFolderDao().getAllIncludingDeleted().map { it.toModel() }
        val manifest = BackupManifest(exportedAt = clock(), noteCount = noteList.count { it.deletedAt == null })

        val output = context.contentResolver.openOutputStream(target) ?: error("Cannot write to $target")
        ZipOutputStream(output.buffered()).use { zip ->
            fun json(name: String, text: String) {
                zip.putNextEntry(ZipEntry(name))
                zip.write(text.toByteArray())
                zip.closeEntry()
            }
            json("manifest.json", NoteJson.encodeToString(BackupManifest.serializer(), manifest))
            json("folders.json", NoteJson.encodeToString(ListSerializer(Folder.serializer()), folders))
            json("notes.json", NoteJson.encodeToString(ListSerializer(Note.serializer()), noteList))
            json("attachments.json", NoteJson.encodeToString(ListSerializer(Attachment.serializer()), attachmentList))
            json("smartFolders.json", NoteJson.encodeToString(ListSerializer(SmartFolder.serializer()), smartFolders))
            for (smart in smartFolders) {
                val local = db.smartFolderDao().get(smart.id)
                if (local == null || smart.updatedAt > local.updatedAt) db.smartFolderDao().upsert(smart.toEntity())
            }
            for (attachment in attachmentList) {
                val file = attachments.file(attachment.id)
                if (attachment.deletedAt != null || !file.exists()) continue
                zip.putNextEntry(ZipEntry("attachments/${attachment.id}"))
                file.inputStream().use { it.copyTo(zip) }
                zip.closeEntry()
            }
        }
        manifest.noteCount
    }

    /**
     * Merges a backup into the local database. Records are matched by id; the newer version
     * (by `updatedAt`) wins, so importing the same backup twice is harmless.
     */
    suspend fun import(source: Uri): ImportResult = withContext(Dispatchers.IO) {
        var manifest: BackupManifest? = null
        var folders = emptyList<Folder>()
        var noteList = emptyList<Note>()
        var attachmentList = emptyList<Attachment>()
        var smartFolders = emptyList<SmartFolder>()
        val staged = mutableMapOf<String, File>()
        val stagingDir = File(context.cacheDir, "import").apply { deleteRecursively(); mkdirs() }

        val input = context.contentResolver.openInputStream(source) ?: error("Cannot read $source")
        ZipInputStream(input.buffered()).use { zip ->
            while (true) {
                val entry = zip.nextEntry ?: break
                val name = entry.name
                when {
                    name == "manifest.json" -> manifest = NoteJson.decodeFromString(BackupManifest.serializer(), zip.readText())
                    name == "folders.json" -> folders = NoteJson.decodeFromString(ListSerializer(Folder.serializer()), zip.readText())
                    name == "notes.json" -> noteList = NoteJson.decodeFromString(ListSerializer(Note.serializer()), zip.readText())
                    name == "smartFolders.json" -> smartFolders = NoteJson.decodeFromString(ListSerializer(SmartFolder.serializer()), zip.readText())
                    name == "attachments.json" -> attachmentList = NoteJson.decodeFromString(ListSerializer(Attachment.serializer()), zip.readText())
                    name.startsWith("attachments/") -> {
                        val id = name.removePrefix("attachments/")
                        // Ids are UUIDs; reject anything that could escape the staging directory.
                        if (!id.matches(Regex("[A-Za-z0-9-]+"))) continue
                        val file = File(stagingDir, id)
                        file.outputStream().use { zip.copyTo(it) }
                        staged[id] = file
                    }
                }
            }
        }
        val m = manifest ?: error("Not an Open Notes backup")
        require(m.format == BackupManifest.FORMAT) { "Unknown backup format ${m.format}" }
        require(m.version <= BackupManifest.VERSION) { "Backup was created by a newer version of the app" }

        var added = 0
        var updated = 0
        db.withTransaction {
            val folderDao = db.folderDao()
            for (folder in folders) {
                val local = folderDao.get(folder.id)
                if (local == null || folder.updatedAt > local.updatedAt) folderDao.upsert(folder.toEntity())
            }
            for (smart in smartFolders) {
                val local = db.smartFolderDao().get(smart.id)
                if (local == null || smart.updatedAt > local.updatedAt) db.smartFolderDao().upsert(smart.toEntity())
            }
            for (attachment in attachmentList) {
                val file = staged[attachment.id]
                if (file != null && !attachments.file(attachment.id).exists()) file.copyTo(attachments.file(attachment.id))
                if (db.attachmentDao().get(attachment.id) == null) db.attachmentDao().upsert(attachment.toEntity())
            }
            for (note in noteList) {
                val local = db.noteDao().get(note.id)?.toModel()
                when {
                    local == null -> { notes.importNote(note); added++ }
                    note.isNewerThan(local) -> { notes.importNote(note); updated++ }
                }
            }
        }
        stagingDir.deleteRecursively()
        ImportResult(added, updated, folders.size)
    }
}

private fun ZipInputStream.readText(): String = readBytes().toString(Charsets.UTF_8)
