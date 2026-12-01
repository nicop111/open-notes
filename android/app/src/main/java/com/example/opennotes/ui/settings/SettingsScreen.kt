package com.example.opennotes.ui.settings

import android.content.Intent
import android.widget.Toast
import android.net.Uri
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material.icons.outlined.CloudSync
import androidx.compose.material.icons.outlined.Lock
import androidx.compose.material.icons.outlined.Code
import androidx.compose.material.icons.automirrored.outlined.OpenInNew
import androidx.compose.animation.animateContentSize
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.graphics.vector.ImageVector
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
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.filled.Check
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import com.example.opennotes.ui.theme.ColorThemes
import com.example.opennotes.ui.theme.colorTheme
import kotlinx.coroutines.launch
import java.time.LocalDate

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SettingsScreen(onBack: () -> Unit, onOpenSync: () -> Unit = {}, showUpdates: Boolean = false) {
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

    var dialog by remember { mutableStateOf<SettingsDialog?>(null) }
    /** Password (and hint) chosen for the encrypted backup being saved. */
    var backupPassword by remember { mutableStateOf<Pair<String, String?>?>(null) }
    var legacyLocked by remember { mutableStateOf(0) }
    LaunchedEffect(Unit) { legacyLocked = app.container.notes.legacyLockedCount() }

    fun toast(text: String) = Toast.makeText(context, text, Toast.LENGTH_LONG).show()

    fun exportTo(uri: Uri?, encrypted: Boolean) {
        val password = backupPassword.takeIf { encrypted }
        backupPassword = null
        if (uri == null) return
        busy = true
        scope.launch {
            // With sync, files other than images may still be on the server only (decision 0018).
            runCatching { app.container.sync.downloadAllFiles() }
                .onFailure { toast("Some files could not be downloaded: ${it.message}") }
            runCatching { app.container.backup.export(uri, password?.first, password?.second) }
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
                ColorThemeRow(settings.colorTheme, enabled = !settings.dynamicColor) { id ->
                    scope.launch { repo.setColorTheme(id) }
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
                SwitchRow(
                    "Cleanup links",
                    "Removes tracking parameters (like utm_source or fbclid) from links you paste into a note or the " +
                        "clipboard. Websites use them to recognize where a click came from – removing them keeps a link " +
                        "you open on another device from tying your devices together.",
                    synced.cleanLinks,
                ) {
                    scope.launch { syncedRepo.setCleanLinks(it) }
                }
                SwitchRow("Show notes of subfolders", "A folder also lists the notes of its subfolders", synced.showSubfolderNotes) {
                    scope.launch { syncedRepo.setShowSubfolderNotes(it) }
                }
                SwitchRow("Start in All Notes", "Open all notes instead of the folders when the app starts", settings.startInAllNotes) {
                    scope.launch { repo.setStartInAllNotes(it) }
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

            val syncAccount by app.container.sync.account.collectAsStateWithLifecycle()
            SectionHeader("Sync")
            GroupedCard {
                val syncStatus by app.container.sync.status.collectAsStateWithLifecycle()
                ActionRow(
                    "Sync",
                    syncAccount?.let { "${it.username} on ${it.serverUrl.removePrefix("https://")} · ${syncStatus.describe()}" }
                        ?: "Keep your notes in sync with your other devices – end-to-end encrypted",
                    onOpenSync,
                )
            }

            if (legacyLocked > 0) {
                SectionHeader("Encryption")
                GroupedCard {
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

            UpdatesSection(app.updates, repo, settings, reveal = showUpdates)

            SectionHeader("About")
            GroupedCard {
                ListItem(
                    headlineContent = { Text("Open Notes") },
                    supportingContent = {
                        Text("Version ${BuildConfig.VERSION_NAME} · note format v${NoteDocument.CURRENT_VERSION}")
                    },
                    colors = ListItemDefaults.colors(containerColor = Color.Transparent),
                )
                InfoRow(
                    Icons.Outlined.Lock,
                    "Encrypted on this phone",
                    "Everything is stored encrypted with AES-256",
                    LOCAL_PRIVACY,
                )
                InfoRow(
                    Icons.Outlined.CloudSync,
                    "End-to-end encrypted sync",
                    "Nobody but you can see your notes – not even the server's administrator",
                    SYNC_PRIVACY,
                )
                ListItem(
                    headlineContent = { Text("Source code") },
                    supportingContent = { Text(SOURCE_URL.removePrefix("https://")) },
                    leadingContent = { Icon(Icons.Outlined.Code, null, tint = MaterialTheme.colorScheme.primary) },
                    trailingContent = {
                        Icon(Icons.AutoMirrored.Outlined.OpenInNew, "Open", tint = MaterialTheme.colorScheme.onSurfaceVariant)
                    },
                    colors = ListItemDefaults.colors(containerColor = Color.Transparent),
                    modifier = Modifier.clickable {
                        runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(SOURCE_URL))) }
                    },
                )
            }
        }
    }
    when (val d = dialog) {
        SettingsDialog.BackupPassword -> SetPasswordDialog(
            title = "Password for this backup",
            message = "The backup is encrypted with this password; you need it to import the backup. " +
                "It can't be reset – if you forget it, the backup can't be opened.",
            confirmLabel = "Continue",
            onDismiss = { dialog = null },
        ) { password, hint ->
            dialog = null
            backupPassword = password to hint
            startEncryptedExport()
        }
        SettingsDialog.ExportChoice -> ExportChoiceDialog(
            onDismiss = { dialog = null },
            onChoose = { encrypted ->
                dialog = null
                if (encrypted) {
                    dialog = SettingsDialog.BackupPassword
                } else {
                    exportPlainLauncher.launch("open-notes-${LocalDate.now()}.zip")
                }
            },
        )
        is SettingsDialog.ImportPassword -> PasswordDialog(
            title = "Encrypted backup",
            hint = null,
            label = "Password of the backup",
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
    data object BackupPassword : SettingsDialog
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
                    description = "You choose a password for it next; only it opens the backup.",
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



/** What is encrypted on the phone (same wording as on the desktop). */
private const val LOCAL_PRIVACY =
    "Everything you keep in Open Notes – notes, folders, attachments, clipboard snippets and the search " +
        "index – is encrypted with AES-256 before it is written to this phone's storage. Nothing is ever " +
        "stored in readable form.\n\n" +
        "The key is protected by the phone's secure hardware (Android Keystore), so the app opens without a " +
        "password of its own. Only exports you make yourself – Markdown, plain backups, shared notes or photos " +
        "saved to the gallery – leave the app unencrypted."

/** What sync encrypts and what the server can see (same wording as on the desktop). */
private const val SYNC_PRIVACY =
    "With sync, everything is encrypted on your device before it is sent – notes, folders, attachments, " +
        "clipboard snippets and settings. The key exists only on your devices; the server stores data it " +
        "cannot read. Nobody but you can see your notes – not even the administrator of the server.\n\n" +
        "The server sees only what it needs to pass data on: your username, the names of your devices, how " +
        "much is stored and when something changes. It never sees the text of a note, folder names, tags or " +
        "file names.\n\n" +
        "A new device gets the key from one of your devices through a one-time pairing code, or from your " +
        "recovery passphrase, which no device and no server ever stores. If you lose all your devices and the " +
        "passphrase, nobody can read your notes any more – not even the server's administrator."

/** A row with a short [summary] that unfolds into the longer [text] (the encryption notes). */
@Composable
private fun InfoRow(icon: ImageVector, title: String, summary: String, text: String) {
    var open by rememberSaveable { mutableStateOf(false) }
    Column(Modifier.animateContentSize()) {
        ListItem(
            headlineContent = { Text(title) },
            supportingContent = { Text(summary) },
            leadingContent = { Icon(icon, null, tint = MaterialTheme.colorScheme.primary) },
            trailingContent = {
                Icon(
                    if (open) Icons.Filled.KeyboardArrowUp else Icons.Filled.KeyboardArrowDown,
                    if (open) "Less" else "More",
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
            modifier = Modifier.clickable { open = !open },
        )
        if (open) {
            Text(
                text,
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(start = 56.dp, end = 24.dp, bottom = 16.dp),
            )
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

/** The color themes of design/palette.json as round swatches; off while dynamic color is on. */
@Composable
private fun ColorThemeRow(selected: String, enabled: Boolean, onSelect: (String) -> Unit) {
    val current = colorTheme(selected)
    val dark = MaterialTheme.colorScheme.surface.luminance() < 0.5f
    Column(Modifier.padding(horizontal = 16.dp, vertical = 8.dp).alpha(if (enabled) 1f else 0.38f)) {
        Text("Color", style = MaterialTheme.typography.bodyLarge)
        Text(
            if (enabled) current.name else "Off while dynamic color is on",
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Row(Modifier.padding(top = 12.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            ColorThemes.forEach { theme ->
                val chosen = theme.id == current.id
                val scheme = if (dark) theme.dark else theme.light
                Box(
                    Modifier
                        .size(44.dp)
                        .border(2.dp, if (chosen) MaterialTheme.colorScheme.onSurface else Color.Transparent, CircleShape)
                        .padding(5.dp)
                        .clip(CircleShape)
                        .background(scheme.primary)
                        .selectable(selected = chosen, enabled = enabled, role = Role.RadioButton) { onSelect(theme.id) }
                        .semantics { contentDescription = theme.name },
                    contentAlignment = Alignment.Center,
                ) {
                    if (chosen) Icon(Icons.Filled.Check, contentDescription = null, tint = scheme.onPrimary, modifier = Modifier.size(20.dp))
                }
            }
        }
    }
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

/** Where the app's source code lives (Settings → About). */
private const val SOURCE_URL = "https://github.com/nicop111/open-notes"
