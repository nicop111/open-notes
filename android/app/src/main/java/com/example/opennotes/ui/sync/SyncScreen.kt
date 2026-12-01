package com.example.opennotes.ui.sync

import com.example.opennotes.ffi.SyncStorageUsage
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.draw.clip
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.background
import androidx.compose.foundation.Canvas
import android.text.format.Formatter
import android.Manifest
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.text.format.DateUtils
import android.widget.Toast
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.outlined.Add
import androidx.compose.material.icons.outlined.Info
import androidx.compose.material.icons.outlined.AdminPanelSettings
import androidx.compose.material.icons.outlined.CloudOff
import androidx.compose.material.icons.outlined.CloudSync
import androidx.compose.material.icons.outlined.CloudUpload
import androidx.compose.material.icons.outlined.GroupAdd
import androidx.compose.material.icons.outlined.Wifi
import androidx.compose.material.icons.outlined.Computer
import androidx.compose.material.icons.outlined.Key
import androidx.compose.material.icons.outlined.Keyboard
import androidx.compose.material.icons.outlined.MoreVert
import androidx.compose.material.icons.outlined.PersonAdd
import androidx.compose.material.icons.outlined.PhoneAndroid
import androidx.compose.material.icons.outlined.QrCode2
import androidx.compose.material.icons.outlined.QrCodeScanner
import androidx.compose.material.icons.outlined.Refresh
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LargeTopAppBar
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.example.opennotes.OpenNotesApp
import com.example.opennotes.data.sync.SyncAccountInfo
import com.example.opennotes.data.sync.SyncManager
import com.example.opennotes.data.sync.SyncStatus
import com.example.opennotes.ffi.PairingCode
import com.example.opennotes.ffi.PairingGuest
import com.example.opennotes.ffi.PairingHost
import com.example.opennotes.ffi.LanPairingMember
import com.example.opennotes.ffi.LanPairingNew
import com.example.opennotes.ffi.SyncDevice
import com.example.opennotes.ffi.parseLanPairingQr
import com.example.opennotes.ffi.SyncException
import com.example.opennotes.ffi.checkPassphrase
import com.example.opennotes.ffi.normalizePairingCode
import com.example.opennotes.ffi.parsePairingQr
import com.example.opennotes.ui.folders.GroupedCard
import com.example.opennotes.ui.folders.SectionHeader
import com.journeyapps.barcodescanner.ScanContract
import com.journeyapps.barcodescanner.ScanOptions
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch

/** Where the sync screen is (decision 0011): its main page or one of the steps. */
private sealed interface SyncPage {
    data object Main : SyncPage
    data object Create : SyncPage
    /** Type a pairing code: the one a synced device shows, or (signed in) a new device's.
     *  [lan]: joining a local group nearby (decision 0021). */
    data class EnterCode(val signedIn: Boolean, val lan: Boolean = false) : SyncPage
    /** A local group connects a server (decision 0021). */
    data object ConnectServer : SyncPage
    /** The group stops using its server (decision 0021). */
    data object LeaveServer : SyncPage
    /** Type the recovery passphrase: to log in, or to become the administrator device. */
    data class Passphrase(val takeover: Boolean) : SyncPage
    /** Waiting for the other device, showing a code if this side made one. */
    data class Pairing(val title: String) : SyncPage
    /** Logging out the administrator device: hand the role to one of the [others] first. */
    data class HandOver(val others: List<SyncDevice>) : SyncPage
    /** A new passphrase, shown once. */
    data class NewPassphrase(val words: List<String>, val regenerated: Boolean) : SyncPage
}

