package com.example.opennotes.ui.sync

import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.consumeWindowInsets
import android.Manifest
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.text.format.DateUtils
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.content.ContextCompat
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.outlined.CloudSync
import androidx.compose.material.icons.outlined.Computer
import androidx.compose.material.icons.outlined.PhoneAndroid
import androidx.compose.material.icons.outlined.RemoveCircleOutline
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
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
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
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
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.example.opennotes.OpenNotesApp
import com.example.opennotes.data.sync.SyncAccountInfo
import com.example.opennotes.data.sync.SyncManager
import com.example.opennotes.data.sync.SyncStatus
import com.example.opennotes.ffi.SyncDevice
import com.example.opennotes.ffi.SyncException
import com.example.opennotes.ui.folders.GroupedCard
import com.example.opennotes.ui.folders.SectionHeader
import kotlinx.coroutines.launch

/** Sync settings: set up (log in / create account) or the account with its status and devices. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SyncScreen(onBack: () -> Unit) {
    val app = LocalContext.current.applicationContext as OpenNotesApp
    val sync = app.container.sync
    val account by sync.account.collectAsStateWithLifecycle()
    val status by sync.status.collectAsStateWithLifecycle()
    val scrollBehavior = TopAppBarDefaults.exitUntilCollapsedScrollBehavior()
    Scaffold(
        modifier = Modifier.nestedScroll(scrollBehavior.nestedScrollConnection),
        topBar = {
            LargeTopAppBar(
                title = { Text("Sync") },
                navigationIcon = { IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") } },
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
            if (current == null || status == SyncStatus.LoggedOut) {
                SetUpSync(sync, previous = current)
            } else {
                AccountSection(sync, current, status)
            }
        }
    }
}

/** Human readable sync status. */
fun SyncStatus.describe(): String = when (this) {
    SyncStatus.Off -> "Sync is off"
    SyncStatus.Syncing -> "Syncing…"
    is SyncStatus.UpToDate -> "Up to date · last sync " +
        DateUtils.getRelativeTimeSpanString(at, System.currentTimeMillis(), DateUtils.SECOND_IN_MILLIS)
    is SyncStatus.Offline -> "Offline – changes are kept and sent later"
    SyncStatus.LoggedOut -> "This device was logged out – log in again"
    is SyncStatus.Failed -> "Sync failed: $message"
}

private fun Throwable.friendly(): String = when (this) {
    is SyncException.WrongCredentials -> "Wrong username or password."
    is SyncException.Network -> "Cannot reach the server: $details"
    is SyncException.Server -> details
    else -> message ?: toString()
} ?: toString()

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
private fun SetUpSync(sync: SyncManager, previous: SyncAccountInfo?) {
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    /** The action waiting for the local network permission. */
    var pending by remember { mutableStateOf<(() -> Unit)?>(null) }
    var create by remember { mutableStateOf(false) }
    var server by remember { mutableStateOf(previous?.serverUrl.orEmpty()) }
    var username by remember { mutableStateOf(previous?.username.orEmpty()) }
    var password by remember { mutableStateOf("") }
    var repeat by remember { mutableStateOf("") }
    var invite by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val localNetwork = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        val action = pending
        pending = null
        if (granted) {
            action?.invoke()
        } else {
            error = "Open Notes needs the “Nearby devices” permission to reach a server on your local network. " +
                "Allow it in the app's settings, or use a server on the internet."
        }
    }
    /** Runs [action], first asking for the local network permission if the server needs it. */
    fun withLocalNetwork(action: () -> Unit) {
        val needed = Build.VERSION.SDK_INT >= 37 && isLocalServer(server) &&
            ContextCompat.checkSelfPermission(context, Manifest.permission.ACCESS_LOCAL_NETWORK) !=
            PackageManager.PERMISSION_GRANTED
        if (!needed) return action()
        pending = action
        localNetwork.launch(Manifest.permission.ACCESS_LOCAL_NETWORK)
    }

    SectionHeader(if (previous != null) "Log in again" else "Sync your notes")
    GroupedCard {
        ListItem(
            headlineContent = { Text("End-to-end encrypted") },
            supportingContent = {
                Text(
                    "Notes are encrypted on this phone before they are sent – the server cannot read them. " +
                        "Use the same password on all your devices; it also becomes this phone's encryption password. " +
                        "If you forget it, your notes cannot be recovered on new devices.",
                )
            },
            leadingContent = { Icon(Icons.Outlined.CloudSync, null, tint = MaterialTheme.colorScheme.primary) },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        )
        Column(Modifier.padding(horizontal = 16.dp).padding(bottom = 16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
                SegmentedButton(!create, { create = false }, SegmentedButtonDefaults.itemShape(0, 2)) { Text("Log in") }
                SegmentedButton(create, { create = true }, SegmentedButtonDefaults.itemShape(1, 2)) { Text("New account") }
            }
            OutlinedTextField(
                server, { server = it }, Modifier.fillMaxWidth(), label = { Text("Server") },
                placeholder = { Text("notes.example.org") }, singleLine = true, enabled = !busy,
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri),
            )
            OutlinedTextField(username, { username = it }, Modifier.fillMaxWidth(), label = { Text("Username") }, singleLine = true, enabled = !busy)
            OutlinedTextField(
                password, { password = it }, Modifier.fillMaxWidth(), label = { Text("Password") }, singleLine = true, enabled = !busy,
                visualTransformation = PasswordVisualTransformation(),
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
            )
            if (create) {
                OutlinedTextField(
                    repeat, { repeat = it }, Modifier.fillMaxWidth(), label = { Text("Repeat password") }, singleLine = true,
                    enabled = !busy, visualTransformation = PasswordVisualTransformation(),
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                )
                OutlinedTextField(
                    invite, { invite = it }, Modifier.fillMaxWidth(), label = { Text("Invite code (if the server asks for one)") },
                    singleLine = true, enabled = !busy,
                )
            }
            error?.let { Text(it, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodyMedium) }
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End, verticalAlignment = Alignment.CenterVertically) {
                if (busy) {
                    CircularProgressIndicator(Modifier.size(24.dp))
                    Spacer(Modifier.width(16.dp))
                }
                Button(
                    enabled = !busy,
                    onClick = {
                        error = when {
                            server.isBlank() -> "Enter the address of your sync server."
                            username.isBlank() -> "Enter a username."
                            password.isEmpty() -> "Enter your password."
                            create && password.length < 8 -> "Use at least 8 characters for a new account."
                            create && password != repeat -> "The passwords do not match."
                            else -> null
                        }
                        if (error != null) return@Button
                        withLocalNetwork {
                            busy = true
                            scope.launch {
                                runCatching {
                                    if (create) sync.register(server.trim(), username.trim(), password, invite.trim())
                                    else sync.login(server.trim(), username.trim(), password)
                                }.onFailure { error = it.friendly() }
                                busy = false
                            }
                        }
                    },
                ) { Text(if (create) "Create account" else "Log in") }
            }
        }
    }
}

