package com.example.opennotes

import android.app.Application
import com.example.opennotes.data.crypto.EncryptionManager
import com.example.opennotes.data.crypto.EncryptionMigration
import com.example.opennotes.data.repo.AttachmentStore
import com.example.opennotes.data.settings.SettingsRepository
import com.example.opennotes.data.update.UpdateManager
import com.example.opennotes.data.update.UpdateWorker
import com.example.opennotes.data.sync.SyncStatus
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** What the app is doing before the (encrypted) data can be shown. */
sealed interface StartState {
    data class Loading(val message: String) : StartState
    /**
     * The device key is gone (the data came from another phone): the encrypted data can't be
     * opened here. The user starts over; sync or a backup bring the notes back.
     */
    data object KeyLost : StartState
    data class Failed(val message: String) : StartState
    data object Ready : StartState
}

class OpenNotesApp : Application() {
    val settings by lazy { SettingsRepository(this) }
    val encryption by lazy { EncryptionManager(this) }
    /** Updates from the GitHub releases (decision 0023); independent of the notes database. */
    val updates by lazy { UpdateManager(this, settings, appScope) }

    /** Database-backed services; available once [startState] is [StartState.Ready]. */
    lateinit var container: AppContainer
        private set

    /** Scope for work that must outlive a screen, e.g. saving a note after leaving the editor. */
    val appScope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    private val _startState = MutableStateFlow<StartState>(StartState.Loading("Opening notes…"))
    val startState: StateFlow<StartState> = _startState.asStateFlow()

    override fun onCreate() {
        super.onCreate()
        appScope.launch(Dispatchers.IO) { start() }
        UpdateWorker.schedule(this)
        updates.checkInBackground()
    }

    private fun start() {
        try {
            // Leftover of the per-note lock of older versions (replaced by all-data encryption).
            java.io.File(filesDir, "datastore/lock.preferences_pb").delete()
            val migration = EncryptionMigration(this, encryption)
            migration.recover()
            if (!encryption.isSetUp) {
                // First start, or data from a version without encryption: encrypt it once.
                if (migration.hasUnencryptedData) _startState.value = StartState.Loading("Encrypting your notes…")
                migration.encryptExistingData()
            }
            if (encryption.dataKey == null && !encryption.loadWithDeviceKey()) {
                _startState.value = StartState.KeyLost
                return
            }
            openContainer()
        } catch (e: Exception) {
            _startState.value = StartState.Failed(e.message ?: e.toString())
        }
    }

    /** After [StartState.KeyLost]: deletes the unreadable data and starts with an empty app. */
    suspend fun startOver() = withContext(Dispatchers.IO) {
        encryption.startOver(this@OpenNotesApp)
        _startState.value = StartState.Loading("Opening notes…")
        start()
    }

    private fun openContainer() {
        AttachmentStore.clearTemporaryFiles(this)
        container = AppContainer(this, checkNotNull(encryption.dataKey), settings, encryption, appScope)
        container.sync.start()
        container.clipboard.start()
        _startState.value = StartState.Ready
        appScope.launch { container.notes.purgeExpiredTrash() }
        // Bytes kept for undo when the app ended with a note open (decision 0015).
        appScope.launch { container.notes.forgetDeletedAttachmentBytes() }
        appScope.launch {
            // Leftover images and files (decision 0015); with sync after a complete pass, so a
            // note that refers to one isn't still on its way. Dirty tombstones sync by themselves.
            if (container.sync.hasAccount()) {
                container.sync.status.first { it is SyncStatus.UpToDate || it is SyncStatus.StorageFull }
            }
            container.notes.sweepUnusedAttachments()
        }
    }
}