/**
 * Sync settings (decision 0011). Without sync: add this phone to an account (scan or type the
 * code a synced device shows, show a code for a computer, or use the recovery passphrase) or
 * create an account. With sync: the account, its devices (any device removes the others except
 * the administrator device, which also hands its role on), adding devices, regenerating the
 * passphrase and key.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SyncScreen(onBack: () -> Unit) {
    val app = LocalContext.current.applicationContext as OpenNotesApp
    val sync = app.container.sync
    val account by sync.account.collectAsStateWithLifecycle()
    val status by sync.status.collectAsStateWithLifecycle()
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val scrollBehavior = TopAppBarDefaults.exitUntilCollapsedScrollBehavior()

    var page by remember { mutableStateOf<SyncPage>(SyncPage.Main) }
    var server by remember { mutableStateOf("") }
    var username by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    var devicesVersion by remember { mutableStateOf(0) }
    // A running pairing.
    var code by remember { mutableStateOf<PairingCode?>(null) }
    var waitingFor by remember { mutableStateOf("Connecting…") }
    var asking by remember { mutableStateOf<String?>(null) }
    var host by remember { mutableStateOf<PairingHost?>(null) }
    var guest by remember { mutableStateOf<PairingGuest?>(null) }
    // LAN pairing (decision 0021).
    var lanMember by remember { mutableStateOf<LanPairingMember?>(null) }
    var lanNew by remember { mutableStateOf<LanPairingNew?>(null) }
    var job by remember { mutableStateOf<Job?>(null) }

    LaunchedEffect(account) {
        account?.let {
            if (server.isBlank()) server = it.serverUrl
            if (username.isBlank()) username = it.username
        }
    }

    fun toMain(message: String? = null) {
        host?.cancel(); host = null
        guest?.cancel(); guest = null
        lanMember?.cancel(); lanMember = null
        lanNew?.cancel(); lanNew = null
        sync.stopLanPairingAnnouncement()
        job?.cancel(); job = null
        code = null
        asking = null
        busy = false
        error = message
        page = SyncPage.Main
    }

    fun failed(e: Throwable) {
        if (e is SyncException.Cancelled || e is kotlinx.coroutines.CancellationException) return
        toMain(e.friendly())
    }

    /** The action waiting for the local network permission; [pendingLan]: for LAN sync, not a server. */
    var pendingAction by remember { mutableStateOf<(() -> Unit)?>(null) }
    var pendingLan by remember { mutableStateOf(false) }
    val localNetwork = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        val action = pendingAction
        pendingAction = null
        if (granted) {
            // The LAN session may have started without it: announce and connect again.
            sync.restartLanSession()
            action?.invoke()
        } else {
            error = if (pendingLan) {
                "Open Notes needs the “Nearby devices” permission to sync with your devices on this network. " +
                    "Allow it in the app's settings."
            } else {
                "Open Notes needs the “Nearby devices” permission to reach a server on your local network. " +
                    "Allow it in the app's settings, or use a server on the internet."
            }
        }
    }

    // In a group without the permission (fresh install, revoked): ask when the screen opens.
    LaunchedEffect(account != null) {
        if (account != null && needsLocalNetworkPermission(context)) {
            pendingLan = true
            localNetwork.launch(Manifest.permission.ACCESS_LOCAL_NETWORK)
        }
    }

    /** Runs [action] after the local network permission (Android 17), needed for LAN sync and pairing. */
    fun withLocalNetwork(action: () -> Unit) {
        if (!needsLocalNetworkPermission(context)) return action()
        pendingLan = true
        pendingAction = action
        localNetwork.launch(Manifest.permission.ACCESS_LOCAL_NETWORK)
    }

    /** Runs [action] with server and username filled in, after the local network permission. */
    fun withServer(action: (server: String, username: String) -> Unit) {
        error = when {
            server.isBlank() -> "Enter the address of your sync server, e.g. notes.example.org."
            username.isBlank() -> "Enter the username of the account."
            else -> null
        }
        if (error != null) return
        val (s, u) = sync.normalize(server.trim()) to username.trim()
        val needed = Build.VERSION.SDK_INT >= 37 && isLocalServer(s) &&
            ContextCompat.checkSelfPermission(context, Manifest.permission.ACCESS_LOCAL_NETWORK) !=
            PackageManager.PERMISSION_GRANTED
        if (!needed) return action(s, u)
        pendingLan = false
        pendingAction = { action(s, u) }
        localNetwork.launch(Manifest.permission.ACCESS_LOCAL_NETWORK)
    }

    fun hostPairing(start: suspend () -> PairingHost) {
        page = SyncPage.Pairing("Add a device")
        waitingFor = "Waiting for the new device…"
        job = scope.launch {
            runCatching {
                val h = start()
                host = h
                code = h.code()
                val device = sync.waitForDevice(h)
                asking = device.name
            }.onFailure(::failed)
        }
    }

    fun guestPairing(start: suspend () -> PairingGuest) {
        page = SyncPage.Pairing("Join")
        waitingFor = "Waiting for the other device…"
        job = scope.launch {
            runCatching {
                val g = start()
                guest = g
                code = g.code()
                sync.completePairing(g)
                guest = null
                toMain()
                Toast.makeText(context, "Sync is on", Toast.LENGTH_SHORT).show()
            }.onFailure(::failed)
        }
    }

    /** Member of a local group adds a device over the LAN. */
    fun lanMemberPairing(start: suspend () -> LanPairingMember): Unit = withLocalNetwork {
        page = SyncPage.Pairing("Add a device")
        waitingFor = "Waiting for the new device on this network…"
        job = scope.launch {
            runCatching {
                val m = start()
                lanMember = m
                code = m.code()
                asking = sync.lanWaitForDevice(m)
            }.onFailure(::failed)
        }
    }

    /** New phone joins a local group nearby. */
    fun lanJoinPairing(start: suspend () -> Unit): Unit = withLocalNetwork {
        page = SyncPage.Pairing("Join")
        waitingFor = "Waiting for the other device…"
        job = scope.launch {
            runCatching {
                start()
                toMain()
                Toast.makeText(context, "This phone is in the group now", Toast.LENGTH_SHORT).show()
            }.onFailure(::failed)
        }
    }

    fun lanShowAsNew() = lanJoinPairing {
        val n = sync.lanShowAsNew()
        lanNew = n
        code = n.code()
        sync.lanCompleteAsNew(n)
        lanNew = null
    }

    val scanner = rememberLauncherForActivityResult(ScanContract()) { result ->
        val payload = result.contents ?: return@rememberLauncherForActivityResult
        if (parseLanPairingQr(payload) != null) {
            // A LAN pairing code (decision 0021).
            if (account != null) lanMemberPairing { sync.lanEnterAsMember(payload) } else lanJoinPairing { sync.lanJoin(payload) }
            return@rememberLauncherForActivityResult
        }
        val invite = parsePairingQr(payload)
        if (invite == null) {
            error = "This is not an Open Notes pairing code."
            return@rememberLauncherForActivityResult
        }
        if (account != null) {
            // A new device's code: approve it from here.
            hostPairing { sync.acceptPairing(invite.code) }
        } else {
            server = invite.serverUrl
            username = invite.username
            withServer { s, u -> guestPairing { sync.joinPairing(s, u, invite.code) } }
        }
    }
    fun scan() = scanner.launch(
        ScanOptions()
            .setDesiredBarcodeFormats(ScanOptions.QR_CODE)
            .setPrompt("Scan the QR code shown on the other device")
            .setBeepEnabled(false)
            .setOrientationLocked(false),
    )

    val passphrasePage = page as? SyncPage.NewPassphrase
    BackHandler(enabled = page != SyncPage.Main) {
        // The passphrase stays until the user confirmed saving it.
        if (passphrasePage == null) toMain()
    }

    Scaffold(
        modifier = Modifier.nestedScroll(scrollBehavior.nestedScrollConnection),
        topBar = {
            LargeTopAppBar(
                title = {
                    Text(
                        when (val p = page) {
                            SyncPage.Main -> "Sync"
                            SyncPage.Create -> "New account"
                            is SyncPage.EnterCode -> "Enter a code"
                            SyncPage.ConnectServer -> "Use a server"
                            SyncPage.LeaveServer -> "Stop using the server"
                            is SyncPage.Passphrase -> "Recovery passphrase"
                            is SyncPage.Pairing -> p.title
                            is SyncPage.NewPassphrase -> "Recovery passphrase"
                            is SyncPage.HandOver -> "Log out"
                        },
                    )
                },
                navigationIcon = {
                    if (passphrasePage == null) {
                        IconButton(onClick = { if (page == SyncPage.Main) onBack() else toMain() }) {
                            Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back")
                        }
                    }
                },
                scrollBehavior = scrollBehavior,
            )
        },
    ) { padding ->
        Column(
            Modifier
                .fillMaxSize()
                .padding(padding)
                // Edge to edge: shrink above the keyboard so the focused field scrolls into view.
                .consumeWindowInsets(padding)
                .imePadding()
                .verticalScroll(rememberScrollState())
                .padding(bottom = 32.dp),
        ) {
            val current = account
            val signedIn = current != null && status != SyncStatus.LoggedOut
            when (val p = page) {
                SyncPage.Main -> if (signedIn) {
                    AccountSection(
                        sync = sync,
                        account = current!!,
                        status = status,
                        devicesVersion = devicesVersion,
                        error = error,
                        onShowCode = {
                            if (current!!.local) lanMemberPairing { sync.lanShowAsMember() } else hostPairing { sync.offerPairing() }
                        },
                        onScan = { scan() },
                        onEnterCode = { error = null; page = SyncPage.EnterCode(signedIn = true, lan = current!!.local) },
                        onUseServer = { error = null; page = SyncPage.ConnectServer },
                        onLeaveServer = { error = null; page = SyncPage.LeaveServer },
                        onNewPassphrase = { page = SyncPage.NewPassphrase(it, regenerated = true) },
                        onLanEnabled = { on ->
                            if (on) withLocalNetwork { scope.launch { sync.setLanEnabled(true) } } else scope.launch { sync.setLanEnabled(false) }
                        },
                        onTakeOver = { error = null; page = SyncPage.Passphrase(takeover = true) },
                        onHandOver = { error = null; page = SyncPage.HandOver(it) },
                        onRegenerate = {
                            busy = true
                            scope.launch {
                                runCatching { sync.regenerate() }
                                    .onSuccess { page = SyncPage.NewPassphrase(it, regenerated = true) }
                                    .onFailure(::failed)
                                busy = false
                            }
                        },
                        busy = busy,
                    )
                } else {
                    JoinSection(
                        server = server,
                        onServer = { server = it },
                        username = username,
                        onUsername = { username = it },
                        error = error,
                        busy = busy,
                        previous = current != null,
                        onScan = { scan() },
                        onEnterCode = { withServer { _, _ -> page = SyncPage.EnterCode(signedIn = false) } },
                        onShowCode = { withServer { s, u -> guestPairing { sync.showPairingCode(s, u) } } },
                        onPassphrase = { withServer { _, _ -> page = SyncPage.Passphrase(takeover = false) } },
                        onCreate = { withServer { _, _ -> page = SyncPage.Create } },
                        onCreateLocal = {
                            withLocalNetwork {
                                busy = true
                                scope.launch {
                                    runCatching { sync.createLocalGroup() }
                                        .onSuccess { page = SyncPage.NewPassphrase(it, regenerated = false) }
                                        .onFailure { error = it.friendly() }
                                    busy = false
                                }
                            }
                        },
                        onLanEnter = { error = null; page = SyncPage.EnterCode(signedIn = false, lan = true) },
                        onLanShow = { lanShowAsNew() },
                    )
                }

                SyncPage.Create -> CreateSection(busy = busy, error = error) { invite ->
                    withServer { s, u ->
                        busy = true
                        scope.launch {
                            runCatching { sync.register(s, u, invite) }
                                .onSuccess { page = SyncPage.NewPassphrase(it, regenerated = false) }
                                .onFailure { error = it.friendly() }
                            busy = false
                        }
                    }
                }

                is SyncPage.EnterCode -> CodeSection(p.signedIn, error) { typed ->
                    val normalized = normalizePairingCode(typed)
                    if (normalized == null) {
                        error = "The code has 8 letters and digits, e.g. K7QM-4XPA."
                    } else if (p.lan && p.signedIn) {
                        error = null
                        lanMemberPairing { sync.lanEnterAsMember(normalized) }
                    } else if (p.lan) {
                        error = null
                        lanJoinPairing { sync.lanJoin(normalized) }
                    } else if (p.signedIn) {
                        error = null
                        hostPairing { sync.acceptPairing(normalized) }
                    } else {
                        error = null
                        withServer { s, u -> guestPairing { sync.joinPairing(s, u, normalized) } }
                    }
                }

                is SyncPage.Passphrase -> PassphraseSection(p.takeover, busy, error) { words, claimAdmin ->
                    val problem = checkPassphrase(words)
                    if (problem != null) {
                        error = problem.replaceFirstChar { it.uppercase() }
                        return@PassphraseSection
                    }
                    val run = {
                        busy = true
                        scope.launch {
                            runCatching {
                                if (p.takeover) {
                                    sync.takeOverAdmin(words)
                                } else {
                                    sync.login(sync.normalize(server.trim()), username.trim(), words, claimAdmin)
                                }
                            }.onSuccess {
                                devicesVersion++
                                toMain()
                                if (p.takeover || claimAdmin) Toast.makeText(context, "This is now the administrator device", Toast.LENGTH_SHORT).show()
                            }.onFailure { error = it.friendly() }
                            busy = false
                        }
                    }
                    if (p.takeover) confirmWithDeviceLock(context, "Become the administrator device") { run() } else run()
                }

                is SyncPage.HandOver -> HandOverSection(p.others, busy, error) { device ->
                    confirmWithDeviceLock(context, "Make “${device.name}” the administrator") {
                        busy = true
                        scope.launch {
                            // The logout only works once the role has moved.
                            runCatching {
                                sync.setAdminDevice(device.id)
                                sync.logout()
                            }.onSuccess {
                                toMain()
                                Toast.makeText(context, "Logged out – “${device.name}” is now the administrator device", Toast.LENGTH_LONG).show()
                            }.onFailure(::failed)
                            busy = false
                        }
                    }
                }

                is SyncPage.Pairing -> PairingSection(code, waitingFor, onExpired = { toMain("The code has expired. Start again for a new one.") })

                SyncPage.ConnectServer -> ServerLinkSection(connect = true, busy = busy, error = error) { s, u, invite, words ->
                    if (checkPassphrase(words) != null) {
                        error = "Type the 12 words of the group's passphrase."
                        return@ServerLinkSection
                    }
                    if (s.isBlank() || u.isBlank()) {
                        error = "Server and username are needed."
                        return@ServerLinkSection
                    }
                    busy = true
                    scope.launch {
                        runCatching { sync.connectServer(sync.normalize(s.trim()), u.trim(), invite, words) }
                            .onSuccess {
                                toMain()
                                Toast.makeText(context, "The group uses the server now", Toast.LENGTH_SHORT).show()
                            }
                            .onFailure { error = it.friendly() }
                        busy = false
                    }
                }

                SyncPage.LeaveServer -> ServerLinkSection(connect = false, busy = busy, error = error) { _, _, _, words ->
                    if (checkPassphrase(words) != null) {
                        error = "Type the 12 words of the recovery passphrase."
                        return@ServerLinkSection
                    }
                    confirmWithDeviceLock(context, "Stop using the server") {
                        busy = true
                        scope.launch {
                            runCatching { sync.leaveServer(words) }
                                .onSuccess {
                                    toMain()
                                    Toast.makeText(context, "The group syncs on the local network now", Toast.LENGTH_LONG).show()
                                }
                                .onFailure { error = it.friendly() }
                            busy = false
                        }
                    }
                }

                is SyncPage.NewPassphrase -> GroupedCard(Modifier.padding(top = 8.dp)) {
                    PassphraseCard(p.words, p.regenerated) { toMain() }
                }
            }
        }
    }

    asking?.let { name ->
        AlertDialog(
            onDismissRequest = {},
            title = { Text("Add “$name”?") },
            text = { Text("It will sync all your notes. Only continue if this is your device.") },
            confirmButton = {
                TextButton(onClick = {
                    asking = null
                    lanMember?.let { m ->
                        lanMember = null
                        scope.launch {
                            runCatching { sync.lanAnswer(m, true) }
                                .onSuccess {
                                    devicesVersion++
                                    toMain()
                                    Toast.makeText(context, "“$name” was added", Toast.LENGTH_SHORT).show()
                                }
                                .onFailure(::failed)
                        }
                        return@TextButton
                    }
                    val h = host ?: return@TextButton
                    host = null
                    scope.launch {
                        runCatching { sync.approve(h) }
                            .onSuccess {
                                devicesVersion++
                                toMain()
                                Toast.makeText(context, "“$name” was added", Toast.LENGTH_SHORT).show()
                            }
                            .onFailure(::failed)
                    }
                }) { Text("Add device") }
            },
            dismissButton = { TextButton(onClick = { toMain() }) { Text("Cancel") } },
        )
    }
}

