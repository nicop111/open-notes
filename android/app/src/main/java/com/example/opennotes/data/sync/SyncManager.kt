package com.example.opennotes.data.sync

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.os.Build
import android.util.Log
import android.widget.Toast
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.ProcessLifecycleOwner
import com.example.opennotes.data.db.AppDatabase
import com.example.opennotes.ffi.PairingGuest
import com.example.opennotes.ffi.PairingHost
import com.example.opennotes.ffi.PendingDevice
import com.example.opennotes.ffi.SyncDevice
import com.example.opennotes.ffi.SyncException
import com.example.opennotes.ffi.SyncListener
import com.example.opennotes.ffi.SyncListenerCallback
import com.example.opennotes.ffi.SyncListenerEvent
import com.example.opennotes.ffi.normalizeServerUrl
import com.example.opennotes.ffi.SyncStorageUsage
import com.example.opennotes.ffi.syncDevices
import com.example.opennotes.ffi.syncStorageUsage
import com.example.opennotes.ffi.syncLogin
import com.example.opennotes.ffi.syncLogout
import com.example.opennotes.ffi.syncDownloadAllFiles
import com.example.opennotes.ffi.syncDownloadFile
import com.example.opennotes.ffi.syncOnce
import com.example.opennotes.ffi.syncRegenerate
import com.example.opennotes.ffi.syncRegister
import com.example.opennotes.ffi.syncRemoveDevice
import com.example.opennotes.ffi.syncSetAdminDevice
import com.example.opennotes.ffi.syncTakeOverAdmin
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
    /** The last pass ran, but the account's cloud storage is full: some changes wait here. */
    data class StorageFull(val at: Long) : SyncStatus
    /** The server cannot be reached; changes stay on the device and go out later. */
    data class Offline(val message: String) : SyncStatus
    /** The server refused this device (logged out elsewhere): add it again. */
    data object LoggedOut : SyncStatus
    /** Another device removed this phone; its sync data is gone, the notes stay. */
    data object Removed : SyncStatus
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

    private val _accountChanges = MutableStateFlow(0)

    /** Counts `account` notifications: another device added or removed a device or moved a role. */
    val accountChanges: StateFlow<Int> = _accountChanges.asStateFlow()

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
            if (report.storageFull) {
                SyncStatus.StorageFull(System.currentTimeMillis())
            } else {
                SyncStatus.UpToDate(System.currentTimeMillis())
            }
        } catch (e: SyncException.Unauthorized) {
            stopListener()
            SyncStatus.LoggedOut
        } catch (e: SyncException.Removed) {
            stopListener()
            SyncWorker.cancel(context)
            withContext(Dispatchers.Main) {
                Toast.makeText(context, "This phone was removed from sync – its notes stay here", Toast.LENGTH_LONG).show()
            }
            SyncStatus.Removed
        } catch (e: SyncException.Network) {
            SyncStatus.Offline(e.details)
        } catch (e: Exception) {
            Log.w(TAG, "sync failed", e)
            SyncStatus.Failed(e.message ?: e.toString())
        }
    }

    /**
     * Creates an account (this phone becomes its administrator device) and returns the 12 words of the
     * recovery passphrase to show once. Runs in the app scope: the screen that started it must
     * not cancel the first pass.
     */
    suspend fun register(server: String, username: String, invite: String?): List<String> =
        scope.async(Dispatchers.IO) {
            val registration = engine.withLock {
                syncRegister(store, server, username, invite?.takeIf { it.isNotBlank() }, deviceName())
            }
            joined()
            registration.passphrase
        }.await()

    /** Joins an account with its recovery passphrase. */
    /** Passphrase login; with [claimAdmin] this phone also becomes the administrator device. */
    suspend fun login(server: String, username: String, passphrase: String, claimAdmin: Boolean) = scope.async(Dispatchers.IO) {
        engine.withLock { syncLogin(store, server, username, passphrase, deviceName(), claimAdmin) }
        joined()
    }.await()

    private fun joined() {
        SyncWorker.schedule(context)
        stopListener()
        if (foreground) startListener()
        requestSync()
    }

    // Pairing (spec/SYNC.md, "Pairing"). The waiting calls block until the other device acts;
    // the screen calls `cancel()` on the host/guest when it goes away.

    /** Signed in: opens a pairing and returns the host whose code to show. */
    suspend fun offerPairing(): PairingHost = withContext(Dispatchers.IO) { PairingHost.offer(store) }

    /** Signed in: joins the pairing a new device opened, with the code it shows. */
    suspend fun acceptPairing(code: String): PairingHost = withContext(Dispatchers.IO) { PairingHost.accept(store, code) }

    suspend fun waitForDevice(host: PairingHost): PendingDevice = withContext(Dispatchers.IO) { host.waitForDevice() }

    suspend fun approve(host: PairingHost) = withContext(Dispatchers.IO) {
        host.approve(store)
        host.destroy()
    }

    /** New phone: joins with the code a synced device shows (typed or scanned). */
    suspend fun joinPairing(server: String, username: String, code: String): PairingGuest =
        withContext(Dispatchers.IO) { PairingGuest.join(server, username, code) }

    /** New phone: opens a pairing and shows its code for a synced device to type. */
    suspend fun showPairingCode(server: String, username: String): PairingGuest =
        withContext(Dispatchers.IO) { PairingGuest.offer(server, username) }

    /** New phone: waits for the approval and starts syncing (in the app scope). */
    suspend fun completePairing(guest: PairingGuest) = scope.async(Dispatchers.IO) {
        guest.complete(store, deviceName())
        guest.destroy()
        joined()
    }.await()

    suspend fun logout() = scope.async(Dispatchers.IO) {
        engine.withLock { syncLogout(store) }
        stopListener()
        SyncWorker.cancel(context)
        _status.value = SyncStatus.Off
    }.await()

    suspend fun devices(): List<SyncDevice> = withContext(Dispatchers.IO) { syncDevices(store) }

    /** What the account stores on the server and its limit (spec/SYNC.md, "Storage and quotas"). */
    /** Whether this device syncs (an account is stored), read from the database. */
    suspend fun hasAccount(): Boolean = withContext(Dispatchers.IO) { dao.account() != null }

    /**
     * Downloads one file that is not on this phone yet (decision 0018: a pass only brings
     * images); [recordType] is `attachment` or `clip`. True once it is here, false if the server
     * does not have it (yet); throws without network.
     */
    suspend fun downloadFile(recordType: String, id: String): Boolean = withContext(Dispatchers.IO) {
        syncDownloadFile(store, recordType, id)
    }

    /** Downloads every missing file (before a backup, so it is complete); without sync nothing. */
    suspend fun downloadAllFiles(): Int = withContext(Dispatchers.IO) {
        if (dao.account() == null) 0 else syncDownloadAllFiles(store).toInt()
    }

    suspend fun storageUsage(): SyncStorageUsage = withContext(Dispatchers.IO) { syncStorageUsage(store) }

    suspend fun removeDevice(id: String) = withContext(Dispatchers.IO) { syncRemoveDevice(store, id) }

    suspend fun setAdminDevice(id: String) = withContext(Dispatchers.IO) { syncSetAdminDevice(store, id) }

    suspend fun takeOverAdmin(passphrase: String) = withContext(Dispatchers.IO) { syncTakeOverAdmin(store, passphrase) }

    /**
     * New recovery passphrase and account key (administrator device only); returns the words to show
     * once. Syncs first so the rotation starts from the newest key, then re-encrypts.
     */
    suspend fun regenerate(): List<String> = scope.async(Dispatchers.IO) {
        runPass()
        val words = engine.withLock { syncRegenerate(store, emptyList()) }
        requestSync()
        words
    }.await()

    /** `notes.example.org` → `https://notes.example.org`. */
    fun normalize(server: String): String = normalizeServerUrl(server)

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
                            // Devices or roles changed: screens reload them; a pass notices if
                            // this phone was removed.
                            is SyncListenerEvent.AccountChanged -> {
                                _accountChanges.value++
                                requestSync()
                            }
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
