package com.example.opennotes.data.backup

import android.content.Context
import android.net.Uri
import androidx.room.withTransaction
import com.example.opennotes.core.model.BackupManifest
import com.example.opennotes.core.model.newId
import com.example.opennotes.core.model.toFfi
import com.example.opennotes.core.model.toModel
import com.example.opennotes.data.crypto.EncryptionManager
import com.example.opennotes.data.crypto.toFfi
import com.example.opennotes.data.crypto.wrongPassword
import com.example.opennotes.data.db.AppDatabase
import com.example.opennotes.data.repo.AttachmentStore
import com.example.opennotes.data.repo.NotesRepository
import com.example.opennotes.data.repo.toEntity
import com.example.opennotes.data.repo.toModel
import com.example.opennotes.ffi.AttachmentSink
import com.example.opennotes.ffi.AttachmentSource
import com.example.opennotes.ffi.BackupContents
import com.example.opennotes.ffi.BackupKey
import com.example.opennotes.ffi.BackupUnlock
import com.example.opennotes.ffi.CoreException
import com.example.opennotes.ffi.backupFormat
import com.example.opennotes.ffi.encryptedBackupMagicLength
import com.example.opennotes.ffi.exportBackupFile
import com.example.opennotes.ffi.importBackupFile
import com.example.opennotes.ffi.isEncryptedBackup
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import java.io.File

data class ImportResult(val notesAdded: Int, val notesUpdated: Int, val folders: Int)

/** The backup is encrypted and needs the encryption password it was made with. */
class BackupPasswordRequiredException : Exception("This backup is encrypted")

/**
 * Exports everything to / imports from a backup archive (spec/FORMAT.md, "Backup archive").
 * The archive format and its encryption are handled by the shared Rust core; this class collects
 * the records, supplies attachment bytes and merges imported records into the database.
 */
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
        val key = if (!encrypted) null else BackupKey(
            dataKey = checkNotNull(encryption.dataKey),
            wrappedKey = checkNotNull(encryption.passwordWrappedKey) { "Set an encryption password first" }.toFfi(),
        )
        val folders = db.folderDao().getAllIncludingDeleted().map { it.toModel() }
        val noteList = db.noteDao().getAllIncludingDeleted().map { it.toModel() }
        val attachmentList = db.attachmentDao().getAllIncludingDeleted().map { it.toModel() }
        val smartFolders = db.smartFolderDao().getAllIncludingDeleted().map { it.toModel() }
        val manifest = BackupManifest(exportedAt = clock(), noteCount = noteList.count { it.deletedAt == null })
        val contents = BackupContents(
            manifest.toFfi(),
            folders.map { it.toFfi() },
            noteList.map { it.toFfi() },
            attachmentList.map { it.toFfi() },
            smartFolders.map { it.toFfi() },
        )
        // The core writes to a file; an encrypted backup is never plain on disk.
        val temp = File(File(context.cacheDir, "exports").apply { mkdirs() }, "backup-${newId()}")
        try {
            exportBackupFile(temp.path, contents, attachmentSource(), key)
            val output = context.contentResolver.openOutputStream(target) ?: error("Cannot write to $target")
            output.use { out -> temp.inputStream().use { it.copyTo(out) } }
        } finally {
            temp.delete()
        }
        manifest.noteCount
    }

    private fun attachmentSource() = object : AttachmentSource {
        override fun read(attachmentId: String): ByteArray? = runBlocking { attachments.readBytes(attachmentId) }
    }

    /** Whether [source] is an encrypted backup (needs a password to import). */
    suspend fun isEncrypted(source: Uri): Boolean = withContext(Dispatchers.IO) {
        context.contentResolver.openInputStream(source)?.use { input ->
            isEncryptedBackup(input.readNBytes(encryptedBackupMagicLength().toInt()))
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
            val copy = File(stagingDir, "source")
            val input = context.contentResolver.openInputStream(source) ?: error("Cannot read $source")
            input.use { inp -> copy.outputStream().use { inp.copyTo(it) } }
            val unlock = if (password == null) BackupUnlock.None else BackupUnlock.Password(password)
            // Attachment bytes go straight into the (encrypted) attachment store.
            val sink = object : AttachmentSink {
                override fun write(attachmentId: String, data: ByteArray) = runBlocking {
                    if (!attachments.exists(attachmentId)) attachments.writeBytes(attachmentId, data)
                }
            }
            val contents = try {
                wrongPassword { importBackupFile(copy.path, backupFormat(), unlock, stagingDir.path, sink) }
            } catch (_: CoreException.PasswordRequired) {
                throw BackupPasswordRequiredException()
            }
            merge(contents)
        } finally {
            stagingDir.deleteRecursively()
        }
    }

    private suspend fun merge(contents: BackupContents): ImportResult {
        val folders = contents.folders.map { it.toModel() }
        var added = 0
        var updated = 0
        db.withTransaction {
            val folderDao = db.folderDao()
            for (folder in folders) {
                val local = folderDao.get(folder.id)
                if (local == null || folder.updatedAt > local.updatedAt) folderDao.upsert(folder.toEntity())
            }
            for (smart in contents.smartFolders.map { it.toModel() }) {
                val local = db.smartFolderDao().get(smart.id)
                if (local == null || smart.updatedAt > local.updatedAt) db.smartFolderDao().upsert(smart.toEntity())
            }
            for (attachment in contents.attachments.map { it.toModel() }) {
                if (db.attachmentDao().get(attachment.id) == null) db.attachmentDao().upsert(attachment.toEntity())
            }
            for (note in contents.notes.map { it.toModel() }) {
                val local = db.noteDao().get(note.id)?.toModel()
                when {
                    local == null -> { notes.importNote(note); added++ }
                    note.isNewerThan(local) -> { notes.importNote(note); updated++ }
                }
            }
        }
        return ImportResult(added, updated, folders.size)
    }
}
