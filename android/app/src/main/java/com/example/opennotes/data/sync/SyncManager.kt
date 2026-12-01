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
import com.example.opennotes.data.settings.SettingsRepository
import com.example.opennotes.ffi.ChangedRecord
import com.example.opennotes.ffi.GroupChange
import com.example.opennotes.ffi.LanPairingMember
import com.example.opennotes.ffi.LanPairingNew
import com.example.opennotes.ffi.LanPeer
import com.example.opennotes.ffi.lanPairingJoin
import com.example.opennotes.ffi.localGroupCreate
import com.example.opennotes.ffi.localGroupDevices
import com.example.opennotes.ffi.localGroupIsAdmin
import com.example.opennotes.ffi.localGroupLeave
import com.example.opennotes.ffi.localGroupRegenerate
import com.example.opennotes.ffi.localGroupRemoveDevice
import com.example.opennotes.ffi.localGroupTakeOver
import com.example.opennotes.ffi.parseLanPairingQr
import com.example.opennotes.ffi.syncConnectServer
import com.example.opennotes.ffi.syncLeaveServer
import kotlinx.coroutines.flow.first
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

/** Who this device syncs as; [local] = a local group without a server (decision 0021). */
data class SyncAccountInfo(val serverUrl: String, val username: String, val deviceId: String) {
    val local: Boolean get() = serverUrl.isEmpty()
}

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
    private val settings: SettingsRepository,
    private val scope: CoroutineScope,
) {
    private val dao = db.syncDao()
    private val engine = Mutex()
    private val requests = Channel<Unit>(Channel.CONFLATED)
    /** LAN passes only (spec/SYNC.md, "Latency": no server timing in between). */
    private val lanRequests = Channel<Unit>(Channel.CONFLATED)

    /** LAN sync (decision 0021): the core's session plus `NsdManager` discovery. */
    val lan = LanManager(context, store, object : LanEvents {
        override fun hostChanged() {
            lanRequests.trySend(Unit)
        }

        // A peer wrote here: Room refreshes the screens; the server gets it with the next pass.
        override fun written(records: List<ChangedRecord>) = requestSync()

        override fun groupChanged(change: GroupChange) {
            scope.launch(Dispatchers.IO) { onGroupChanged(change) }
        }
    })

    /** Devices connected over the local network. */
    val peers: StateFlow<List<LanPeer>> = lan.peers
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
        scope.launch(Dispatchers.IO) {
            for (request in lanRequests) {
                delay(LAN_COALESCE_MS)
                engine.withLock { lanPass() }
            }
        }
        // LAN: a write here reaches the clients at once and goes to the hosts within ~20 ms.
        scope.launch {
            dao.observeDirtyCount().debounce(LAN_COALESCE_MS).collect {
                if (lan.running) {
                    lan.notifyChanged()
                    lanRequests.trySend(Unit)
                }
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
                    startLan()
                    requestSync()
                }

                override fun onStop(owner: LifecycleOwner) {
                    foreground = false
                    stopListener()
                    scope.launch(Dispatchers.IO) { lan.stop() }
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

    private var retry: kotlinx.coroutines.Job? = null

    /**
     * Changes from nearby devices wait before going to the server (their own device uploads
     * them, spec/SYNC.md): one more pass when the wait is over.
     */
    private fun scheduleRetry(millis: Long) {
        retry?.cancel()
        retry = scope.launch {
            delay(millis + 50)
            requestSync()
        }
    }

    /**
     * Runs a pass now and waits for it (used by [SyncWorker]). In the background the LAN session
     * is opened for a short window too, so devices on the same network sync without a server
     * and without the app being open (decision 0021).
     */
    suspend fun syncNow(): SyncStatus = withContext(Dispatchers.IO) {
        val background = !foreground && dao.account()?.let { lanAllowed(it.serverUrl) } == true
        if (background && !lan.running) {
            val account = dao.account()
            val allowed = if (account?.serverUrl.isNullOrEmpty()) {
                null
            } else {
                runCatching { syncDevices(store).map { it.publicKey } }.getOrNull()
            }
            lan.start(deviceName(), allowed)
            // Discovery and the handshake take a moment; then a few passes in both roles.
            repeat(BACKGROUND_LAN_ROUNDS) {
                delay(BACKGROUND_LAN_STEP_MS)
                engine.withLock { lanPass() }
                lan.notifyChanged()
            }
        }
        runPass()
        if (background && !foreground) lan.stop()
        status.value
    }

    /** One pass against every LAN host. */
    private fun lanPass() {
        if (!lan.running) return
        for (report in lan.syncHosts()) {
            report.problems.forEach { Log.i(TAG, "LAN: $it") }
        }
    }

    /**
     * Whether this phone syncs over the local network: always in a local group (it has no other
     * way), with a server only when the user turned it on.
     */
    private suspend fun lanAllowed(serverUrl: String?) =
        serverUrl.isNullOrEmpty() || settings.settings.first().lanSync

    /** Starts the LAN session while the app is in the foreground and LAN sync is on. */
    fun startLan() {
        scope.launch(Dispatchers.IO) {
            val account = dao.account() ?: return@launch
            if (!foreground || !lanAllowed(account.serverUrl)) return@launch
            // Server groups: only the account's devices may connect.
            val allowed = if (account.serverUrl.isEmpty()) {
                null
            } else {
                runCatching { syncDevices(store).map { it.publicKey } }.getOrNull()
            }
            lan.start(deviceName(), allowed)
            lanRequests.trySend(Unit)
        }
    }

    /** Starts the LAN session again, e.g. after the local network permission was granted. */
    fun restartLanSession() = restartLan()

    private fun restartLan() {
        scope.launch(Dispatchers.IO) {
            lan.stop()
            startLan()
        }
    }

    /** Turns LAN sync on or off on this phone. */
    suspend fun setLanEnabled(enabled: Boolean) {
        settings.setLanSync(enabled)
        if (enabled) startLan() else withContext(Dispatchers.IO) { lan.stop() }
    }

    private suspend fun onGroupChanged(change: GroupChange) {
        when (change) {
            is GroupChange.Removed -> {
                lan.stop()
                stopListener()
                SyncWorker.cancel(context)
                _status.value = SyncStatus.Removed
                withContext(Dispatchers.Main) {
                    Toast.makeText(context, "This phone was removed from the group – its notes stay here", Toast.LENGTH_LONG).show()
                }
            }
            is GroupChange.JoinedServer, is GroupChange.LeftServer -> {
                lan.stop()
                joined()
            }
            is GroupChange.Changed -> {
                if (change.newKey) restartLan()
                _accountChanges.value++
            }
        }
    }

    private suspend fun runPass() = engine.withLock {
        val stored = dao.account()
        if (stored == null) {
            _status.value = SyncStatus.Off
            return@withLock
        }
        // The LAN first: it is the fast path (spec/SYNC.md, "Latency").
        lanPass()
        if (stored.serverUrl.isEmpty()) {
            // A local group: no server.
            _status.value = SyncStatus.UpToDate(System.currentTimeMillis())
            return@withLock
        }
        // While offline, attempts (which may take until the connect timeout) keep showing
        // "offline" until one succeeds.
        if (_status.value !is SyncStatus.Offline) _status.value = SyncStatus.Syncing
        _status.value = try {
            val report = syncOnce(store)
            report.problems.forEach { Log.w(TAG, it) }
            report.retryInMs?.let { scheduleRetry(it) }
            if (report.changed.isNotEmpty()) lan.notifyChanged()
            if (report.leftServer) {
                // The group stopped using the server: a local group now.
                stopListener()
                restartLan()
                _accountChanges.value++
            }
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
        restartLan()
        _accountChanges.value++
        requestSync()
    }

    // region Local groups and moving between local and server (decision 0021)

    /** Starts a local group with this phone; returns the passphrase to show once. */
    suspend fun createLocalGroup(): List<String> = scope.async(Dispatchers.IO) {
        val words = engine.withLock { localGroupCreate(store, deviceName()) }
        joined()
        words
    }.await()

    private suspend fun isLocal(): Boolean = withContext(Dispatchers.IO) { dao.account()?.serverUrl?.isEmpty() == true }

    /** Local group: removes a device with a new key and passphrase (returned to show once). */
    suspend fun removeLocalDevice(peerKey: String): List<String> = scope.async(Dispatchers.IO) {
        val words = engine.withLock { localGroupRemoveDevice(store, peerKey) }
        lan.shareGroup()
        restartLan()
        words
    }.await()

    /** Local group, administrator phone: connects a server with the group's passphrase. */
    suspend fun connectServer(server: String, username: String, invite: String?, passphrase: String) =
        scope.async(Dispatchers.IO) {
            engine.withLock {
                syncConnectServer(store, server, username, invite?.takeIf { it.isNotBlank() }, passphrase, deviceName())
            }
            lan.shareGroup()
            joined()
        }.await()

    /** Server group, administrator phone: the group stops using the server. */
    suspend fun leaveServer(passphrase: String) = scope.async(Dispatchers.IO) {
        engine.withLock { syncLeaveServer(store, passphrase, deviceName()) }
        stopListener()
        restartLan()
        _accountChanges.value++
    }.await()

    // LAN pairing: the screen calls cancel() on the pairing when it goes away.

    /** Member shows a code (also announced on the network with this phone's name). */
    suspend fun lanShowAsMember(): LanPairingMember = withContext(Dispatchers.IO) {
        LanPairingMember.show(store).also { lan.announcePairing(it.port().toInt(), it.pairingId(), deviceName()) }
    }

    /** Member enters the code a new device shows (typed: found on the network; or its QR code). */
    suspend fun lanEnterAsMember(codeOrQr: String): LanPairingMember = withContext(Dispatchers.IO) {
        val (host, port, id, code) = lanTarget(codeOrQr)
        LanPairingMember.enter(store, host, port.toUShort(), id, code)
    }

    /** Member: waits for the new device's request; its name. */
    suspend fun lanWaitForDevice(pairing: LanPairingMember): String = withContext(Dispatchers.IO) {
        pairing.waitForDevice()
    }

    /** Member: the answer to "Add …?"; then waits for the end and tells the peers. */
    suspend fun lanAnswer(pairing: LanPairingMember, approve: Boolean) = scope.async(Dispatchers.IO) {
        pairing.answer(approve)
        try {
            pairing.finish()
        } finally {
            lan.stopAnnouncingPairing()
            pairing.destroy()
        }
        if (approve) {
            lan.shareGroup()
            _accountChanges.value++
        }
    }.await()

    /** New phone shows a code for a member to enter. */
    suspend fun lanShowAsNew(): LanPairingNew = withContext(Dispatchers.IO) {
        LanPairingNew.show().also { lan.announcePairing(it.port().toInt(), it.pairingId(), deviceName()) }
    }

    /** New phone: waits until a member let it in, then syncs. */
    suspend fun lanCompleteAsNew(pairing: LanPairingNew) = scope.async(Dispatchers.IO) {
        try {
            pairing.complete(store, deviceName())
        } finally {
            lan.stopAnnouncingPairing()
            pairing.destroy()
        }
        joined()
    }.await()

    /** New phone enters a member's code (typed or scanned) and joins its group. */
    suspend fun lanJoin(codeOrQr: String) = scope.async(Dispatchers.IO) {
        val (host, port, id, code) = lanTarget(codeOrQr)
        try {
            lanPairingJoin(store, host, port.toUShort(), id, code, deviceName())
        } catch (e: SyncException.Network) {
            // The core says why (e.g. a firewall on the other device); no server is involved.
            throw LanException(e.details.replaceFirstChar { it.uppercase() })
        }
        joined()
    }.await()

    fun stopLanPairingAnnouncement() = lan.stopAnnouncingPairing()

    /** A problem on the local network, shown as it is (not as "Cannot reach the server"). */
    class LanException(message: String) : Exception(message)

    private data class LanTarget(val host: String, val port: Int, val pairingId: String, val code: String)

    /** Where the device showing [codeOrQr] is: from its QR code, or the one device nearby with an open pairing. */
    private fun lanTarget(codeOrQr: String): LanTarget {
        parseLanPairingQr(codeOrQr)?.let { return LanTarget(it.host, it.port.toInt(), it.pairingId, it.code) }
        val found = lan.findPairings()
        return when (found.size) {
            0 -> throw LanException("No device nearby shows a code – are both on the same network?")
            1 -> found[0].let { LanTarget(it.host, it.port, it.pairingId, codeOrQr) }
            else -> throw LanException("Several devices nearby show a code – scan the QR code instead.")
        }
    }

    // endregion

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
        engine.withLock { if (isLocal()) localGroupLeave(store) else syncLogout(store) }
        lan.stop()
        stopListener()
        SyncWorker.cancel(context)
        _status.value = SyncStatus.Off
    }.await()

    suspend fun devices(): List<SyncDevice> = withContext(Dispatchers.IO) {
        if (isLocal()) {
            localGroupDevices(store)
        } else {
            syncDevices(store).also { list -> lan.setAllowedKeys(list.map { it.publicKey }) }
        }
    }

    /** This phone holds the local group's administrator key. */
    suspend fun isLocalAdmin(): Boolean = withContext(Dispatchers.IO) { localGroupIsAdmin(store) }

    /** What the account stores on the server and its limit (spec/SYNC.md, "Storage and quotas"). */
    /** Whether this device syncs (an account is stored), read from the database. */
    suspend fun hasAccount(): Boolean = withContext(Dispatchers.IO) { dao.account() != null }

    /**
     * Downloads one file that is not on this phone yet (decision 0018: a pass only brings
     * images); [recordType] is `attachment` or `clip`. True once it is here, false if the server
     * does not have it (yet); throws without network.
     */
    suspend fun downloadFile(recordType: String, id: String): Boolean = withContext(Dispatchers.IO) {
        // A LAN host first (fast, and the only way in a local group), then the server.
        if (lan.running && runCatching { lan.downloadFile(recordType, id) }.getOrDefault(false)) return@withContext true
        if (isLocal()) false else syncDownloadFile(store, recordType, id)
    }

    /** Downloads every missing file (before a backup, so it is complete); without sync nothing. */
    suspend fun downloadAllFiles(): Int = withContext(Dispatchers.IO) {
        val account = dao.account()
        if (account == null || account.serverUrl.isEmpty()) 0 else syncDownloadAllFiles(store).toInt()
    }

    suspend fun storageUsage(): SyncStorageUsage = withContext(Dispatchers.IO) { syncStorageUsage(store) }

    suspend fun removeDevice(id: String) = withContext(Dispatchers.IO) { syncRemoveDevice(store, id) }

    suspend fun setAdminDevice(id: String) = withContext(Dispatchers.IO) { syncSetAdminDevice(store, id) }

    suspend fun takeOverAdmin(passphrase: String) = withContext(Dispatchers.IO) {
        if (isLocal()) {
            localGroupTakeOver(store, passphrase)
            lan.shareGroup()
        } else {
            syncTakeOverAdmin(store, passphrase)
        }
    }

    /**
     * New recovery passphrase and account key (administrator device only); returns the words to show
     * once. Syncs first so the rotation starts from the newest key, then re-encrypts.
     */
    suspend fun regenerate(): List<String> = scope.async(Dispatchers.IO) {
        runPass()
        val local = isLocal()
        val words = engine.withLock { if (local) localGroupRegenerate(store) else syncRegenerate(store, emptyList()) }
        if (local) {
            lan.shareGroup()
            restartLan()
        }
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
        private const val LAN_COALESCE_MS = 20L
        /** Background LAN window of [syncNow]: 4 × 2.5 s. */
        private const val BACKGROUND_LAN_ROUNDS = 4
        private const val BACKGROUND_LAN_STEP_MS = 2500L
        private const val DEBOUNCE_MS = 500L
    }
}