/** Human readable sync status. */
fun SyncStatus.describe(): String = when (this) {
    SyncStatus.Off -> "Sync is off"
    SyncStatus.Syncing -> "Syncing…"
    is SyncStatus.UpToDate -> "Up to date · last sync " +
        DateUtils.getRelativeTimeSpanString(at, System.currentTimeMillis(), DateUtils.SECOND_IN_MILLIS)
    is SyncStatus.Offline -> "Offline – changes are kept and sent later"
    is SyncStatus.StorageFull -> "Cloud storage is full – new changes stay on this phone"
    SyncStatus.LoggedOut -> "This device was logged out – add it again"
    SyncStatus.Removed -> "This phone was removed from the account"
    is SyncStatus.Failed -> "Sync failed: $message"
}

private fun Throwable.friendly(): String = when (this) {
    is SyncException.WrongCredentials -> "Wrong username or passphrase."
    is SyncException.Network -> "Cannot reach the server: $details"
    is SyncException.Server -> details
    is SyncException.AdminDevice -> details.replaceFirstChar { it.uppercase() }
    is SyncException.WrongCode -> "The code did not match. Please start again."
    is SyncException.PairingGone -> "The code was cancelled or has expired."
    else -> message ?: toString()
}

/** Android 17 asks before apps reach devices on the local network: LAN sync and pairing need it. */
internal fun needsLocalNetworkPermission(context: android.content.Context): Boolean =
    Build.VERSION.SDK_INT >= 37 &&
        ContextCompat.checkSelfPermission(context, Manifest.permission.ACCESS_LOCAL_NETWORK) != PackageManager.PERMISSION_GRANTED

