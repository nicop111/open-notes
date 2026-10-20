package com.example.opennotes.data.sync

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.os.Build
import android.util.Log
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.ProcessLifecycleOwner
import com.example.opennotes.data.crypto.EncryptionManager
import com.example.opennotes.data.db.AppDatabase
import com.example.opennotes.ffi.SyncDevice
import com.example.opennotes.ffi.SyncException
import com.example.opennotes.ffi.SyncListener
import com.example.opennotes.ffi.SyncListenerCallback
import com.example.opennotes.ffi.SyncListenerEvent
import com.example.opennotes.ffi.syncDevices
import com.example.opennotes.ffi.syncLogin
import com.example.opennotes.ffi.syncLogout
import com.example.opennotes.ffi.syncOnce
import com.example.opennotes.ffi.syncRegister
import com.example.opennotes.ffi.syncRemoveDevice
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.FlowPreview
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.debounce
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

/** Who this device syncs as. */
data class SyncAccountInfo(val serverUrl: String, val username: String, val deviceId: String)

sealed interface SyncStatus {
    data object Off : SyncStatus
    data object Syncing : SyncStatus
    data class UpToDate(val at: Long) : SyncStatus
    /** The server cannot be reached; changes stay on the device and go out later. */
    data class Offline(val message: String) : SyncStatus
    /** The server refused this device (logged out elsewhere): log in again. */
    data object LoggedOut : SyncStatus
    data class Failed(val message: String) : SyncStatus
}

/**
 * Sync on Android (spec/SYNC.md, decision 0009): the shared Rust engine on [RoomSyncStore].
 * Passes run one at a time on the IO dispatcher and are requested
 * - when local records become dirty (Room notices every write),
 * - by the notification WebSocket while the app is in the foreground,
 * - periodically in the background by [SyncWorker] (WorkManager, no Google services).
 */
