package com.example.opennotes.ui.sync

import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.CloudDone
import androidx.compose.material.icons.outlined.CloudOff
import androidx.compose.material.icons.outlined.Sync
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.addPathNodes
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.example.opennotes.OpenNotesApp
import com.example.opennotes.data.sync.SyncStatus

/**
 * Sync state in a top bar: up to date, synchronizing, cloud storage full or offline (other
 * problems count as offline: nothing reaches the server). Tapping it explains the state. Hidden
 * while sync is off.
 */
@Composable
fun SyncIndicator() {
    val app = LocalContext.current.applicationContext as OpenNotesApp
    val sync = app.container.sync
    val account by sync.account.collectAsStateWithLifecycle()
    val status by sync.status.collectAsStateWithLifecycle()
    if (account == null) return
    var open by remember { mutableStateOf(false) }
    val (icon, label) = when (status) {
        SyncStatus.Syncing -> Icons.Outlined.Sync to "Synchronizing"
        is SyncStatus.StorageFull -> CloudFull to "Cloud storage full"
        is SyncStatus.UpToDate, SyncStatus.Off -> Icons.Outlined.CloudDone to "Synced"
        else -> Icons.Outlined.CloudOff to "Offline"
    }
    val message = when (val s = status) {
        SyncStatus.Syncing -> "Synchronizing…"
        is SyncStatus.UpToDate, SyncStatus.Off -> "All notes are up to date."
        is SyncStatus.Offline -> "Offline – changes are kept on this device and sent later."
        is SyncStatus.StorageFull ->
            "The cloud storage is full: new changes stay on this device until there is space (Settings → Sync → Cloud storage)."
        SyncStatus.LoggedOut -> "Not syncing: this device was logged out. Add it again in Settings → Sync."
        SyncStatus.Removed -> "Not syncing: this phone was removed from the account. Its notes stay here."
        is SyncStatus.Failed -> "Not syncing: ${s.message}"
    }
    Box {
        IconButton(onClick = { open = true }) {
            val modifier = if (status == SyncStatus.Syncing) {
                val angle by rememberInfiniteTransition(label = "sync").animateFloat(
                    initialValue = 360f,
                    targetValue = 0f,
                    animationSpec = infiniteRepeatable(tween(1200, easing = LinearEasing), RepeatMode.Restart),
                    label = "sync-rotation",
                )
                Modifier.rotate(angle)
            } else {
                Modifier
            }
            Icon(icon, label, modifier)
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            Text(
                message,
                style = MaterialTheme.typography.bodyMedium,
                modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp).widthIn(max = 260.dp),
            )
        }
    }
}

/**
 * "Cloud storage is full" below a top bar while the last pass couldn't send everything; "Details"
 * opens Settings → Sync (Cloud storage). Nothing while there is space or sync is off.
 */
@Composable
fun StorageFullBanner(onDetails: () -> Unit) {
    val app = LocalContext.current.applicationContext as OpenNotesApp
    val status by app.container.sync.status.collectAsStateWithLifecycle()
    if (status !is SyncStatus.StorageFull) return
    Surface(color = MaterialTheme.colorScheme.errorContainer, modifier = Modifier.fillMaxWidth()) {
        Row(
            Modifier.padding(start = 16.dp, end = 8.dp, top = 4.dp, bottom = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Icon(CloudFull, null)
            Text(
                "Cloud storage is full – some changes aren’t synced",
                style = MaterialTheme.typography.bodyMedium,
                modifier = Modifier.weight(1f),
            )
            TextButton(onClick = onDetails) { Text("Details") }
        }
    }
}

/** Material "cloud_queue" (outlined, Apache 2.0) with an exclamation mark; same as the desktop icon. */
val CloudFull: ImageVector by lazy {
    ImageVector.Builder("CloudFull", 24.dp, 24.dp, 24f, 24f)
        .addPath(
            addPathNodes(
                "M19.35 10.04C18.67 6.59 15.64 4 12 4 9.11 4 6.6 5.64 5.35 8.04 2.34 8.36 0 10.91 0 14c0 3.31 2.69 6 6 6h13" +
                    "c2.76 0 5-2.24 5-5 0-2.64-2.05-4.78-4.65-4.96zM19 18H6c-2.21 0-4-1.79-4-4 0-2.05 1.53-3.76 3.56-3.97" +
                    "l1.07-.11.5-.95C8.08 7.14 9.94 6 12 6c2.62 0 4.88 1.86 5.39 4.43l.3 1.5 1.53.11c1.56.1 2.78 1.41 2.78 2.96" +
                    " 0 1.65-1.35 3-3 3zM11 8.5h2v5h-2zM11 14.5h2v2h-2z",
            ),
            fill = SolidColor(Color.Black),
        )
        .build()
}
