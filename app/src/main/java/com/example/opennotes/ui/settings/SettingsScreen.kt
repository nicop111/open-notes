package com.example.opennotes.ui.settings

import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LargeTopAppBar
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.example.opennotes.BuildConfig
import com.example.opennotes.OpenNotesApp
import com.example.opennotes.core.model.NoteDocument
import com.example.opennotes.data.settings.Settings
import com.example.opennotes.data.settings.ThemeMode
import com.example.opennotes.ui.common.PasswordDialog
import com.example.opennotes.ui.common.SetPasswordDialog
import com.example.opennotes.ui.folders.GroupedCard
import com.example.opennotes.ui.folders.SectionHeader
import kotlinx.coroutines.launch
import java.time.LocalDate

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SettingsScreen(onBack: () -> Unit) {
    val app = LocalContext.current.applicationContext as OpenNotesApp
    val repo = app.container.settings
    val settings by repo.settings.collectAsStateWithLifecycle(Settings())
    val scope = rememberCoroutineScope()
    val scrollBehavior = TopAppBarDefaults.exitUntilCollapsedScrollBehavior()
    val context = LocalContext.current
    var busy by remember { mutableStateOf(false) }

    val hasLockPassword by app.container.lock.hasPassword.collectAsStateWithLifecycle(false)
    val lockHint by app.container.lock.hint.collectAsStateWithLifecycle(null)
    val unlocked by app.container.lock.isUnlocked.collectAsStateWithLifecycle()
    var lockDialog by remember { mutableStateOf<LockDialog?>(null) }

    fun toast(text: String) = Toast.makeText(context, text, Toast.LENGTH_LONG).show()

    val exportLauncher = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/zip")) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        busy = true
        scope.launch {
            runCatching { app.container.backup.export(uri) }
                .onSuccess { toast("Exported $it notes") }
                .onFailure { toast("Export failed: ${it.message}") }
            busy = false
        }
    }
    val importLauncher = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        busy = true
        scope.launch {
            runCatching { app.container.backup.import(uri) }
                .onSuccess { toast("Imported ${it.notesAdded} new and ${it.notesUpdated} updated notes") }
                .onFailure { toast("Import failed: ${it.message}") }
            busy = false
        }
    }

    Scaffold(
        modifier = Modifier.nestedScroll(scrollBehavior.nestedScrollConnection),
        topBar = {
            LargeTopAppBar(
                title = { Text("Settings") },
                navigationIcon = { IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") } },
                scrollBehavior = scrollBehavior,
            )
        },
    ) { padding ->
        Column(
            Modifier
                .fillMaxSize()
                .padding(padding)
                .verticalScroll(rememberScrollState())
                .padding(bottom = 32.dp),
        ) {
            SectionHeader("Appearance")
            GroupedCard {
                Column(Modifier.padding(16.dp)) {
                    Text("Theme", style = MaterialTheme.typography.bodyLarge, modifier = Modifier.padding(bottom = 8.dp))
                    SingleChoiceSegmentedButtonRow {
                        val modes = ThemeMode.entries
                        modes.forEachIndexed { i, mode ->
                            SegmentedButton(
                                selected = settings.themeMode == mode,
                                onClick = { scope.launch { repo.setThemeMode(mode) } },
                                shape = SegmentedButtonDefaults.itemShape(i, modes.size),
                            ) { Text(mode.name) }
                        }
                    }
                }
                SwitchRow("Dynamic color", "Use colors from your wallpaper", settings.dynamicColor) {
                    scope.launch { repo.setDynamicColor(it) }
                }
            }

            SectionHeader("Notes")
            GroupedCard {
                SwitchRow("New notes start with a title", "The first line of a new note uses the Title style", settings.startWithTitle) {
                    scope.launch { repo.setStartWithTitle(it) }
                }
                SwitchRow("Sort checked items", "Move checked items to the bottom of a checklist", settings.sortCheckedItems) {
                    scope.launch { repo.setSortCheckedItems(it) }
                }
                SwitchRow("Group notes by date", null, settings.groupByDate) {
                    scope.launch { repo.setGroupByDate(it) }
                }
                SwitchRow(
                    "Save new photos to gallery",
                    "Photos and scans taken in Open Notes are also saved to Pictures/Open Notes (not for locked notes)",
                    settings.saveCapturesToGallery,
                ) {
                    scope.launch { repo.setSaveCapturesToGallery(it) }
                }
            }

            SectionHeader("Locked notes")
            GroupedCard {
                if (!hasLockPassword) {
                    ActionRow("Set notes password", "Used to lock notes. Locked notes are encrypted on this device and in backups.") {
                        lockDialog = LockDialog.Set
                    }
                } else {
                    ActionRow("Change password", "Re-encrypts all locked notes with a new password") {
                        lockDialog = if (unlocked) LockDialog.Change else LockDialog.UnlockThenChange
                    }
                    if (unlocked) ActionRow("Lock now", "Lock all locked notes again") { app.container.lock.lockNow() }
                }
            }

            SectionHeader("Backup")
            GroupedCard {
                ActionRow("Export all notes", "Save folders, notes and attachments to a .zip file") {
                    if (!busy) exportLauncher.launch("open-notes-${LocalDate.now()}.zip")
                }
                ActionRow("Import backup", "Merge notes from an Open Notes backup; newer versions win") {
                    if (!busy) importLauncher.launch(arrayOf("application/zip", "application/octet-stream"))
                }
            }

            SectionHeader("About")
            GroupedCard {
                ListItem(
                    headlineContent = { Text("Open Notes") },
                    supportingContent = {
                        Text("Version ${BuildConfig.VERSION_NAME} · note format v${NoteDocument.CURRENT_VERSION} · all data is stored on this device")
                    },
                    colors = ListItemDefaults.colors(containerColor = Color.Transparent),
                )
            }
        }
    }
    when (lockDialog) {
        LockDialog.Set -> SetPasswordDialog(onDismiss = { lockDialog = null }) { password, hint ->
            lockDialog = null
            scope.launch { app.container.lock.setPassword(password, hint) }
        }
        LockDialog.UnlockThenChange -> PasswordDialog(title = "Enter current password", hint = lockHint, onDismiss = { lockDialog = null }) {
            app.container.lock.unlock(it).also { ok -> if (ok) lockDialog = LockDialog.Change }
        }
        LockDialog.Change -> SetPasswordDialog(title = "New notes password", onDismiss = { lockDialog = null }) { password, hint ->
            lockDialog = null
            scope.launch {
                runCatching { app.container.notes.changeLockPassword(password, hint) }
                    .onSuccess { toast("Password changed") }
                    .onFailure { toast("Could not change password: ${it.message}") }
            }
        }
        null -> {}
    }
}

private enum class LockDialog { Set, UnlockThenChange, Change }

@Composable
fun SwitchRow(title: String, subtitle: String?, checked: Boolean, onChange: (Boolean) -> Unit) {
    ListItem(
        headlineContent = { Text(title) },
        supportingContent = subtitle?.let { { Text(it) } },
        trailingContent = { Switch(checked = checked, onCheckedChange = onChange) },
        colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        modifier = Modifier.clickable { onChange(!checked) },
    )
}

@Composable
fun ActionRow(title: String, subtitle: String?, onClick: () -> Unit) {
    ListItem(
        headlineContent = { Text(title) },
        supportingContent = subtitle?.let { { Text(it) } },
        colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        modifier = Modifier.clickable(onClick = onClick),
    )
}