class SyncManager(
    private val context: Context,
    db: AppDatabase,
    private val store: RoomSyncStore,
    private val encryption: EncryptionManager,
    private val scope: CoroutineScope,
) {
    private val dao = db.syncDao()
    private val engine = Mutex()
    private val requests = Channel<Unit>(Channel.CONFLATED)
    private var listener: SyncListener? = null
    @Volatile
    private var foreground = false

    val account: StateFlow<SyncAccountInfo?> = dao.observeAccount()
        .map { it?.let { a -> SyncAccountInfo(a.serverUrl, a.username, a.deviceId) } }
        .stateIn(scope, SharingStarted.Eagerly, null)

    private val _status = MutableStateFlow<SyncStatus>(SyncStatus.Off)
    val status: StateFlow<SyncStatus> = _status.asStateFlow()

    @OptIn(FlowPreview::class)
    fun start() {
        scope.launch(Dispatchers.IO) {
            for (request in requests) {
                delay(COALESCE_MS)
                runPass()
            }
        }
        // Local changes: push shortly after they are written.
        scope.launch {
            dao.observeDirtyCount().debounce(DEBOUNCE_MS).filter { it > 0 }.collect {
                if (account.value != null) requestSync()
            }
        }
        scope.launch(Dispatchers.Main) {
            ProcessLifecycleOwner.get().lifecycle.addObserver(object : DefaultLifecycleObserver {
                override fun onStart(owner: LifecycleOwner) {
                    foreground = true
                    startListener()
                    requestSync()
                }

                override fun onStop(owner: LifecycleOwner) {
                    foreground = false
                    stopListener()
                }
            })
        }
        scope.launch(Dispatchers.IO) {
            if (dao.account() != null) SyncWorker.schedule(context)
        }
        watchNetwork()
    }

    /**
     * Reacts to the network right away instead of waiting for timeouts and the listener's
     * reconnect backoff: offline as soon as the network is gone, reconnect and sync as soon as
     * one is back (e.g. Wi-Fi turned on again).
     */
    private fun watchNetwork() {
        val connectivity = context.getSystemService(ConnectivityManager::class.java) ?: return
        connectivity.registerDefaultNetworkCallback(object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) {
                if (account.value == null) return
                stopListener()
                if (foreground) startListener()
                requestSync()
            }

            override fun onLost(network: Network) {
                if (account.value == null) return
                stopListener()
                // Android may still report the lost network as active at this moment.
                val other = connectivity.activeNetwork?.takeIf { it != network }
                if (other == null) {
                    _status.value = SyncStatus.Offline("No network connection")
                } else {
                    // Another network took over (e.g. Wi-Fi → mobile data): whether the server is
                    // reachable from there (a home server is not) shows the next pass.
                    if (foreground) startListener()
                    requestSync()
                }
            }
        })
    }

    fun requestSync() {
        requests.trySend(Unit)
    }

    /** Runs a pass now and waits for it (used by [SyncWorker]). */
    suspend fun syncNow(): SyncStatus = withContext(Dispatchers.IO) {
        runPass()
        status.value
    }

    private suspend fun runPass() = engine.withLock {
        if (dao.account() == null) {
            _status.value = SyncStatus.Off
            return@withLock
        }
        // While offline, attempts (which may take until the connect timeout) keep showing
        // "offline" until one succeeds.
        if (_status.value !is SyncStatus.Offline) _status.value = SyncStatus.Syncing
        _status.value = try {
            val report = syncOnce(store)
            report.problems.forEach { Log.w(TAG, it) }
            SyncStatus.UpToDate(System.currentTimeMillis())
        } catch (e: SyncException.Unauthorized) {
            stopListener()
            SyncStatus.LoggedOut
        } catch (e: SyncException.Network) {
            SyncStatus.Offline(e.details)
        } catch (e: Exception) {
            Log.w(TAG, "sync failed", e)
            SyncStatus.Failed(e.message ?: e.toString())
        }
    }

    /** Creates an account; its password also becomes this device's encryption password. */
    suspend fun register(server: String, username: String, password: String, invite: String?) =
        join(password) { syncRegister(store, server, username, password, invite?.takeIf { it.isNotBlank() }, deviceName()) }

    /** Joins an existing account; its password also becomes this device's encryption password. */
    suspend fun login(server: String, username: String, password: String) =
        join(password) { syncLogin(store, server, username, password, deviceName()) }

    /**
     * Runs in the app scope: the screen that started it disappears as soon as the account exists,
     * which must not cancel setting the password and the first pass.
     */
    private suspend fun join(password: String, call: () -> Unit) = scope.async(Dispatchers.IO) {
        engine.withLock { call() }
        // One password for the account and the local key (decision 0008); keep the local hint.
        encryption.setPassword(password, encryption.hint)
        SyncWorker.schedule(context)
        stopListener()
        if (foreground) startListener()
        requestSync()
    }.await()

    suspend fun logout() = scope.async(Dispatchers.IO) {
        stopListener()
        engine.withLock { syncLogout(store) }
        SyncWorker.cancel(context)
        _status.value = SyncStatus.Off
    }.await()

    suspend fun devices(): List<SyncDevice> = withContext(Dispatchers.IO) { syncDevices(store) }

    suspend fun removeDevice(id: String) = withContext(Dispatchers.IO) { syncRemoveDevice(store, id) }

    private fun startListener() {
        scope.launch(Dispatchers.IO) {
            val account = dao.account() ?: return@launch
            synchronized(this@SyncManager) {
                if (listener != null) return@launch
                listener = SyncListener.start(account.serverUrl, account.token, object : SyncListenerCallback {
                    override fun onEvent(event: SyncListenerEvent) {
                        when (event) {
                            is SyncListenerEvent.Connected, is SyncListenerEvent.Seq,
                            is SyncListenerEvent.Unauthorized -> requestSync()
                            // The connection to the server broke: a pass shows at once whether
                            // the server is still reachable (and marks us offline if not).
                            is SyncListenerEvent.Disconnected -> requestSync()
                        }
                    }
                })
            }
        }
    }

    private fun stopListener() = synchronized(this) {
        listener?.stop()
        listener?.destroy()
        listener = null
    }

    private fun deviceName(): String {
        val model = Build.MODEL.orEmpty()
        val maker = Build.MANUFACTURER.orEmpty().replaceFirstChar { it.uppercase() }
        return if (model.startsWith(maker, ignoreCase = true)) model else "$maker $model".trim()
    }

    companion object {
        private const val TAG = "OpenNotesSync"
        private const val COALESCE_MS = 150L
        private const val DEBOUNCE_MS = 500L
    }
}
