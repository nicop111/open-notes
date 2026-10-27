package com.example.opennotes.ui.sync

import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.layout.Box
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
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.example.opennotes.OpenNotesApp
import com.example.opennotes.data.sync.SyncStatus

/**
 * Sync state in a top bar: up to date, synchronizing or offline (problems count as offline:
 * nothing reaches the server). Tapping it explains the state. Hidden while sync is off.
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
