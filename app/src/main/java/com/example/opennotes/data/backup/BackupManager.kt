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
import com.example.opennotes.data.crypto.Aead
import com.example.opennotes.data.crypto.EncryptionManager
import com.example.opennotes.data.crypto.PasswordWrappedKey
import com.example.opennotes.data.db.AppDatabase
import com.example.opennotes.data.repo.AttachmentStore
import com.example.opennotes.data.repo.NotesRepository
import com.example.opennotes.data.repo.toEntity
import com.example.opennotes.data.repo.toModel
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable
import kotlinx.serialization.builtins.ListSerializer
import java.io.BufferedInputStream
import java.io.File
import java.io.InputStream
import java.io.OutputStream
import java.util.zip.ZipEntry
import java.util.zip.ZipInputStream
import java.util.zip.ZipOutputStream
import javax.crypto.Cipher
import javax.crypto.CipherInputStream
import javax.crypto.CipherOutputStream

data class ImportResult(val notesAdded: Int, val notesUpdated: Int, val folders: Int)

/** The backup is encrypted and needs the encryption password it was made with. */
class BackupPasswordRequiredException : Exception("This backup is encrypted")

/**
 * Header of an encrypted backup. The file is `MAGIC` + this JSON + "\n" + 12 byte nonce +
 * AES-256-GCM(dataKey, plain backup zip) with the tag at the end. [key] is the data key
 * protected by the encryption password, so the password alone opens the backup on any device.
 */
@Serializable
data class EncryptedBackupHeader(
    val format: String = "open-notes-encrypted-backup",
    val version: Int = 1,
    val key: PasswordWrappedKey,
)

/** Exports everything to / imports from a zip archive described in [BackupManifest]. */
class BackupManager(
    private val context: Context,
    private val db: AppDatabase,
    private val notes: NotesRepository,
    private val attachments: AttachmentStore,
    private val encryption: EncryptionManager,
    private val clock: () -> Long = System::currentTimeMillis,
) {
    /**
     * Writes a backup to [target]. Encrypted backups are protected by the encryption password
     * (which must have been set); unencrypted ones are a plain zip readable by anything.
     */
    suspend fun export(target: Uri, encrypted: Boolean): Int = withContext(Dispatchers.IO) {
        val output = context.contentResolver.openOutputStream(target) ?: error("Cannot write to $target")
        output.buffered().use { out ->
            if (!encrypted) return@withContext writeZip(out)
            val wrappedKey = checkNotNull(encryption.passwordWrappedKey) { "Set an encryption password first" }
            val dataKey = checkNotNull(encryption.dataKey)
            out.write(MAGIC)
            out.write(NoteJson.encodeToString(EncryptedBackupHeader.serializer(), EncryptedBackupHeader(key = wrappedKey)).toByteArray())
            out.write('\n'.code)
            val nonce = Aead.randomBytes(Aead.NONCE_BYTES)
            out.write(nonce)
            val cipherStream = CipherOutputStream(NonClosing(out), Aead.cipher(Cipher.ENCRYPT_MODE, dataKey, nonce))
            cipherStream.use { writeZip(it) }
        }
    }

    private suspend fun writeZip(out: OutputStream): Int {
        val folders = db.folderDao().getAllIncludingDeleted().map { it.toModel() }
        val noteList = db.noteDao().getAllIncludingDeleted().map { it.toModel() }
        val attachmentList = db.attachmentDao().getAllIncludingDeleted().map { it.toModel() }
        val smartFolders = db.smartFolderDao().getAllIncludingDeleted().map { it.toModel() }
        val manifest = BackupManifest(exportedAt = clock(), noteCount = noteList.count { it.deletedAt == null })
        val zip = ZipOutputStream(NonClosing(out))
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
        for (attachment in attachmentList) {
            if (attachment.deletedAt != null) continue
            val bytes = attachments.readBytes(attachment.id) ?: continue
            zip.putNextEntry(ZipEntry("attachments/${attachment.id}"))
            zip.write(bytes)
            zip.closeEntry()
        }
        zip.finish()
        return manifest.noteCount
    }

    /** Whether [source] is an encrypted backup (needs a password to import). */
    suspend fun isEncrypted(source: Uri): Boolean = withContext(Dispatchers.IO) {
        context.contentResolver.openInputStream(source)?.use { input ->
            val head = ByteArray(MAGIC.size)
            input.readNBytes(head, 0, head.size) == head.size && head.contentEquals(MAGIC)
        } ?: false
    }

    /**
     * Merges a backup into the local database. Records are matched by id; the newer version
     * (by `updatedAt`) wins, so importing the same backup twice is harmless.
     * Encrypted backups need [password], otherwise [BackupPasswordRequiredException] is thrown.
     */
    suspend fun import(source: Uri, password: String? = null): ImportResult = withContext(Dispatchers.IO) {
        val stagingDir = File(context.cacheDir, "import").apply { deleteRecursively(); mkdirs() }
        try {
            val input = context.contentResolver.openInputStream(source) ?: error("Cannot read $source")
            BufferedInputStream(input).use { buffered ->
                buffered.mark(MAGIC.size)
                val head = ByteArray(MAGIC.size)
                val isEncrypted = buffered.readNBytes(head, 0, head.size) == head.size && head.contentEquals(MAGIC)
                if (!isEncrypted) {
                    buffered.reset()
                    return@withContext importZip(buffered, stagingDir)
                }
                if (password == null) throw BackupPasswordRequiredException()
                val header = NoteJson.decodeFromString(EncryptedBackupHeader.serializer(), buffered.readLine())
                val dataKey = encryption.unwrapWithPassword(header.key, password)
                val nonce = ByteArray(Aead.NONCE_BYTES).also { buffered.readNBytes(it, 0, it.size) }
                // Decrypt to a temporary file first: GCM only authenticates at the very end.
                val plainZip = File(stagingDir, "backup.zip")
                CipherInputStream(buffered, Aead.cipher(Cipher.DECRYPT_MODE, dataKey, nonce)).use { decrypted ->
                    plainZip.outputStream().use { decrypted.copyTo(it) }
                }
                plainZip.inputStream().buffered().use { importZip(it, stagingDir) }
            }
        } finally {
            stagingDir.deleteRecursively()
        }
    }

    private suspend fun importZip(input: InputStream, stagingDir: File): ImportResult {
        var manifest: BackupManifest? = null
        var folders = emptyList<Folder>()
        var noteList = emptyList<Note>()
        var attachmentList = emptyList<Attachment>()
        var smartFolders = emptyList<SmartFolder>()
        val staged = mutableMapOf<String, File>()

        val zip = ZipInputStream(input)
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
                if (file != null && attachments.readBytes(attachment.id) == null) attachments.writeBytes(attachment.id, file.readBytes())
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
        return ImportResult(added, updated, folders.size)
    }

    companion object {
        val MAGIC = "OPENNOTES-ENCRYPTED-BACKUP\n".toByteArray()
    }
}

private fun ZipInputStream.readText(): String = readBytes().toString(Charsets.UTF_8)

private fun InputStream.readLine(): String {
    val bytes = java.io.ByteArrayOutputStream()
    while (true) {
        val b = read()
        if (b < 0 || b == '\n'.code) break
        bytes.write(b)
    }
    return bytes.toString(Charsets.UTF_8)
}

/** Lets nested streams be closed without closing the underlying one. */
private class NonClosing(out: OutputStream) : java.io.FilterOutputStream(out) {
    override fun write(b: ByteArray, off: Int, len: Int) = out.write(b, off, len)
    override fun close() = flush()
}
