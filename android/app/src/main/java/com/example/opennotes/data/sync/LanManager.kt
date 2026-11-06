package com.example.opennotes.data.sync

import android.content.Context
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.net.wifi.WifiManager
import android.util.Log
import com.example.opennotes.ffi.ChangedRecord
import com.example.opennotes.ffi.GroupChange
import com.example.opennotes.ffi.LanListener
import com.example.opennotes.ffi.LanPeer
import com.example.opennotes.ffi.LanSession
import com.example.opennotes.ffi.lanDiscoveryTag
import com.example.opennotes.ffi.lanServiceType
import com.example.opennotes.ffi.lanTagMatches
import java.net.Inet4Address
import java.security.SecureRandom
import java.util.concurrent.Executors
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

/** What the LAN session reports to [SyncManager] (called on the session's threads). */
interface LanEvents {
    fun hostChanged()
    fun written(records: List<ChangedRecord>)
    fun groupChanged(change: GroupChange)
}

/**
 * LAN sync on Android (decision 0021): the core's [LanSession] plus discovery with
 * `NsdManager` (part of AOSP – no Play services, decision 0003). While running, the phone
 * announces `_opennotes._tcp` with today's discovery tag and connects to every instance with a
 * matching tag; a multicast lock keeps mDNS working on Wi-Fi. Runs only while the app is in
 * the foreground.
 */
