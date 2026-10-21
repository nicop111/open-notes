package com.example.opennotes

import android.app.Application
import com.example.opennotes.data.crypto.EncryptionManager
import com.example.opennotes.data.crypto.EncryptionMigration
import com.example.opennotes.data.repo.AttachmentStore
import com.example.opennotes.data.settings.SettingsRepository
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** What the app is doing before the (encrypted) data can be shown. */
sealed interface StartState {
    data class Loading(val message: String) : StartState
    /** The device key is gone (e.g. restored phone backup): the recovery password is needed once. */
    data object NeedsPassword : StartState
    data class Failed(val message: String) : StartState
    data object Ready : StartState
}

class OpenNotesApp : Application() {
    val settings by lazy { SettingsRepository(this) }
    val encryption by lazy { EncryptionManager(this) }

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
                _startState.value = if (encryption.hasPassword) StartState.NeedsPassword
                else StartState.Failed("The key of your encrypted notes is no longer available on this device.")
                return
            }
            openContainer()
        } catch (e: Exception) {
            _startState.value = StartState.Failed(e.message ?: e.toString())
        }
    }

    /** Used when the device key was lost: unlocks with the recovery password and re-protects the key. */
    suspend fun recoverWithPassword(password: String): Boolean {
        if (!encryption.recoverWithPassword(password)) return false
        withContext(Dispatchers.IO) { openContainer() }
        return true
    }

    private fun openContainer() {
        AttachmentStore.clearTemporaryFiles(this)
        container = AppContainer(this, checkNotNull(encryption.dataKey), settings, encryption, appScope)
        container.sync.start()
        container.clipboard.start()
        _startState.value = StartState.Ready
        appScope.launch { container.notes.purgeExpiredTrash() }
    }
}
