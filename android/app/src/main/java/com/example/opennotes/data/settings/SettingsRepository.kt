package com.example.opennotes.data.settings

import android.content.ComponentName
import android.content.Context
import android.content.pm.PackageManager
import androidx.datastore.preferences.core.Preferences
import com.example.opennotes.ClipShareActivity
import androidx.datastore.preferences.core.booleanPreferencesKey
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.stringPreferencesKey
import androidx.datastore.preferences.core.stringSetPreferencesKey
import androidx.datastore.preferences.preferencesDataStore
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.map

enum class ThemeMode { System, Light, Dark }

enum class NotesLayout { List, Gallery }

/**
 * Preferences of this device only. Those that follow the user to every device (sorting and
 * grouping per list, notes of subfolders, new notes with a title, sorted checklists, clip
 * lifetime) are the synced settings record, see [SyncedSettingsRepository].
 */
data class Settings(
    val themeMode: ThemeMode = ThemeMode.System,
    /** Color theme: an id from design/palette.json ("amber", "ocean", …); "" or unknown ids get the default. */
    val colorTheme: String = "",
    /** Wallpaper colors instead of the color theme; opt-in. */
    val dynamicColor: Boolean = false,
    val layout: NotesLayout = NotesLayout.List,
    /** Folders whose subfolders are shown on the folders screen. */
    val expandedFolderIds: Set<String> = emptySet(),
    /** Also save photos and scans taken in the app to the phone's gallery. */
    val saveCapturesToGallery: Boolean = false,
    /** The clipboard pinboard: its row on the folders screen and the "Clipboard" share target. */
    val clipboardEnabled: Boolean = true,
    /**
     * Sync directly with the account's devices on the same network (decision 0021). Off by
     * default: firewalls and many networks block it. Local groups always use the network.
     */
    val lanSync: Boolean = false,
    /** Ask GitHub once a day whether there is a newer release (decision 0023). */
    val updateCheck: Boolean = true,
    /** Install a found update right away instead of only showing the update icon. */
    val autoUpdate: Boolean = false,
    /** Open "All Notes" instead of the folders when the app starts (Back still leads to the folders). */
    val startInAllNotes: Boolean = false,
)

private val Context.dataStore by preferencesDataStore(name = "settings")

class SettingsRepository(private val context: Context) {
    private object Keys {
        val theme = stringPreferencesKey("theme")
        val colorTheme = stringPreferencesKey("color_theme")
        val dynamicColor = booleanPreferencesKey("dynamic_color")
        val layout = stringPreferencesKey("layout")
        val expandedFolders = stringSetPreferencesKey("expanded_folders")
        val saveCapturesToGallery = booleanPreferencesKey("save_captures_to_gallery")
        val clipboardEnabled = booleanPreferencesKey("clipboard_enabled")
        val lanSync = booleanPreferencesKey("lan_sync")
        val startInAllNotes = booleanPreferencesKey("start_in_all_notes")
        val updateCheck = booleanPreferencesKey("update_check")
        val autoUpdate = booleanPreferencesKey("auto_update")
    }

    val settings: Flow<Settings> = context.dataStore.data.map { it.toSettings() }

    private fun Preferences.toSettings(): Settings {
        val defaults = Settings()
        return Settings(
            themeMode = enumOr(this[Keys.theme], defaults.themeMode),
            colorTheme = this[Keys.colorTheme] ?: defaults.colorTheme,
            dynamicColor = this[Keys.dynamicColor] ?: defaults.dynamicColor,
            layout = enumOr(this[Keys.layout], defaults.layout),
            expandedFolderIds = this[Keys.expandedFolders] ?: defaults.expandedFolderIds,
            saveCapturesToGallery = this[Keys.saveCapturesToGallery] ?: defaults.saveCapturesToGallery,
            clipboardEnabled = this[Keys.clipboardEnabled] ?: defaults.clipboardEnabled,
            lanSync = this[Keys.lanSync] ?: defaults.lanSync,
            startInAllNotes = this[Keys.startInAllNotes] ?: defaults.startInAllNotes,
            updateCheck = this[Keys.updateCheck] ?: defaults.updateCheck,
            autoUpdate = this[Keys.autoUpdate] ?: defaults.autoUpdate,
        )
    }

    suspend fun setThemeMode(value: ThemeMode) = context.dataStore.edit { it[Keys.theme] = value.name }
    suspend fun setColorTheme(id: String) = context.dataStore.edit { it[Keys.colorTheme] = id }
    suspend fun setDynamicColor(value: Boolean) = context.dataStore.edit { it[Keys.dynamicColor] = value }
    suspend fun setLayout(value: NotesLayout) = context.dataStore.edit { it[Keys.layout] = value.name }
    suspend fun setStartInAllNotes(value: Boolean) = context.dataStore.edit { it[Keys.startInAllNotes] = value }
    suspend fun setUpdateCheck(value: Boolean) = context.dataStore.edit { it[Keys.updateCheck] = value }
    suspend fun setAutoUpdate(value: Boolean) = context.dataStore.edit { it[Keys.autoUpdate] = value }
    suspend fun setLanSync(value: Boolean) = context.dataStore.edit { it[Keys.lanSync] = value }
    suspend fun setSaveCapturesToGallery(value: Boolean) = context.dataStore.edit { it[Keys.saveCapturesToGallery] = value }

    /** Also hides the share target, so "Clipboard" leaves the share sheet while it is off. */
    suspend fun setClipboardEnabled(value: Boolean) {
        context.dataStore.edit { it[Keys.clipboardEnabled] = value }
        context.packageManager.setComponentEnabledSetting(
            ComponentName(context, ClipShareActivity::class.java),
            if (value) PackageManager.COMPONENT_ENABLED_STATE_DEFAULT else PackageManager.COMPONENT_ENABLED_STATE_DISABLED,
            PackageManager.DONT_KILL_APP,
        )
    }

    suspend fun setFolderExpanded(folderId: String, expanded: Boolean) = context.dataStore.edit {
        val current = it[Keys.expandedFolders].orEmpty()
        it[Keys.expandedFolders] = if (expanded) current + folderId else current - folderId
    }
}

private inline fun <reified E : Enum<E>> enumOr(name: String?, default: E): E =
    name?.let { n -> enumValues<E>().firstOrNull { it.name == n } } ?: default
