package com.example.opennotes.ui.settings

import android.widget.Toast
import android.net.Uri
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material.icons.outlined.Lock
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.RadioButton
import androidx.compose.material3.TextButton
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Alignment
import com.example.opennotes.data.crypto.WrongPasswordException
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
import com.example.opennotes.data.settings.SyncedSettings
import com.example.opennotes.ui.clipboard.ClipLifetimeDialog
import com.example.opennotes.ui.clipboard.lifetimeLabel
import com.example.opennotes.data.settings.ThemeMode
import com.example.opennotes.ui.common.PasswordDialog
import com.example.opennotes.ui.common.SetPasswordDialog
import com.example.opennotes.ui.folders.GroupedCard
import com.example.opennotes.ui.folders.SectionHeader
import com.example.opennotes.ui.sync.describe
import kotlinx.coroutines.launch
import java.time.LocalDate

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SettingsScreen(onBack: () -> Unit, onOpenSync: () -> Unit = {}) {
    val app = LocalContext.current.applicationContext as OpenNotesApp
    val repo = app.settings
    val settings by repo.settings.collectAsStateWithLifecycle(Settings())
    val syncedRepo = app.container.syncedSettings
    val synced by syncedRepo.settings.collectAsStateWithLifecycle(SyncedSettings())
    var lifetimeDialog by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val scrollBehavior = TopAppBarDefaults.exitUntilCollapsedScrollBehavior()
    val context = LocalContext.current
    var busy by remember { mutableStateOf(false) }

    val encryption = app.encryption
    var hasPassword by remember { mutableStateOf(encryption.hasPassword) }
    var dialog by remember { mutableStateOf<SettingsDialog?>(null) }
    var exportAfterPassword by remember { mutableStateOf(false) }
    var legacyLocked by remember { mutableStateOf(0) }
    LaunchedEffect(Unit) { legacyLocked = app.container.notes.legacyLockedCount() }

    fun toast(text: String) = Toast.makeText(context, text, Toast.LENGTH_LONG).show()

    fun exportTo(uri: Uri?, encrypted: Boolean) {
        if (uri == null) return
        busy = true
        scope.launch {
            runCatching { app.container.backup.export(uri, encrypted) }
                .onSuccess { toast("Exported $it notes" + if (encrypted) " (encrypted)" else "") }
                .onFailure { toast("Export failed: ${it.message}") }
            busy = false
        }
    }
    val exportPlainLauncher = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/zip")) {
        exportTo(it, encrypted = false)
    }
    val exportEncryptedLauncher = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/octet-stream")) {
        exportTo(it, encrypted = true)
    }
    fun importFrom(uri: Uri, password: String?) {
        busy = true
        scope.launch {
            runCatching { app.container.backup.import(uri, password) }
                .onSuccess { toast("Imported ${it.notesAdded} new and ${it.notesUpdated} updated notes") }
                .onFailure { toast("Import failed: ${it.message}") }
            busy = false
        }
    }
    val importLauncher = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        scope.launch {
            if (app.container.backup.isEncrypted(uri)) dialog = SettingsDialog.ImportPassword(uri) else importFrom(uri, null)
        }
    }
    fun startEncryptedExport() = exportEncryptedLauncher.launch("open-notes-${LocalDate.now()}.onbackup")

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

            // Synced to the user's other devices (the settings record); sorting and grouping are
            // chosen per list in its menu.
            SectionHeader("Notes")
            GroupedCard {
                SwitchRow("New notes start with a title", "The first line of a new note uses the Title style", synced.startWithTitle) {
                    scope.launch { syncedRepo.setStartWithTitle(it) }
                }
                SwitchRow("Sort checked items", "Move checked items to the bottom of a checklist", synced.sortCheckedItems) {
                    scope.launch { syncedRepo.setSortCheckedItems(it) }
                }
                SwitchRow("Show notes of subfolders", "A folder also lists the notes of its subfolders", synced.showSubfolderNotes) {
                    scope.launch { syncedRepo.setShowSubfolderNotes(it) }
                }
                SwitchRow(
                    "Save new photos to gallery",
                    "Photos and scans taken in Open Notes are also saved, unencrypted, to Pictures/Open Notes",
                    settings.saveCapturesToGallery,
                ) {
                    scope.launch { repo.setSaveCapturesToGallery(it) }
                }
            }

            SectionHeader("Clipboard")
            GroupedCard {
                SwitchRow(
                    "Clipboard",
                    "Pin text snippets for your other devices; adds “Clipboard” to the share menu",
                    settings.clipboardEnabled,
                ) {
                    scope.launch { repo.setClipboardEnabled(it) }
                }
                if (settings.clipboardEnabled) {
                    ActionRow(
                        "Keep snippets for",
                        "${lifetimeLabel(synced.clipLifetimeMinutes)} – then they are deleted on all devices and the server",
                    ) { lifetimeDialog = true }
                }
            }
            if (lifetimeDialog) {
                ClipLifetimeDialog(
                    current = synced.clipLifetimeMinutes,
                    onPick = { minutes ->
                        lifetimeDialog = false
                        scope.launch { syncedRepo.setClipLifetime(minutes) }
                    },
                    onDismiss = { lifetimeDialog = false },
                )
            }

            SectionHeader("Sync")
            GroupedCard {
                val syncAccount by app.container.sync.account.collectAsStateWithLifecycle()
                val syncStatus by app.container.sync.status.collectAsStateWithLifecycle()
                ActionRow(
                    "Sync",
                    syncAccount?.let { "${it.username} on ${it.serverUrl.removePrefix("https://")} · ${syncStatus.describe()}" }
                        ?: "Keep your notes in sync with your other devices – end-to-end encrypted",
                    onOpenSync,
                )
            }

            SectionHeader("Encryption")
            GroupedCard {
                ActionRow(
                    if (hasPassword) "Change encryption password" else "Set encryption password",
                    "Needed to open encrypted backups and to get your notes back on another device or after a phone restore." +
                        if (hasPassword) "" else " Not set yet.",
                ) { dialog = SettingsDialog.SetPassword }
                if (legacyLocked > 0) {
                    ActionRow(
                        "Convert locked notes ($legacyLocked)",
                        "Notes locked with an older version need their old lock password once",
                    ) { dialog = SettingsDialog.ConvertLegacy }
                }
            }

            SectionHeader("Backup")
            GroupedCard {
                ActionRow("Export all notes", "Save folders, notes and attachments, encrypted or as a plain .zip") {
                    if (!busy) dialog = SettingsDialog.ExportChoice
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
                        Text("Version ${BuildConfig.VERSION_NAME} · note format v${NoteDocument.CURRENT_VERSION}")
                    },
                    colors = ListItemDefaults.colors(containerColor = Color.Transparent),
                )
                ListItem(
                    headlineContent = { Text("Your notes are encrypted") },
                    supportingContent = {
                        Text(
                            "Notes, folders, the search index and all attachments are stored encrypted on this " +
                                "device (AES-256). The key is protected by this phone's secure hardware, so the " +
                                "app opens without a password.",
                        )
                    },
                    leadingContent = { Icon(Icons.Outlined.Lock, null, tint = MaterialTheme.colorScheme.primary) },
                    colors = ListItemDefaults.colors(containerColor = Color.Transparent),
                )
            }
        }
    }
    when (val d = dialog) {
        SettingsDialog.SetPassword -> SetPasswordDialog(
            title = if (hasPassword) "Change encryption password" else "Set encryption password",
            message = "This password protects the key of your encrypted notes outside this phone: encrypted " +
                "backups, restoring your notes on another device or after a phone restore, and later sync.\n\n" +
                "There is no way to reset it. If you lose this password, encrypted backups and data from other " +
                "devices cannot be decrypted and are lost.",
            requireAcknowledgement = "I understand that my data cannot be recovered without this password",
            onDismiss = { dialog = null },
        ) { password, hint ->
            dialog = null
            scope.launch {
                val pendingExport = exportAfterPassword
                runCatching { encryption.setPassword(password, hint) }
                    .onSuccess {
                        hasPassword = true
                        toast("Encryption password saved")
                        if (pendingExport) startEncryptedExport()
                    }
                    .onFailure { toast("Could not save the password: ${it.message}") }
                exportAfterPassword = false
            }
        }
        SettingsDialog.ExportChoice -> ExportChoiceDialog(
            onDismiss = { dialog = null },
            onChoose = { encrypted ->
                dialog = null
                when {
                    !encrypted -> exportPlainLauncher.launch("open-notes-${LocalDate.now()}.zip")
                    hasPassword -> startEncryptedExport()
                    else -> {
                        // Encrypted backups are opened with the encryption password, so it must exist first.
                        exportAfterPassword = true
                        dialog = SettingsDialog.SetPassword
                    }
                }
            },
        )
        is SettingsDialog.ImportPassword -> PasswordDialog(
            title = "Encrypted backup",
            hint = null,
            label = "Encryption password of the backup",
            onDismiss = { dialog = null },
        ) { password ->
            try {
                val result = app.container.backup.import(d.uri, password)
                dialog = null
                toast("Imported ${result.notesAdded} new and ${result.notesUpdated} updated notes")
                true
            } catch (_: WrongPasswordException) {
                false
            } catch (e: Exception) {
                dialog = null
                toast("Import failed: ${e.message}")
                true
            }
        }
        SettingsDialog.ConvertLegacy -> PasswordDialog(
            title = "Convert locked notes",
            hint = null,
            label = "Old lock password",
            onDismiss = { dialog = null },
        ) { password ->
            runCatching { app.container.notes.convertLegacyLockedNotes(password) }
                .onSuccess {
                    dialog = null
                    legacyLocked = app.container.notes.legacyLockedCount()
                    toast("Converted $it notes")
                }
                .isSuccess
        }
        null -> {}
    }
}

