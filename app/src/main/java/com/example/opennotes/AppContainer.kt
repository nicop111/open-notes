package com.example.opennotes

import android.content.Context
import com.example.opennotes.data.backup.BackupManager
import com.example.opennotes.data.backup.NoteSharing
import com.example.opennotes.data.crypto.LockManager
import com.example.opennotes.data.db.AppDatabase
import com.example.opennotes.data.repo.AttachmentStore
import com.example.opennotes.data.repo.NotesRepository
import com.example.opennotes.data.settings.SettingsRepository

/** Manual dependency container; small enough that a DI framework is not worth it yet. */
class AppContainer(context: Context) {
    val database: AppDatabase = AppDatabase.create(context)
    val attachments = AttachmentStore(context, database.attachmentDao())
    val lock = LockManager(context)
    val notes = NotesRepository(database, attachments, lock)
    val settings = SettingsRepository(context)
    val backup = BackupManager(context, database, notes, attachments)
    val sharing = NoteSharing(context, database, notes, attachments)
}