/**
 * Whether [server] is on the local network (private or link-local address, `.local`/`.lan`
 * names). Since Android 17 apps need the "nearby devices / local network" permission to reach
 * such addresses; without it connections time out.
 */
internal fun isLocalServer(server: String): Boolean {
    val withScheme = if ("://" in server) server.trim() else "https://${server.trim()}"
    val host = Uri.parse(withScheme).host?.lowercase()?.trim('[', ']') ?: return false
    if (host.endsWith(".local") || host.endsWith(".lan") || host.endsWith(".home.arpa") || '.' !in host && ':' !in host) {
        return host != "localhost"
    }
    val v4 = host.split('.').mapNotNull { it.toIntOrNull() }
    if (v4.size == 4) {
        val (a, b) = v4
        return a == 10 || (a == 172 && b in 16..31) || (a == 192 && b == 168) || (a == 169 && b == 254)
    }
    return host.startsWith("fc") || host.startsWith("fd") || host.startsWith("fe80")
}

@Composable
private fun NavRow(icon: ImageVector, title: String, subtitle: String, enabled: Boolean = true, onClick: () -> Unit) {
    ListItem(
        headlineContent = { Text(title) },
        supportingContent = { Text(subtitle) },
        leadingContent = { Icon(icon, null) },
        colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        modifier = Modifier.clickable(enabled = enabled, onClick = onClick),
    )
}

private data class AddOption(val icon: ImageVector, val title: String, val subtitle: String, val onClick: () -> Unit)

/** Last row of the devices list: opens a menu with the ways to add a device. */
@Composable
private fun AddDeviceRow(enabled: Boolean, options: List<AddOption>) {
    var open by remember { mutableStateOf(false) }
    Box {
        ListItem(
            headlineContent = { Text("Add a device") },
            leadingContent = { Icon(Icons.Outlined.Add, null, tint = MaterialTheme.colorScheme.primary) },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
            modifier = Modifier.clickable(enabled = enabled) { open = true },
        )
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            options.forEach { option ->
                DropdownMenuItem(
                    text = {
                        Column {
                            Text(option.title)
                            Text(
                                option.subtitle,
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    },
                    leadingIcon = { Icon(option.icon, null) },
                    onClick = {
                        open = false
                        option.onClick()
                    },
                )
            }
        }
    }
}

@Composable
private fun ErrorText(error: String?) {
    error?.let {
        Text(
            it,
            color = MaterialTheme.colorScheme.error,
            style = MaterialTheme.typography.bodyMedium,
            modifier = Modifier.padding(horizontal = 28.dp, vertical = 8.dp),
        )
    }
}

@Composable
private fun JoinSection(
    server: String,
    onServer: (String) -> Unit,
    username: String,
    onUsername: (String) -> Unit,
    error: String?,
    busy: Boolean,
    previous: Boolean,
    onScan: () -> Unit,
    onEnterCode: () -> Unit,
    onShowCode: () -> Unit,
    onPassphrase: () -> Unit,
    onCreate: () -> Unit,
    onCreateLocal: () -> Unit,
    onLanEnter: () -> Unit,
    onLanShow: () -> Unit,
) {
    // Without a server first: it is the default (decision 0021).
    SectionHeader("Sync without a server")
    GroupedCard {
        ListItem(
            headlineContent = { Text("Your devices, directly") },
            supportingContent = {
                Text("Devices sync with each other when they are on the same network, end-to-end encrypted. A server can be added later.")
            },
            leadingContent = { Icon(Icons.Outlined.Wifi, null, tint = MaterialTheme.colorScheme.primary) },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        )
        NavRow(Icons.Outlined.GroupAdd, "Sync my devices", "Start a group with this phone", !busy, onCreateLocal)
        NavRow(Icons.Outlined.QrCodeScanner, "Join a group – scan a code", "On a device of the group, open Sync and choose “Add a device”", !busy, onScan)
        NavRow(Icons.Outlined.Keyboard, "Join a group – enter a code", "Type the 8 characters it shows", !busy, onLanEnter)
        NavRow(Icons.Outlined.QrCode2, "Join a group – show a code", "For a device of the group to scan or type", !busy, onLanShow)
    }
    SectionHeader(if (previous) "Add this phone again" else "Use a server")
    GroupedCard {
        ListItem(
            headlineContent = { Text("End-to-end encrypted") },
            supportingContent = {
                Text("Notes are encrypted on this phone before they are sent – the server cannot read them.")
            },
            leadingContent = { Icon(Icons.Outlined.CloudSync, null, tint = MaterialTheme.colorScheme.primary) },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        )
        Column(Modifier.padding(horizontal = 16.dp).padding(bottom = 16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedTextField(
                server, onServer, Modifier.fillMaxWidth(), label = { Text("Server") },
                placeholder = { Text("notes.example.org") }, singleLine = true, enabled = !busy,
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri),
            )
            OutlinedTextField(
                username, onUsername, Modifier.fillMaxWidth(), label = { Text("Username") },
                singleLine = true, enabled = !busy,
            )
        }
    }
    ErrorText(error)
    SectionHeader("Add this phone to an account")
    GroupedCard {
        NavRow(Icons.Outlined.QrCodeScanner, "Scan a code", "On a device that already syncs, open Sync and choose “Show a code”", !busy, onScan)
        NavRow(Icons.Outlined.Keyboard, "Enter a code", "Type the 8 characters shown under its QR code", !busy, onEnterCode)
        NavRow(Icons.Outlined.QrCode2, "Show a code", "For a computer that already syncs to type", !busy, onShowCode)
        NavRow(Icons.Outlined.Key, "Use the recovery passphrase", "If no other device is at hand", !busy, onPassphrase)
    }
    SectionHeader("New account")
    GroupedCard {
        NavRow(Icons.Outlined.PersonAdd, "Create an account", "This phone becomes its administrator device", !busy, onCreate)
    }
}

@Composable
private fun CreateSection(busy: Boolean, error: String?, onCreate: (invite: String) -> Unit) {
    var invite by remember { mutableStateOf("") }
    GroupedCard(Modifier.padding(top = 8.dp)) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text(
                "You'll get a recovery passphrase of 12 words. It is shown only once: write it down. " +
                    "Other devices join with a code, so you need it only if all your devices are lost.",
                style = MaterialTheme.typography.bodyMedium,
            )
            OutlinedTextField(
                invite, { invite = it }, Modifier.fillMaxWidth(),
                label = { Text("Invite code (if the server asks for one)") }, singleLine = true, enabled = !busy,
            )
            BusyButton(busy, "Create account") { onCreate(invite.trim()) }
        }
    }
    ErrorText(error)
}

