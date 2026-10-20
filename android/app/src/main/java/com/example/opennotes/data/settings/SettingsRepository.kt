package com.example.opennotes.data.settings

import android.content.Context
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.booleanPreferencesKey
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.stringPreferencesKey
import androidx.datastore.preferences.core.stringSetPreferencesKey
import androidx.datastore.preferences.preferencesDataStore
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.map

enum class ThemeMode { System, Light, Dark }

enum class NoteSort { DateEdited, DateCreated, Title }

enum class NotesLayout { List, Gallery }

data class Settings(
    val themeMode: ThemeMode = ThemeMode.System,
    /** Wallpaper colors instead of the shared palette (design/palette.json); opt-in. */
    val dynamicColor: Boolean = false,
    val sort: NoteSort = NoteSort.DateEdited,
    /** Group the note list by the sort field: date sections, or first letters for titles. */
    val group: Boolean = true,
    /** A folder also lists the notes of its subfolders (and counts them). */
    val showSubfolderNotes: Boolean = true,
    val layout: NotesLayout = NotesLayout.List,
    /** Whether new notes start with a Title line, like Apple Notes' default. */
    val startWithTitle: Boolean = true,
    /** Move checked checklist items to the bottom of their list. */
    val sortCheckedItems: Boolean = false,
    /** Folders whose subfolders are shown on the folders screen. */
    val expandedFolderIds: Set<String> = emptySet(),
    /** Also save photos and scans taken in the app to the phone's gallery. */
    val saveCapturesToGallery: Boolean = false,
)

private val Context.dataStore by preferencesDataStore(name = "settings")

class SettingsRepository(private val context: Context) {
    private object Keys {
        val theme = stringPreferencesKey("theme")
        val dynamicColor = booleanPreferencesKey("dynamic_color")
        val sort = stringPreferencesKey("sort")
        val group = booleanPreferencesKey("group_by_date") // name from when it only grouped by date
        val showSubfolderNotes = booleanPreferencesKey("show_subfolder_notes")
        val layout = stringPreferencesKey("layout")
        val startWithTitle = booleanPreferencesKey("start_with_title")
        val sortCheckedItems = booleanPreferencesKey("sort_checked_items")
        val expandedFolders = stringSetPreferencesKey("expanded_folders")
        val saveCapturesToGallery = booleanPreferencesKey("save_captures_to_gallery")
    }

    val settings: Flow<Settings> = context.dataStore.data.map { it.toSettings() }

    private fun Preferences.toSettings(): Settings {
        val defaults = Settings()
        return Settings(
            themeMode = enumOr(this[Keys.theme], defaults.themeMode),
            dynamicColor = this[Keys.dynamicColor] ?: defaults.dynamicColor,
            sort = enumOr(this[Keys.sort], defaults.sort),
            group = this[Keys.group] ?: defaults.group,
            showSubfolderNotes = this[Keys.showSubfolderNotes] ?: defaults.showSubfolderNotes,
            layout = enumOr(this[Keys.layout], defaults.layout),
            startWithTitle = this[Keys.startWithTitle] ?: defaults.startWithTitle,
            sortCheckedItems = this[Keys.sortCheckedItems] ?: defaults.sortCheckedItems,
            expandedFolderIds = this[Keys.expandedFolders] ?: defaults.expandedFolderIds,
            saveCapturesToGallery = this[Keys.saveCapturesToGallery] ?: defaults.saveCapturesToGallery,
        )
    }

    suspend fun setThemeMode(value: ThemeMode) = context.dataStore.edit { it[Keys.theme] = value.name }
    suspend fun setDynamicColor(value: Boolean) = context.dataStore.edit { it[Keys.dynamicColor] = value }
    suspend fun setSort(value: NoteSort) = context.dataStore.edit { it[Keys.sort] = value.name }
    suspend fun setGroup(value: Boolean) = context.dataStore.edit { it[Keys.group] = value }
    suspend fun setShowSubfolderNotes(value: Boolean) = context.dataStore.edit { it[Keys.showSubfolderNotes] = value }
    suspend fun setLayout(value: NotesLayout) = context.dataStore.edit { it[Keys.layout] = value.name }
    suspend fun setStartWithTitle(value: Boolean) = context.dataStore.edit { it[Keys.startWithTitle] = value }
    suspend fun setSortCheckedItems(value: Boolean) = context.dataStore.edit { it[Keys.sortCheckedItems] = value }
    suspend fun setSaveCapturesToGallery(value: Boolean) = context.dataStore.edit { it[Keys.saveCapturesToGallery] = value }
    suspend fun setFolderExpanded(folderId: String, expanded: Boolean) = context.dataStore.edit {
        val current = it[Keys.expandedFolders].orEmpty()
        it[Keys.expandedFolders] = if (expanded) current + folderId else current - folderId
    }
}

private inline fun <reified E : Enum<E>> enumOr(name: String?, default: E): E =
    name?.let { n -> enumValues<E>().firstOrNull { it.name == n } } ?: default