class LanManager(
    private val context: Context,
    private val store: RoomSyncStore,
    private val events: LanEvents,
) {
    private val nsd = context.getSystemService(NsdManager::class.java)
    private val executor = Executors.newSingleThreadExecutor()
    private var session: LanSession? = null
    private var registration: NsdManager.RegistrationListener? = null
    private var discovery: NsdManager.DiscoveryListener? = null
    private var ownName: String? = null
    private var multicast: WifiManager.MulticastLock? = null
    private val resolving = mutableMapOf<String, NsdManager.ServiceInfoCallback>()

    private val _peers = MutableStateFlow<List<LanPeer>>(emptyList())

    /** Devices connected over the local network. */
    val peers: StateFlow<List<LanPeer>> = _peers.asStateFlow()

    val running: Boolean get() = session != null

    /** Starts listening and discovery (blocking work: call it off the main thread). */
    @Synchronized
    fun start(deviceName: String, allowedKeys: List<String>?) {
        if (session != null) return
        val started = try {
            LanSession.start(store, deviceName, object : LanListener {
                override fun hostChanged() = events.hostChanged()
                override fun written(records: List<ChangedRecord>) = events.written(records)
                override fun peersChanged() {
                    _peers.value = session?.peers().orEmpty()
                }
                override fun groupChanged(change: GroupChange) = events.groupChanged(change)
            })
        } catch (e: Exception) {
            Log.w(TAG, "LAN sync could not start", e)
            return
        }
        allowedKeys?.let { started.setAllowedKeys(it) }
        session = started
        acquireMulticast()
        announce(started.port().toInt())
        discover()
    }

    @Synchronized
    fun stop() {
        val running = session ?: return
        session = null
        registration?.let { runCatching { nsd.unregisterService(it) } }
        registration = null
        discovery?.let { runCatching { nsd.stopServiceDiscovery(it) } }
        discovery = null
        resolving.values.forEach { runCatching { nsd.unregisterServiceInfoCallback(it) } }
        resolving.clear()
        multicast?.let { if (it.isHeld) it.release() }
        multicast = null
        running.stop()
        running.destroy()
        _peers.value = emptyList()
    }

    /** Server groups: who may connect (the account's devices). */
    fun setAllowedKeys(keys: List<String>) {
        session?.setAllowedKeys(keys)
    }

    /** One pass against every connected host (blocking). */
    fun syncHosts() = session?.syncHosts(store).orEmpty()

    /** Something was written here: the clients pull at once. */
    fun notifyChanged() {
        session?.notifyChanged()
    }

    /** The group state changed here: tell the peers. */
    fun shareGroup() {
        session?.shareGroup()
    }

    fun hasPeers(): Boolean = session?.hasPeers() == true

    /** Today's discovery tag of this device's group (what it announces), null without sync. */
    fun discoveryTag(): String? = runCatching { lanDiscoveryTag(store) }.getOrNull()

    /** Downloads a file from a connected host (blocking); false if none has it. */
    fun downloadFile(recordType: String, id: String): Boolean =
        session?.downloadFile(store, recordType, id) == true

    private fun acquireMulticast() {
        val wifi = context.applicationContext.getSystemService(WifiManager::class.java) ?: return
        multicast = wifi.createMulticastLock("opennotes-lan").apply {
            setReferenceCounted(false)
            acquire()
        }
    }

    private fun announce(port: Int) {
        val tag = runCatching { lanDiscoveryTag(store) }.getOrNull() ?: return
        // A random instance name: never the device's name (spec/SYNC.md, "Connection").
        val name = randomHex(8)
        ownName = name
        val info = NsdServiceInfo().apply {
            serviceName = name
            serviceType = lanServiceType()
            setPort(port)
            setAttribute("v", "1")
            setAttribute("g", tag)
        }
        val listener = object : NsdManager.RegistrationListener {
            override fun onServiceRegistered(info: NsdServiceInfo) {
                ownName = info.serviceName
            }
            override fun onRegistrationFailed(info: NsdServiceInfo, error: Int) {
                Log.w(TAG, "announcing failed: $error")
            }
            override fun onServiceUnregistered(info: NsdServiceInfo) {}
            override fun onUnregistrationFailed(info: NsdServiceInfo, error: Int) {}
        }
        registration = listener
        nsd.registerService(info, NsdManager.PROTOCOL_DNS_SD, listener)
    }

    private fun discover() {
        val listener = object : NsdManager.DiscoveryListener {
            override fun onDiscoveryStarted(type: String) {}
            override fun onDiscoveryStopped(type: String) {}
            override fun onStartDiscoveryFailed(type: String, error: Int) {
                Log.w(TAG, "discovery failed: $error")
            }
            override fun onStopDiscoveryFailed(type: String, error: Int) {}
            override fun onServiceLost(info: NsdServiceInfo) {
                synchronized(this@LanManager) {
                    resolving.remove(info.serviceName)?.let { runCatching { nsd.unregisterServiceInfoCallback(it) } }
                }
            }
            override fun onServiceFound(info: NsdServiceInfo) {
                if (info.serviceName == ownName) return
                resolve(info)
            }
        }
        discovery = listener
        nsd.discoverServices(lanServiceType(), NsdManager.PROTOCOL_DNS_SD, listener)
    }

    @Synchronized
    private fun resolve(info: NsdServiceInfo) {
        if (resolving.containsKey(info.serviceName) || session == null) return
        val callback = object : NsdManager.ServiceInfoCallback {
            override fun onServiceInfoCallbackRegistrationFailed(error: Int) {}
            override fun onServiceLost() {}
            override fun onServiceInfoCallbackUnregistered() {}
            override fun onServiceUpdated(resolved: NsdServiceInfo) {
                val tag = resolved.attributes["g"]?.toString(Charsets.UTF_8) ?: return
                if (!lanTagMatches(store, tag)) return
                val port = resolved.port
                resolved.hostAddresses.filterIsInstance<Inet4Address>().sortedBy { it.isLoopbackAddress }.forEach { address ->
                    session?.connect(address.hostAddress ?: return@forEach, port.toUShort())
                }
            }
        }
        resolving[info.serviceName] = callback
        runCatching { nsd.registerServiceInfoCallback(info, executor, callback) }
            .onFailure { resolving.remove(info.serviceName) }
    }

    // region Pairing announcements (spec/SYNC.md, "Pairing on the LAN")

    /** A device nearby with an open pairing. */
    data class OpenPairing(val name: String, val pairingId: String, val host: String, val port: Int)

    /** Announces an open pairing (TXT `p`, `n`) until [stopAnnouncingPairing]. */
    fun announcePairing(port: Int, pairingId: String, deviceName: String) {
        stopAnnouncingPairing()
        val info = NsdServiceInfo().apply {
            serviceName = randomHex(8)
            serviceType = lanServiceType()
            setPort(port)
            setAttribute("v", "1")
            setAttribute("p", pairingId)
            setAttribute("n", deviceName)
        }
        val listener = object : NsdManager.RegistrationListener {
            override fun onServiceRegistered(info: NsdServiceInfo) {}
            override fun onRegistrationFailed(info: NsdServiceInfo, error: Int) {}
            override fun onServiceUnregistered(info: NsdServiceInfo) {}
            override fun onUnregistrationFailed(info: NsdServiceInfo, error: Int) {}
        }
        pairingRegistration = listener
        acquireMulticast()
        nsd.registerService(info, NsdManager.PROTOCOL_DNS_SD, listener)
    }

    private var pairingRegistration: NsdManager.RegistrationListener? = null

    fun stopAnnouncingPairing() {
        pairingRegistration?.let { runCatching { nsd.unregisterService(it) } }
        pairingRegistration = null
    }

    /** Looks for open pairings for [millis] (blocking). */
    fun findPairings(millis: Long = 3000): List<OpenPairing> {
        val found = java.util.concurrent.ConcurrentHashMap<String, OpenPairing>()
        val callbacks = mutableListOf<NsdManager.ServiceInfoCallback>()
        if (multicast == null) acquireMulticast()
        val listener = object : NsdManager.DiscoveryListener {
            override fun onDiscoveryStarted(type: String) {}
            override fun onDiscoveryStopped(type: String) {}
            override fun onStartDiscoveryFailed(type: String, error: Int) {}
            override fun onStopDiscoveryFailed(type: String, error: Int) {}
            override fun onServiceLost(info: NsdServiceInfo) {}
            override fun onServiceFound(info: NsdServiceInfo) {
                val callback = object : NsdManager.ServiceInfoCallback {
                    override fun onServiceInfoCallbackRegistrationFailed(error: Int) {}
                    override fun onServiceLost() {}
                    override fun onServiceInfoCallbackUnregistered() {}
                    override fun onServiceUpdated(resolved: NsdServiceInfo) {
                        val id = resolved.attributes["p"]?.toString(Charsets.UTF_8) ?: return
                        val name = resolved.attributes["n"]?.toString(Charsets.UTF_8) ?: return
                        // A LAN address first: loopback only reaches this phone itself.
                        val host = resolved.hostAddresses.filterIsInstance<Inet4Address>()
                            .sortedBy { it.isLoopbackAddress }.firstOrNull()?.hostAddress ?: return
                        found[id] = OpenPairing(name, id, host, resolved.port)
                    }
                }
                synchronized(callbacks) { callbacks += callback }
                runCatching { nsd.registerServiceInfoCallback(info, executor, callback) }
            }
        }
        nsd.discoverServices(lanServiceType(), NsdManager.PROTOCOL_DNS_SD, listener)
        Thread.sleep(millis)
        runCatching { nsd.stopServiceDiscovery(listener) }
        synchronized(callbacks) { callbacks.forEach { runCatching { nsd.unregisterServiceInfoCallback(it) } } }
        return found.values.toList()
    }

    // endregion

    private fun randomHex(bytes: Int): String =
        ByteArray(bytes).also { SecureRandom().nextBytes(it) }.joinToString("") { "%02x".format(it) }

    companion object {
        private const val TAG = "OpenNotesLan"
    }
}