@Composable
private fun BusyButton(busy: Boolean, label: String, onClick: () -> Unit) {
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End, verticalAlignment = Alignment.CenterVertically) {
        if (busy) {
            CircularProgressIndicator(Modifier.size(24.dp))
            Spacer(Modifier.width(16.dp))
        }
        Button(onClick = onClick, enabled = !busy) { Text(label) }
    }
}

@Composable
private fun CodeSection(signedIn: Boolean, error: String?, onSubmit: (String) -> Unit) {
    var code by remember { mutableStateOf("") }
    GroupedCard(Modifier.padding(top = 8.dp)) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text(
                if (signedIn) "Enter the 8 characters the new device shows under its QR code."
                else "On a device that already syncs, open Sync and choose “Show a code”, then type the 8 characters shown under the QR code.",
                style = MaterialTheme.typography.bodyMedium,
            )
            OutlinedTextField(
                code, { code = it }, Modifier.fillMaxWidth(), label = { Text("Code") },
                placeholder = { Text("K7QM-4XPA") }, singleLine = true,
                keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Characters, keyboardType = KeyboardType.Ascii),
            )
            BusyButton(false, if (signedIn) "Continue" else "Join") { onSubmit(code) }
        }
    }
    ErrorText(error)
}

@Composable
private fun PassphraseSection(takeover: Boolean, busy: Boolean, error: String?, onSubmit: (String, Boolean) -> Unit) {
    var words by remember { mutableStateOf("") }
    var claimAdmin by remember { mutableStateOf(false) }
    GroupedCard(Modifier.padding(top = 8.dp)) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text(
                if (takeover) "Type the 12 words of the recovery passphrase to make this phone the administrator device."
                else "Type the 12 words of the account's recovery passphrase. The first 4 letters of each word are enough.",
                style = MaterialTheme.typography.bodyMedium,
            )
            OutlinedTextField(
                words, { words = it }, Modifier.fillMaxWidth().height(140.dp), label = { Text("12 words") },
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, autoCorrectEnabled = false),
            )
            if (!takeover) {
                // A passphrase login usually means the other devices are gone, the administrator
                // device with them.
                Row(
                    Modifier.fillMaxWidth().toggleable(claimAdmin, onValueChange = { claimAdmin = it }, role = Role.Switch),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(Modifier.weight(1f)) {
                        Text("Make this the administrator device", style = MaterialTheme.typography.bodyLarge)
                        Text(
                            "For when the administrator device is lost or no longer used",
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    Switch(claimAdmin, onCheckedChange = null)
                }
            }
            BusyButton(busy, if (takeover) "Become administrator device" else "Log in") { onSubmit(words, claimAdmin) }
        }
    }
    ErrorText(error)
}

/** "Use a server" (server, username, invite, passphrase) or "Stop using the server" (passphrase). */
@Composable
private fun ServerLinkSection(
    connect: Boolean,
    busy: Boolean,
    error: String?,
    onSubmit: (server: String, username: String, invite: String?, words: String) -> Unit,
) {
    var server by remember { mutableStateOf("") }
    var username by remember { mutableStateOf("") }
    var invite by remember { mutableStateOf("") }
    var words by remember { mutableStateOf("") }
    GroupedCard(Modifier.padding(top = 8.dp)) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text(
                if (connect) {
                    "The group keeps its key and passphrase: the server gets the notes encrypted, and the other devices of the group join it on their own."
                } else {
                    "This phone first fetches everything from the server, then the server deletes all data of the group. " +
                        "The other devices switch to syncing on the local network the next time they reach the server or this phone."
                },
                style = MaterialTheme.typography.bodyMedium,
            )
            if (connect) {
                OutlinedTextField(
                    server, { server = it }, Modifier.fillMaxWidth(), label = { Text("Server") },
                    placeholder = { Text("notes.example.org") }, singleLine = true, enabled = !busy,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri),
                )
                OutlinedTextField(username, { username = it }, Modifier.fillMaxWidth(), label = { Text("Username") }, singleLine = true, enabled = !busy)
                OutlinedTextField(
                    invite, { invite = it }, Modifier.fillMaxWidth(),
                    label = { Text("Invite code (if the server asks for one)") }, singleLine = true, enabled = !busy,
                )
            }
            OutlinedTextField(
                words, { words = it }, Modifier.fillMaxWidth().height(120.dp), label = { Text("Recovery passphrase (12 words)") },
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, autoCorrectEnabled = false),
            )
            BusyButton(busy, if (connect) "Connect" else "Stop using the server") {
                onSubmit(server, username, invite.trim().ifBlank { null }, words)
            }
        }
    }
    ErrorText(error)
}

