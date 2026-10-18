package com.example.opennotes.data.crypto

import android.content.Context
import com.example.opennotes.data.db.AppDatabase
import com.example.opennotes.data.db.DatabaseEncryption
import java.io.File

/**
 * One-time conversion of unencrypted data (from older app versions) to encrypted data.
 *
 * Everything is first written to new files next to the live data (database copy, attachment
 * folder, pending key file). When all of that is complete a "ready" marker is written; then the
 * files are swapped in. [recover] rolls an interrupted conversion back if the marker is missing
 * (the conversion simply runs again) and finishes it if the marker exists, so the encrypted data
 * and its key are never separated.
 */
class EncryptionMigration(private val context: Context, private val encryption: EncryptionManager) {
    private val files = context.filesDir
    private val newDb get() = context.getDatabasePath("open-notes-migrating.db")
    private val newAttachments get() = File(files, "attachments-migrating")
    private val oldAttachments get() = File(files, "attachments-old")
    private val liveAttachments get() = File(files, "attachments")
    private val readyMarker get() = File(files, "encryption-migration.ready")

    val hasUnencryptedData: Boolean
        get() = !encryption.isSetUp && context.getDatabasePath(AppDatabase.NAME).exists()

    /** Sets up the data key and encrypts existing data, if any. */
    fun encryptExistingData() {
        val key = encryption.preparePendingKey()
        if (context.getDatabasePath(AppDatabase.NAME).exists()) {
            recodeAttachments(key)
            val plain = AppDatabase.create(context, key = null)
            DatabaseEncryption.exportCopy(plain, newDb, key)
        }
        readyMarker.createNewFile()
        finish()
    }

    /** Swaps the prepared files in and activates the key; every step is safe to repeat. */
    private fun finish() {
        if (newDb.exists()) DatabaseEncryption.swapIn(context, newDb)
        if (newAttachments.exists()) swapAttachments()
        encryption.commitPendingKey()
        readyMarker.delete()
    }

    private fun recodeAttachments(key: ByteArray) {
        newAttachments.deleteRecursively()
        newAttachments.mkdirs()
        for (f in liveAttachments.listFiles().orEmpty()) {
            if (f.name.endsWith(".tmp")) continue
            File(newAttachments, f.name).writeBytes(Aead.encrypt(key, f.readBytes()))
        }
    }

    private fun swapAttachments() {
        oldAttachments.deleteRecursively()
        if (liveAttachments.exists()) check(liveAttachments.renameTo(oldAttachments)) { "Could not move attachments" }
        check(newAttachments.renameTo(liveAttachments)) { "Could not move attachments" }
        oldAttachments.deleteRecursively()
    }

    /** Cleans up after an interrupted conversion (call before opening the database). */
    fun recover() {
        if (readyMarker.exists()) {
            finish()
            return
        }
        newDb.delete()
        newAttachments.deleteRecursively()
        if (!liveAttachments.exists() && oldAttachments.exists()) oldAttachments.renameTo(liveAttachments)
        oldAttachments.deleteRecursively()
        encryption.discardPendingKey()
    }
}
