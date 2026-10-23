package com.example.opennotes.data.settings

import com.example.opennotes.data.db.AppDatabase
import com.example.opennotes.data.repo.toEntity
import com.example.opennotes.data.repo.toFfi
import com.example.opennotes.ffi.ListSort
import com.example.opennotes.ffi.ListView
import com.example.opennotes.ffi.Settings
import com.example.opennotes.ffi.emptySettings
import com.example.opennotes.ffi.settingsCleanLinks
import com.example.opennotes.ffi.settingsClipLifetimeMinutes
import com.example.opennotes.ffi.settingsShowSubfolderNotes
import com.example.opennotes.ffi.settingsSortCheckedItems
import com.example.opennotes.ffi.settingsStartWithTitle
import com.example.opennotes.ffi.settingsView
import androidx.room.withTransaction
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map

/**
 * Settings that follow the user to every device: the synced settings record (spec/FORMAT.md
 * "Settings", decision 0010). [raw] holds only what the user changed; the properties apply the
 * defaults (from the core).
 */
data class SyncedSettings(val raw: Settings = emptySettings()) {
    val clipLifetimeMinutes: Int get() = settingsClipLifetimeMinutes(raw)
    val showSubfolderNotes: Boolean get() = settingsShowSubfolderNotes(raw)
    val startWithTitle: Boolean get() = settingsStartWithTitle(raw)
    val sortCheckedItems: Boolean get() = settingsSortCheckedItems(raw)
    val cleanLinks: Boolean get() = settingsCleanLinks(raw)

    /** Sort and group of the list with [key] (see `NoteFilter.listKey`). */
    fun view(key: String): ListView = settingsView(raw, key)
}

class SyncedSettingsRepository(private val db: AppDatabase) {
    private val dao = db.clipDao()

    val settings: Flow<SyncedSettings> = dao.observeSettings()
        .map { SyncedSettings(it?.toFfi() ?: emptySettings()) }
        .distinctUntilChanged()

    suspend fun current(): SyncedSettings = SyncedSettings(dao.settings()?.toFfi() ?: emptySettings())

    /** One local edit of the record; only fields [change] sets are written. */
    suspend fun update(change: (Settings) -> Settings) = db.withTransaction {
        val row = dao.settings()
        val before = row?.toFfi() ?: emptySettings()
        val changed = change(before)
        if (changed == before) return@withTransaction
        val now = System.currentTimeMillis()
        val next = changed.copy(
            createdAt = before.createdAt.takeIf { it != 0L } ?: now,
            updatedAt = now,
            revision = before.revision + 1,
        )
        dao.upsertSettings(next.toEntity(syncedRevision = row?.syncedRevision ?: 0))
    }

    suspend fun setClipLifetime(minutes: Int) = update { it.copy(clipLifetimeMinutes = minutes) }
    suspend fun setShowSubfolderNotes(value: Boolean) = update { it.copy(showSubfolderNotes = value) }
    suspend fun setStartWithTitle(value: Boolean) = update { it.copy(startWithTitle = value) }
    suspend fun setSortCheckedItems(value: Boolean) = update { it.copy(sortCheckedItems = value) }
    suspend fun setCleanLinks(value: Boolean) = update { it.copy(cleanLinks = value) }

    suspend fun setView(key: String, sort: ListSort? = null, group: Boolean? = null) = update {
        val current = settingsView(it, key)
        val view = ListView(sort ?: current.sort, group ?: current.group)
        it.copy(views = it.views + (key to view))
    }
}
