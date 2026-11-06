package com.example.opennotes

import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import com.example.opennotes.ffi.lanServiceType
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.net.ServerSocket
import java.net.Socket
import kotlin.concurrent.thread

/**
 * Checks LAN discovery with the real `LanManager` (decision 0021), not a regular test: skipped
 * unless the runner gets `-e lan true -e hostPort <port>`. A "laptop" (the `lan_cli serve`
 * example on the host, reachable from the emulator at 10.0.2.2) is announced via `NsdManager`
 * with the group's discovery tag through a relay inside the emulator, like a laptop on the same
 * Wi-Fi; the app's own discovery must find it, check the tag, resolve it and connect.
 */
@RunWith(AndroidJUnit4::class)
class LanDiscoveryCheck {
    @Test
    fun findsALaptopOnTheNetwork(): Unit = runBlocking {
        val args = InstrumentationRegistry.getArguments()
        assumeTrue(args.getString("lan") == "true")
        val hostPort = args.getString("hostPort")!!.toInt()
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val app = context.applicationContext as OpenNotesApp
        app.startState.first { it is StartState.Ready }
        val lan = app.container.sync.lan

        // The relay: emulator address → the host's lan_cli.
        val relay = ServerSocket(0)
        thread(isDaemon = true) {
            while (true) {
                val inside = relay.accept()
                val outside = Socket("10.0.2.2", hostPort)
                thread(isDaemon = true) { runCatching { inside.getInputStream().copyTo(outside.getOutputStream()) }; runCatching { outside.shutdownOutput() } }
                thread(isDaemon = true) { runCatching { outside.getInputStream().copyTo(inside.getOutputStream()) }; runCatching { inside.shutdownOutput() } }
            }
        }
        val tag = lan.discoveryTag()!!
        val nsd = context.getSystemService(NsdManager::class.java)
        val info = NsdServiceInfo().apply {
            serviceName = "laptop-check"
            serviceType = lanServiceType()
            port = relay.localPort
            setAttribute("v", "1")
            setAttribute("g", tag)
        }
        val registration = object : NsdManager.RegistrationListener {
            override fun onServiceRegistered(info: NsdServiceInfo) = println("announced the laptop as ${info.serviceName}")
            override fun onRegistrationFailed(info: NsdServiceInfo, error: Int) = println("announcing failed: $error")
            override fun onServiceUnregistered(info: NsdServiceInfo) {}
            override fun onUnregistrationFailed(info: NsdServiceInfo, error: Int) {}
        }
        nsd.registerService(info, NsdManager.PROTOCOL_DNS_SD, registration)
        withContext(Dispatchers.IO) { lan.start("emulator phone", null) }

        var waited = 0
        while (lan.peers.value.isEmpty() && waited < 30_000) {
            delay(250)
            waited += 250
        }
        println("peers after ${waited} ms: ${lan.peers.value.map { it.name }}")
        assertTrue("the laptop was found and connected", lan.peers.value.isNotEmpty())
        // A few passes in both roles, then wrap up.
        repeat(6) {
            withContext(Dispatchers.IO) { lan.syncHosts() }
            lan.notifyChanged()
            delay(500)
        }
        nsd.unregisterService(registration)
        withContext(Dispatchers.IO) { lan.stop() }
        relay.close()
    }

    /** A device showing a pairing code is found by the typed-code search, with a LAN address. */
    @Test
    fun findsAnOpenPairingNearby(): Unit = runBlocking {
        val args = InstrumentationRegistry.getArguments()
        assumeTrue(args.getString("lan") == "true")
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val app = context.applicationContext as OpenNotesApp
        app.startState.first { it is StartState.Ready }
        val lan = app.container.sync.lan
        val port = ServerSocket(0)
        lan.announcePairing(port.localPort, "00112233445566778899aabbccddeeff", "Laptop showing a code")
        val found = withContext(Dispatchers.IO) { lan.findPairings(6000) }
        lan.stopAnnouncingPairing()
        port.close()
        println("open pairings: $found")
        val pairing = found.single { it.pairingId == "00112233445566778899aabbccddeeff" }
        assertTrue(pairing.name == "Laptop showing a code" && pairing.port == port.localPort)
        assertTrue("a LAN address, not loopback: ${pairing.host}", !pairing.host.startsWith("127."))
    }
}