@Composable
private fun PairingSection(code: PairingCode?, waitingFor: String, onExpired: () -> Unit) {
    Column(
        Modifier.fillMaxWidth().padding(24.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        if (code != null) {
            QrCode(code.qrPayload)
            PairingCodeText(code.code)
            Text(
                "Scan the QR code with the other device, or type the code there.",
                textAlign = TextAlign.Center,
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Countdown(code.expiresAt, onExpired)
        }
        Row(verticalAlignment = Alignment.CenterVertically) {
            CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
            Spacer(Modifier.width(12.dp))
            Text(waitingFor, style = MaterialTheme.typography.bodyMedium)
        }
    }
}

@Composable
private fun AccountSection(
    sync: SyncManager,
    account: SyncAccountInfo,
    status: SyncStatus,
    devicesVersion: Int,
    error: String?,
    busy: Boolean,
    onShowCode: () -> Unit,
    onScan: () -> Unit,
    onEnterCode: () -> Unit,
    onTakeOver: () -> Unit,
    onHandOver: (List<SyncDevice>) -> Unit,
    onRegenerate: () -> Unit,
    onUseServer: () -> Unit,
    onLeaveServer: () -> Unit,
    onNewPassphrase: (List<String>) -> Unit,
    onLanEnabled: (Boolean) -> Unit,
) {
    val local = account.local
    val peers by sync.peers.collectAsStateWithLifecycle()
    val app = LocalContext.current.applicationContext as OpenNotesApp
    val deviceSettings by app.settings.settings.collectAsStateWithLifecycle(initialValue = null)
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    var devices by remember { mutableStateOf<List<SyncDevice>?>(null) }
    var devicesError by remember { mutableStateOf<String?>(null) }
    var removing by remember { mutableStateOf<SyncDevice?>(null) }
    var promoting by remember { mutableStateOf<SyncDevice?>(null) }
    var confirmLogout by remember { mutableStateOf(false) }
    var confirmRegenerate by remember { mutableStateOf(false) }
    var reload by remember { mutableStateOf(0) }

    // Changes made on another device (devices, roles) arrive as account notifications.
    val accountChanges by sync.accountChanges.collectAsStateWithLifecycle()
    LaunchedEffect(account, devicesVersion, reload, accountChanges) {
        runCatching { sync.devices() }
            .onSuccess {
                devices = it.sortedWith(
                    compareByDescending<SyncDevice> { d -> d.current }.thenByDescending { d -> d.admin }.thenByDescending { d -> d.lastSeenAt },
                )
                devicesError = null
            }
            .onFailure { devicesError = it.friendly() }
    }
    val admin = devices?.any { it.current && it.admin } == true

    SectionHeader(if (local) "Local group" else "Account")
    GroupedCard {
        if (local) {
            ListItem(
                headlineContent = { Text("No server") },
                supportingContent = { Text("Your devices sync directly when they are on the same network.") },
                leadingContent = { Icon(Icons.Outlined.Wifi, null, tint = MaterialTheme.colorScheme.primary) },
                colors = ListItemDefaults.colors(containerColor = Color.Transparent),
            )
        } else {
            ListItem(
                headlineContent = { Text(account.username) },
                supportingContent = { Text(account.serverUrl) },
                leadingContent = { Icon(Icons.Outlined.CloudSync, null, tint = MaterialTheme.colorScheme.primary) },
                colors = ListItemDefaults.colors(containerColor = Color.Transparent),
            )
        }
        ListItem(
            headlineContent = { Text("Status") },
            supportingContent = { Text(status.describe()) },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        )
        Row(Modifier.fillMaxWidth().padding(16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End)) {
            OutlinedButton(onClick = {
                // The administrator device can only leave as the last device (decision 0011).
                val others = devices.orEmpty().filter { !it.current }
                if (admin && others.isNotEmpty() && !local) onHandOver(others) else confirmLogout = true
            }) { Text(if (local) "Leave group" else "Log out") }
            FilledTonalButton(onClick = { sync.requestSync() }, enabled = status != SyncStatus.Syncing) { Text("Sync now") }
        }
    }
    ErrorText(error)

    SectionHeader("Devices")
    if (local) {
        Text(
            "Only the administrator device removes devices; the group then gets a new key and passphrase.",
            Modifier.padding(horizontal = 32.dp, vertical = 4.dp),
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
    GroupedCard {
        val list = devices
        when {
            devicesError != null -> ListItem(
                headlineContent = { Text("Could not load the devices") },
                supportingContent = { Text(devicesError!!) },
                colors = ListItemDefaults.colors(containerColor = Color.Transparent),
            )
            list == null -> ListItem(
                headlineContent = { Text("Loading…") },
                colors = ListItemDefaults.colors(containerColor = Color.Transparent),
            )
            else -> list.forEach { device ->
                DeviceRow(device, isAdmin = admin, onRemove = { removing = device }, onMakeAdmin = {
                    if (local) {
                        Toast.makeText(context, "In a local group, the other device takes over with the passphrase", Toast.LENGTH_LONG).show()
                    } else {
                        promoting = device
                    }
                })
            }
        }
        Spacer(Modifier.height(12.dp))
        AddDeviceRow(
            enabled = !busy,
            // Adding a device gives it all notes: confirm it's the owner first (like removing).
            options = listOf(
                AddOption(Icons.Outlined.QrCode2, "Show a code", "The new device scans the QR code or types the code", onShowCode),
                AddOption(Icons.Outlined.QrCodeScanner, "Scan the new device's code", "If the new device shows a code (e.g. a computer)", onScan),
                AddOption(Icons.Outlined.Keyboard, "Enter the new device's code", "Type the 8 characters it shows", onEnterCode),
            ).map { it.copy(onClick = { confirmWithDeviceLock(context, "Add a device", it.onClick) }) },
        )
    }

    SectionHeader("Security")
    GroupedCard {
        if (admin) {
            NavRow(Icons.Outlined.Refresh, "Regenerate passphrase and key", "If the passphrase is lost or someone else may know it", !busy) {
                confirmRegenerate = true
            }
        } else {
            NavRow(Icons.Outlined.AdminPanelSettings, "Become the administrator device", "With the recovery passphrase, e.g. if the administrator device is lost", !busy, onTakeOver)
        }
    }

    // Devices on the same network (decision 0021).
    SectionHeader("Local network")
    GroupedCard {
        if (!local) {
            Row(
                Modifier.fillMaxWidth()
                    .toggleable(deviceSettings?.lanSync == true, onValueChange = onLanEnabled, role = Role.Switch)
                    .padding(horizontal = 16.dp, vertical = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(Modifier.weight(1f)) {
                    Text("Sync over the local network", style = MaterialTheme.typography.bodyLarge)
                    Text(
                        "Fast, and also without the server; end-to-end encrypted",
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                Switch(deviceSettings?.lanSync == true, onCheckedChange = null)
            }
        }
        ListItem(
            headlineContent = { Text("May not work on every network") },
            supportingContent = { Text(LAN_DISCLAIMER) },
            leadingContent = { Icon(Icons.Outlined.Info, null) },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        )
        if (peers.isEmpty()) {
            ListItem(
                headlineContent = { Text("No other devices found on this network") },
                supportingContent = {
                    Text("Some networks (hotels, guest Wi-Fi, many offices) don't let devices see each other – a phone hotspot or a server work there.")
                },
                colors = ListItemDefaults.colors(containerColor = Color.Transparent),
            )
        } else {
            peers.forEach { peer ->
                ListItem(
                    headlineContent = { Text(peer.name) },
                    supportingContent = { Text("Connected – syncing directly") },
                    leadingContent = { Icon(Icons.Outlined.Wifi, null) },
                    colors = ListItemDefaults.colors(containerColor = Color.Transparent),
                )
            }
        }
    }

    SectionHeader("Server")
    GroupedCard {
        if (local) {
            NavRow(Icons.Outlined.CloudUpload, "Use a server", "Keeps the devices in sync when they are apart (administrator device)", !busy, onUseServer)
        } else {
            NavRow(Icons.Outlined.CloudOff, "Stop using the server", "Deletes everything on the server; the devices keep their notes (administrator device)", !busy, onLeaveServer)
        }
    }

    if (!local) {
        SectionHeader("Cloud storage")
        // Loaded again after each pass, so the numbers follow what was just sent.
        CloudStorageCard(sync, refresh = listOf(account, status !is SyncStatus.Syncing, accountChanges))
    }

    if (busy) {
        Box(Modifier.fillMaxWidth().padding(16.dp), contentAlignment = Alignment.Center) { CircularProgressIndicator() }
    }

    removing?.let { device ->
        AlertDialog(
            onDismissRequest = { removing = null },
            title = { Text("Remove “${device.name}”?") },
            text = {
                Text(
                    if (admin) {
                        "It stops syncing; its notes stay on it. If it may have been lost or stolen, also regenerate " +
                            "the passphrase and key so it can't read what is on the server."
                    } else {
                        "It stops syncing; its notes stay on it. If it may have been lost or stolen, also regenerate " +
                            "the passphrase and key on the administrator device."
                    },
                )
            },
            confirmButton = {
                Column(horizontalAlignment = Alignment.End) {
                    TextButton(onClick = {
                        removing = null
                        confirmWithDeviceLock(context, "Remove “${device.name}”") {
                            scope.launch {
                                if (local) {
                                    // A new key and passphrase without it (decision 0021).
                                    runCatching { sync.removeLocalDevice(device.id) }
                                        .onSuccess(onNewPassphrase)
                                        .onFailure { devicesError = it.friendly() }
                                } else {
                                    runCatching { sync.removeDevice(device.id) }.onFailure { devicesError = it.friendly() }
                                }
                                reload++
                            }
                        }
                    }) { Text("Remove") }
                    if (admin && !local) TextButton(onClick = {
                        removing = null
                        confirmWithDeviceLock(context, "Remove and regenerate") {
                            scope.launch {
                                runCatching { sync.removeDevice(device.id) }
                                    .onSuccess { onRegenerate() }
                                    .onFailure { devicesError = it.friendly() }
                            }
                        }
                    }) { Text("Remove and regenerate") }
                }
            },
            dismissButton = { TextButton(onClick = { removing = null }) { Text("Cancel") } },
        )
    }
    promoting?.let { device ->
        AlertDialog(
            onDismissRequest = { promoting = null },
            title = { Text("Make “${device.name}” the administrator device?") },
            text = {
                Text(
                    "The administrator device can't be removed, and only it can regenerate the passphrase. " +
                        "This phone can take the role back with the passphrase.",
                )
            },
            confirmButton = {
                TextButton(onClick = {
                    promoting = null
                    confirmWithDeviceLock(context, "Hand over the administrator role") {
                        scope.launch {
                            runCatching { sync.setAdminDevice(device.id) }.onFailure { devicesError = it.friendly() }
                            reload++
                        }
                    }
                }) { Text("Make administrator") }
            },
            dismissButton = { TextButton(onClick = { promoting = null }) { Text("Cancel") } },
        )
    }
    if (confirmRegenerate) {
        AlertDialog(
            onDismissRequest = { confirmRegenerate = false },
            title = { Text("Regenerate passphrase and key?") },
            text = {
                Text(
                    "You get a new recovery passphrase; the old one stops working. Everything on the server is " +
                        "encrypted again with a new key, which your devices pick up on their own.",
                )
            },
            confirmButton = {
                TextButton(onClick = {
                    confirmRegenerate = false
                    confirmWithDeviceLock(context, "Regenerate passphrase and key", onRegenerate)
                }) { Text("Regenerate") }
            },
            dismissButton = { TextButton(onClick = { confirmRegenerate = false }) { Text("Cancel") } },
        )
    }
    if (confirmLogout) {
        AlertDialog(
            onDismissRequest = { confirmLogout = false },
            title = { Text(if (local) "Leave the group?" else "Log out of sync?") },
            text = { Text("This phone stops syncing. Its notes stay here; your other devices keep theirs.") },
            confirmButton = {
                TextButton(onClick = {
                    confirmLogout = false
                    scope.launch { runCatching { sync.logout() }.onFailure { devicesError = it.friendly() } }
                }) { Text("Log out") }
            },
            dismissButton = { TextButton(onClick = { confirmLogout = false }) { Text("Cancel") } },
        )
    }
}

/**
 * What the account stores on the server (decision 0014): a bar of text (primary) and images and
 * files (tertiary) against the limit – or against the total without one – and a legend.
 */
@Composable
private fun CloudStorageCard(sync: SyncManager, refresh: Any) {
    val context = LocalContext.current
    var usage by remember { mutableStateOf<SyncStorageUsage?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(refresh) {
        runCatching { sync.storageUsage() }
            .onSuccess { usage = it; error = null }
            .onFailure { if (usage == null) error = it.friendly() }
    }
    val colors = MaterialTheme.colorScheme
    fun size(bytes: ULong) = Formatter.formatShortFileSize(context, bytes.toLong())
    GroupedCard {
        val u = usage
        when {
            u == null && error != null -> ListItem(
                headlineContent = { Text("Could not load the storage") },
                supportingContent = { Text(error!!) },
                colors = ListItemDefaults.colors(containerColor = Color.Transparent),
            )
            u == null -> ListItem(
                headlineContent = { Text("Loading…") },
                colors = ListItemDefaults.colors(containerColor = Color.Transparent),
            )
            else -> {
                val used = u.textBytes + u.fileBytes
                val limit = u.limit
                Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    Text(
                        if (limit != null) "${size(used)} of ${size(limit)} used" else "${size(used)} used · no limit",
                        style = MaterialTheme.typography.titleMedium,
                    )
                    StorageBar(
                        text = u.textBytes.toDouble(),
                        files = u.fileBytes.toDouble(),
                        whole = maxOf(limit?.toDouble() ?: 0.0, used.toDouble(), 1.0),
                        textColor = colors.primary,
                        filesColor = colors.tertiary,
                        track = colors.surfaceContainerHighest,
                    )
                    if (limit != null && used >= limit) {
                        Text(
                            "The storage is full: new changes stay on this phone until you delete something or the limit is raised.",
                            color = colors.error,
                            style = MaterialTheme.typography.bodySmall,
                        )
                    }
                }
                StorageLegend(colors.primary, "Text", recordsText(u.records, u.notes), size(u.textBytes))
                StorageLegend(colors.tertiary, "Images and files", plural(u.files, "file", "files"), size(u.fileBytes))
                if (limit != null) {
                    StorageLegend(
                        colors.surfaceContainerHighest,
                        "Free",
                        "Left on the server for this account",
                        size(if (limit > used) limit - used else 0uL),
                    )
                }
            }
        }
    }
}

private fun plural(n: ULong, one: String, many: String) = if (n == 1uL) "1 $one" else "$n $many"

/**
 * "12 notes · 27 other entries (…)" for the Text row. The server counts every record: also
 * folders, settings, image details and markers of deleted items; older servers don't say how
 * many of them are notes.
 */
private fun recordsText(records: ULong, notes: ULong?): String {
    if (notes == null) return plural(records, "note or other entry", "notes and other entries")
    val others = if (records > notes) records - notes else 0uL
    val text = plural(notes, "note", "notes")
    return if (others == 0uL) text else "$text · ${plural(others, "other entry", "other entries")} (folders, settings, deleted items…)"
}

/** Rounded track with the text part, then the images and files part; tiny parts keep a sliver. */
@Composable
private fun StorageBar(text: Double, files: Double, whole: Double, textColor: Color, filesColor: Color, track: Color) {
    Canvas(
        Modifier
            .fillMaxWidth()
            .height(14.dp)
            .clip(RoundedCornerShape(50)),
    ) {
        drawRect(track)
        fun part(bytes: Double) = if (bytes > 0) maxOf(bytes / whole * size.width, 3.dp.toPx().toDouble()).toFloat() else 0f
        val textWidth = part(text).coerceAtMost(size.width)
        drawRect(textColor, size = Size(textWidth, size.height))
        drawRect(
            filesColor,
            topLeft = Offset(textWidth, 0f),
            size = Size(part(files).coerceAtMost(size.width - textWidth), size.height),
        )
    }
}

@Composable
private fun StorageLegend(color: Color, title: String, subtitle: String, size: String) {
    ListItem(
        headlineContent = { Text(title) },
        supportingContent = { Text(subtitle) },
        leadingContent = { Box(Modifier.size(12.dp).clip(CircleShape).background(color)) },
        trailingContent = { Text(size, style = MaterialTheme.typography.bodyMedium) },
        colors = ListItemDefaults.colors(containerColor = Color.Transparent),
    )
}

@Composable
private fun DeviceRow(device: SyncDevice, isAdmin: Boolean, onRemove: () -> Unit, onMakeAdmin: () -> Unit) {
    val now = System.currentTimeMillis()
    var seen = when {
        device.current -> "This device"
        // A local group knows no "last seen" (no server).
        device.lastSeenAt == 0L -> "Device of the group"
        // The server's clock may be a little ahead of the phone's: never "in 0 minutes".
        else -> "Last seen " + DateUtils.getRelativeTimeSpanString(minOf(device.lastSeenAt, now), now, DateUtils.MINUTE_IN_MILLIS)
    }
    if (device.admin) seen += " · Administrator device"
    // Desktop clients name themselves "Open Notes on <host>".
    val phone = !device.name.startsWith("Open Notes on")
    var menu by remember { mutableStateOf(false) }
    ListItem(
        headlineContent = { Text(device.name) },
        supportingContent = { Text(seen) },
        leadingContent = { Icon(if (phone) Icons.Outlined.PhoneAndroid else Icons.Outlined.Computer, null) },
        trailingContent = {
            Row(verticalAlignment = Alignment.CenterVertically) {
                if (device.admin) {
                    Icon(Icons.Outlined.AdminPanelSettings, "Administrator device", tint = MaterialTheme.colorScheme.primary)
                }
                // Any device removes the others, but nobody removes the administrator device.
                if (!device.current && !device.admin) {
                    Box {
                        IconButton(onClick = { menu = true }) { Icon(Icons.Outlined.MoreVert, "Device options") }
                        DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                            if (isAdmin) {
                                DropdownMenuItem(text = { Text("Make administrator device") }, onClick = { menu = false; onMakeAdmin() })
                            }
                            DropdownMenuItem(text = { Text("Remove") }, onClick = { menu = false; onRemove() })
                        }
                    }
                }
            }
        },
        colors = ListItemDefaults.colors(containerColor = Color.Transparent),
    )
}

/** The administrator device wants to log out: explains why another device takes the role first. */
@Composable
private fun HandOverSection(others: List<SyncDevice>, busy: Boolean, error: String?, onPick: (SyncDevice) -> Unit) {
    GroupedCard(Modifier.padding(top = 8.dp)) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text("Hand over the administrator role first", style = MaterialTheme.typography.titleMedium)
            Text(
                "This phone is the administrator device. It can't be removed, so it can only log out as the " +
                    "last device – otherwise nobody could regenerate the passphrase or protect the account. " +
                    "Choose the device that becomes the administrator; this phone then logs out. Its notes stay here.",
                style = MaterialTheme.typography.bodyMedium,
            )
        }
    }
    SectionHeader("Make the administrator, then log out")
    GroupedCard {
        for (device in others) {
            val phone = !device.name.startsWith("Open Notes on")
            NavRow(
                if (phone) Icons.Outlined.PhoneAndroid else Icons.Outlined.Computer,
                device.name,
                "Becomes the administrator device",
                !busy,
            ) { onPick(device) }
        }
    }
    if (busy) {
        Box(Modifier.fillMaxWidth().padding(16.dp), contentAlignment = Alignment.Center) { CircularProgressIndicator() }
    }
    ErrorText(error)
}

/** Shown with the LAN settings (same wording on the desktop). */
private const val LAN_DISCLAIMER =
    "Firewalls, VPNs and many networks (hotels, guest Wi-Fi, offices) stop devices from reaching " +
        "each other, so syncing over the local network is unreliable. A server syncs everywhere."
