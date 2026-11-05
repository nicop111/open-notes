package com.example.opennotes

import android.content.Context
import com.example.opennotes.data.backup.BackupManager
import com.example.opennotes.data.backup.NoteSharing
import com.example.opennotes.data.crypto.EncryptionManager
import com.example.opennotes.data.db.AppDatabase
import com.example.opennotes.data.repo.AttachmentStore
import com.example.opennotes.data.repo.NotesRepository
import com.example.opennotes.data.clipboard.ClipboardRepository
import com.example.opennotes.data.settings.SettingsRepository
import com.example.opennotes.data.settings.SyncedSettingsRepository
import com.example.opennotes.data.sync.RoomSyncStore
import com.example.opennotes.data.sync.SyncManager
import kotlinx.coroutines.CoroutineScope

/** Manual dependency container for everything that needs the (encrypted) database. */
class AppContainer(
    context: Context,
    dataKey: ByteArray,
    val settings: SettingsRepository,
    val encryption: EncryptionManager,
    scope: CoroutineScope,
) {
    val database: AppDatabase = AppDatabase.create(context, dataKey)
    val attachments = AttachmentStore(context, database.attachmentDao(), dataKey)
    val notes = NotesRepository(database, attachments)
    val backup = BackupManager(context, database, notes, attachments, encryption)
    val sharing = NoteSharing(context, database, notes, attachments)
    val sync = SyncManager(context, database, RoomSyncStore(database, attachments), settings, scope)
    /** Settings synced between devices; [settings] keeps the device's own ones. */
    val syncedSettings = SyncedSettingsRepository(database)
    val clipboard = ClipboardRepository(context, database, attachments, syncedSettings, scope)
}
