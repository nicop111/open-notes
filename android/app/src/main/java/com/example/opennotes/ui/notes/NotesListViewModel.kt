package com.example.opennotes.ui.notes

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.example.opennotes.OpenNotesApp
import com.example.opennotes.core.model.titleGroup
import com.example.opennotes.data.db.NoteSummary
import com.example.opennotes.data.repo.NoteFilter
import com.example.opennotes.data.settings.NotesLayout
import com.example.opennotes.data.settings.Settings
import com.example.opennotes.ffi.ListSort
import com.example.opennotes.ffi.ListView
import com.example.opennotes.ui.common.DEFAULT_FOLDER_NAME
import com.example.opennotes.ui.common.dateSection
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch

data class NoteSection(val title: String, val notes: List<NoteSummary>)

data class NotesListUiState(
    val title: String = "",
    val sections: List<NoteSection> = emptyList(),
    val count: Int = 0,
    val settings: Settings = Settings(),
    /** Sort and group of this list (synced, per list). */
    val view: ListView = ListView(ListSort.EDITED, true),
    val loaded: Boolean = false,
    /** Folder names and parents, to label notes with the folder path they live in. */
    val folderNames: Map<String, String> = emptyMap(),
    val folderParents: Map<String, String?> = emptyMap(),
)

class NotesListViewModel(private val app: OpenNotesApp, val filter: NoteFilter) : ViewModel() {
    private val repo = app.container.notes
    private val settingsRepo = app.container.settings
    private val synced = app.container.syncedSettings

    /** The folder this list shows, if it is a real one (it can be renamed from the title). */
    val folderId: String? = (filter as? NoteFilter.InFolder)?.folderId

    // A folder's name follows renames; the other titles are fixed.
    private val title: Flow<String> = if (folderId != null) {
        repo.observeFolders().map { folders -> folders.firstOrNull { it.id == folderId }?.name.orEmpty() }
            .distinctUntilChanged()
    } else {
        flow {
            emit(
                when (filter) {
                    NoteFilter.All -> "All Notes"
                    NoteFilter.Trash -> "Recently Deleted"
                    is NoteFilter.WithTag -> "#${filter.tag}"
                    is NoteFilter.InFolder -> DEFAULT_FOLDER_NAME
                    is NoteFilter.Smart -> repo.getSmartFolder(filter.smartFolderId)?.name ?: "Smart Folder"
                },
            )
        }
    }

    @OptIn(ExperimentalCoroutinesApi::class)
    val state: StateFlow<NotesListUiState> = combine(
        synced.settings.map { it.showSubfolderNotes }.distinctUntilChanged()
            .flatMapLatest { repo.observeNotes(filter, includeSubfolders = it) },
        settingsRepo.settings,
        synced.settings.map { it.view(filter.listKey) }.distinctUntilChanged(),
        title,
        repo.observeFolders(),
    ) { notes, settings, view, title, folders ->
        NotesListUiState(
            title = title,
            sections = sections(notes, view),
            count = notes.size,
            settings = settings,
            view = view,
            loaded = true,
            folderNames = folders.associate { it.id to it.name },
            folderParents = folders.associate { it.id to it.parentId },
        )
    }.stateIn(viewModelScope, SharingStarted.WhileSubscribed(5_000), NotesListUiState())

    private fun sections(notes: List<NoteSummary>, view: ListView): List<NoteSection> {
        val sorted = when (view.sort) {
            ListSort.EDITED -> notes.sortedByDescending { it.updatedAt }
            ListSort.CREATED -> notes.sortedByDescending { it.createdAt }
            ListSort.TITLE -> notes.sortedBy { it.title.ifBlank { "￿" }.lowercase() }
        }
        if (filter == NoteFilter.Trash) return listOf(NoteSection("", sorted.sortedByDescending { it.trashedAt }))
        val pinned = sorted.filter { it.pinned }
        val others = sorted.filterNot { it.pinned }
        val result = mutableListOf<NoteSection>()
        if (pinned.isNotEmpty()) result += NoteSection("Pinned", pinned)
        if (view.group) {
            // Grouped by whatever the list is sorted by.
            others.groupBy {
                when (view.sort) {
                    ListSort.EDITED -> dateSection(it.updatedAt)
                    ListSort.CREATED -> dateSection(it.createdAt)
                    ListSort.TITLE -> titleGroup(it.title)
                }
            }.forEach { (title, group) -> result += NoteSection(title, group) }
        } else if (others.isNotEmpty()) {
            result += NoteSection(if (pinned.isNotEmpty()) "Notes" else "", others)
        }
        return result
    }

    /** Sort and group are saved for this list only. */
    fun setSort(sort: ListSort) = viewModelScope.launch { synced.setView(filter.listKey, sort = sort) }
    fun setGroup(value: Boolean) = viewModelScope.launch { synced.setView(filter.listKey, group = value) }
    fun setLayout(layout: NotesLayout) = viewModelScope.launch { settingsRepo.setLayout(layout) }

    fun renameFolder(name: String) = viewModelScope.launch { folderId?.let { repo.renameFolder(it, name) } }
    fun togglePin(note: NoteSummary) = viewModelScope.launch { repo.setPinned(note.id, !note.pinned) }
    fun trash(id: String) = viewModelScope.launch { repo.trash(id) }
    fun restore(id: String) = viewModelScope.launch { repo.restore(id) }
    fun deleteForever(id: String) = viewModelScope.launch { repo.deletePermanently(id) }
    fun emptyTrash() = viewModelScope.launch { repo.emptyTrash() }
    fun move(id: String, folderId: String?) = viewModelScope.launch { repo.moveToFolder(id, folderId) }
    fun duplicate(id: String) = viewModelScope.launch { repo.duplicate(id) }

    /** Bulk actions of the selection mode. */
    fun setPinned(ids: Collection<String>, pinned: Boolean) = viewModelScope.launch { ids.forEach { repo.setPinned(it, pinned) } }
    fun trashAll(ids: Collection<String>) = viewModelScope.launch { ids.forEach { repo.trash(it) } }
    fun restoreAll(ids: Collection<String>) = viewModelScope.launch { ids.forEach { repo.restore(it) } }
    fun deleteForeverAll(ids: Collection<String>) = viewModelScope.launch { ids.forEach { repo.deletePermanently(it) } }
    fun moveAll(ids: Collection<String>, folderId: String?) = viewModelScope.launch { ids.forEach { repo.moveToFolder(it, folderId) } }

    /** Folder that new notes created from this list go into. */
    val newNoteFolderId: String? get() = (filter as? NoteFilter.InFolder)?.folderId
}