@Composable
private fun AccountSection(sync: SyncManager, account: SyncAccountInfo, status: SyncStatus) {
    val scope = rememberCoroutineScope()
    var devices by remember { mutableStateOf<List<SyncDevice>?>(null) }
    var devicesError by remember { mutableStateOf<String?>(null) }
    var removing by remember { mutableStateOf<SyncDevice?>(null) }
    var confirmLogout by remember { mutableStateOf(false) }

    suspend fun loadDevices() {
        runCatching { sync.devices() }
            .onSuccess { devices = it.sortedWith(compareByDescending<SyncDevice> { d -> d.current }.thenByDescending { d -> d.lastSeenAt }); devicesError = null }
            .onFailure { devicesError = it.friendly() }
    }
    LaunchedEffect(account) { loadDevices() }

    SectionHeader("Account")
    GroupedCard {
        ListItem(
            headlineContent = { Text(account.username) },
            supportingContent = { Text(account.serverUrl) },
            leadingContent = { Icon(Icons.Outlined.CloudSync, null, tint = MaterialTheme.colorScheme.primary) },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        )
        ListItem(
            headlineContent = { Text("Status") },
            supportingContent = { Text(status.describe()) },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        )
        Row(Modifier.fillMaxWidth().padding(16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End)) {
            OutlinedButton(onClick = { confirmLogout = true }) { Text("Log out") }
            FilledTonalButton(onClick = { sync.requestSync() }, enabled = status != SyncStatus.Syncing) { Text("Sync now") }
        }
    }

    SectionHeader("Devices")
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
            else -> list.forEach { device -> DeviceRow(device) { removing = device } }
        }
    }

    removing?.let { device ->
        AlertDialog(
            onDismissRequest = { removing = null },
            title = { Text("Remove “${device.name}”?") },
            text = {
                Text(
                    "The device is logged out and stops syncing. Its notes stay on it. " +
                        "It can join again with the account password.",
                )
            },
            confirmButton = {
                TextButton(onClick = {
                    removing = null
                    scope.launch {
                        runCatching { sync.removeDevice(device.id) }.onFailure { devicesError = it.friendly() }
                        loadDevices()
                    }
                }) { Text("Remove") }
            },
            dismissButton = { TextButton(onClick = { removing = null }) { Text("Cancel") } },
        )
    }
    if (confirmLogout) {
        AlertDialog(
            onDismissRequest = { confirmLogout = false },
            title = { Text("Log out of sync?") },
            text = { Text("This phone stops syncing. Its notes stay here; your other devices keep theirs.") },
            confirmButton = {
                TextButton(onClick = {
                    confirmLogout = false
                    scope.launch { runCatching { sync.logout() } }
                }) { Text("Log out") }
            },
            dismissButton = { TextButton(onClick = { confirmLogout = false }) { Text("Cancel") } },
        )
    }
}

@Composable
private fun DeviceRow(device: SyncDevice, onRemove: () -> Unit) {
    val now = System.currentTimeMillis()
    val seen = if (device.current) "This device" else
        "Last seen " + DateUtils.getRelativeTimeSpanString(device.lastSeenAt, now, DateUtils.MINUTE_IN_MILLIS)
    // Desktop clients name themselves "Open Notes on <host>".
    val phone = !device.name.startsWith("Open Notes on")
    ListItem(
        headlineContent = { Text(device.name) },
        supportingContent = { Text(seen) },
        leadingContent = { Icon(if (phone) Icons.Outlined.PhoneAndroid else Icons.Outlined.Computer, null) },
        trailingContent = {
            if (!device.current) {
                IconButton(onClick = onRemove) { Icon(Icons.Outlined.RemoveCircleOutline, "Remove device") }
            }
        },
        colors = ListItemDefaults.colors(containerColor = Color.Transparent),
    )
}