private sealed interface SettingsDialog {
    data object SetPassword : SettingsDialog
    data object ExportChoice : SettingsDialog
    data class ImportPassword(val uri: Uri) : SettingsDialog
    data object ConvertLegacy : SettingsDialog
}

@Composable
private fun ExportChoiceDialog(onDismiss: () -> Unit, onChoose: (encrypted: Boolean) -> Unit) {
    var encrypted by remember { mutableStateOf(true) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Export all notes") },
        text = {
            Column {
                ExportOption(
                    selected = encrypted,
                    title = "Encrypted (recommended)",
                    description = "Can only be opened with your encryption password.",
                ) { encrypted = true }
                ExportOption(
                    selected = !encrypted,
                    title = "Not encrypted",
                    description = "A plain .zip with all notes and pictures. Anyone with the file can read it.",
                ) { encrypted = false }
            }
        },
        confirmButton = { TextButton(onClick = { onChoose(encrypted) }) { Text("Export") } },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

@Composable
private fun ExportOption(selected: Boolean, title: String, description: String, onSelect: () -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .clickable(onClick = onSelect)
            .padding(vertical = 8.dp),
        verticalAlignment = Alignment.Top,
    ) {
        RadioButton(selected = selected, onClick = onSelect)
        Column(Modifier.padding(start = 8.dp, top = 12.dp)) {
            Text(title, style = MaterialTheme.typography.bodyLarge)
            Text(description, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}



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
