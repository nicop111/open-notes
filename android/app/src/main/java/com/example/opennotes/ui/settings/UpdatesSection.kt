package com.example.opennotes.ui.settings

import android.content.ActivityNotFoundException
import android.content.Intent
import android.net.Uri
import android.text.format.DateUtils
import android.text.format.Formatter
import android.widget.Toast
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.SystemUpdate
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.example.opennotes.data.settings.Settings
import com.example.opennotes.data.settings.SettingsRepository
import com.example.opennotes.data.update.UpdateManager
import com.example.opennotes.data.update.UpdateState
import com.example.opennotes.ui.folders.GroupedCard
import com.example.opennotes.ui.folders.SectionHeader
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * Settings → Updates (decision 0023): the daily check, install automatically or only show the
 * update icon, the state with the "Update" button, and Obtainium as another way. [reveal]:
 * scrolled into view (the update icon in the top bars opens Settings here).
 */
@Composable
fun UpdatesSection(updates: UpdateManager, repo: SettingsRepository, settings: Settings, reveal: Boolean) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val state by updates.state.collectAsStateWithLifecycle()
    val lastCheck by updates.lastCheck.collectAsStateWithLifecycle()
    val requester = remember { BringIntoViewRequester() }
    LaunchedEffect(reveal) {
        if (reveal) {
            delay(150) // after the screen's first layout
            requester.bringIntoView()
        }
    }

    SectionHeader("Updates")
    GroupedCard(Modifier.bringIntoViewRequester(requester)) {
        SwitchRow("Check for updates", "Asks GitHub once a day whether there is a newer version", settings.updateCheck) {
            scope.launch {
                repo.setUpdateCheck(it)
                if (it) updates.checkIfDue()
            }
        }
        if (settings.updateCheck) {
            SwitchRow(
                "Install updates automatically",
                "Otherwise an icon next to the sync icon shows that an update is ready",
                settings.autoUpdate,
            ) {
                scope.launch {
                    repo.setAutoUpdate(it)
                    if (it) updates.checkIfDue()
                }
            }
        }
        if (!updates.isReleaseBuild) {
            ListItem(
                headlineContent = { Text("Development build") },
                supportingContent = { Text("Builds that aren't a release get no updates") },
                colors = ListItemDefaults.colors(containerColor = Color.Transparent),
            )
        } else {
            UpdateStateRow(state, lastCheck, updates)
        }
        ListItem(
            headlineContent = { Text("Get updates with Obtainium") },
            supportingContent = { Text("An app that keeps apps from GitHub up to date") },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
            modifier = Modifier.clickable {
                try {
                    context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(UpdateManager.OBTAINIUM_LINK)))
                } catch (_: ActivityNotFoundException) {
                    Toast.makeText(context, "Obtainium is not installed", Toast.LENGTH_SHORT).show()
                    runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(OBTAINIUM_PAGE))) }
                }
            },
        )
    }
}

@Composable
private fun UpdateStateRow(state: UpdateState, lastCheck: Long, updates: UpdateManager) {
    val context = LocalContext.current
    val checked = if (lastCheck == 0L) "Not checked yet"
    else "Checked " + DateUtils.getRelativeTimeSpanString(lastCheck, System.currentTimeMillis(), DateUtils.MINUTE_IN_MILLIS)
    fun openPage(url: String) {
        runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url))) }
    }
    when (state) {
        UpdateState.None -> ListItem(
            headlineContent = { Text("Open Notes is up to date") },
            supportingContent = { Text(checked) },
            trailingContent = { TextButton(onClick = updates::checkNowInBackground) { Text("Check now") } },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        )
        UpdateState.Checking -> ListItem(
            headlineContent = { Text("Checking for updates…") },
            trailingContent = { CircularProgressIndicator(Modifier.size(24.dp), strokeWidth = 2.dp) },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        )
        is UpdateState.Available -> ListItem(
            headlineContent = { Text("Version ${state.info.version} is available") },
            supportingContent = {
                Column {
                    val size = state.info.size.toLong()
                    if (size > 0) Text(Formatter.formatShortFileSize(context, size))
                    TextButton(onClick = { openPage(state.info.pageUrl) }) { Text("What's new") }
                }
            },
            leadingContent = { Icon(Icons.Outlined.SystemUpdate, null, tint = MaterialTheme.colorScheme.primary) },
            trailingContent = { Button(onClick = { updates.installInBackground(state.info) }) { Text("Update") } },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        )
        is UpdateState.Downloading, is UpdateState.Installing -> ListItem(
            headlineContent = { Text(if (state is UpdateState.Downloading) "Downloading the update…" else "Installing…") },
            supportingContent = { Text("Open Notes restarts when it is done") },
            trailingContent = { CircularProgressIndicator(Modifier.size(24.dp), strokeWidth = 2.dp) },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        )
        is UpdateState.NeedsConfirmation -> ListItem(
            headlineContent = { Text("Version ${state.info.version} is ready to install") },
            supportingContent = { Text("Android asks you to confirm it") },
            leadingContent = { Icon(Icons.Outlined.SystemUpdate, null, tint = MaterialTheme.colorScheme.primary) },
            trailingContent = { Button(onClick = { updates.confirm(state) }) { Text("Install") } },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        )
        is UpdateState.Failed -> ListItem(
            headlineContent = { Text(state.message) },
            supportingContent = {
                state.info?.let { info ->
                    TextButton(onClick = { openPage(info.pageUrl) }) { Text("Download from GitHub") }
                } ?: Text(checked)
            },
            trailingContent = {
                val info = state.info
                if (info != null) {
                    Button(onClick = { updates.installInBackground(info) }) { Text("Try again") }
                } else {
                    TextButton(onClick = updates::checkNowInBackground) { Text("Check now") }
                }
            },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        )
    }
}

private const val OBTAINIUM_PAGE = "https://obtainium.imranr.dev"
