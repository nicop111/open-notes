package com.example.opennotes.ui

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.platform.LocalContext
import androidx.navigation.NavController
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.rememberNavController
import androidx.navigation.toRoute
import com.example.opennotes.OpenNotesApp
import com.example.opennotes.core.model.BlockStyle
import com.example.opennotes.core.model.NoteDocument
import com.example.opennotes.core.model.TextBlock
import com.example.opennotes.data.repo.NoteFilter
import com.example.opennotes.ui.editor.NoteEditorScreen
import com.example.opennotes.ui.folders.FoldersScreen
import com.example.opennotes.ui.notes.NotesListScreen
import com.example.opennotes.ui.search.SearchScreen
import com.example.opennotes.ui.settings.SettingsScreen
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.emptyFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.serialization.Serializable

@Serializable
object FoldersRoute

/** [kind] is one of "all", "folder", "tag", "trash". */
@Serializable
data class NotesRoute(val kind: String, val folderId: String? = null, val tag: String? = null) {
    fun toFilter(): NoteFilter = when (kind) {
        "all" -> NoteFilter.All
        "tag" -> NoteFilter.WithTag(tag.orEmpty())
        "trash" -> NoteFilter.Trash
        else -> NoteFilter.InFolder(folderId)
    }

    companion object {
        fun of(filter: NoteFilter) = when (filter) {
            NoteFilter.All -> NotesRoute("all")
            NoteFilter.Trash -> NotesRoute("trash")
            is NoteFilter.WithTag -> NotesRoute("tag", tag = filter.tag)
            is NoteFilter.InFolder -> NotesRoute("folder", folderId = filter.folderId)
        }
    }
}

@Serializable
data class EditorRoute(val noteId: String, val isNew: Boolean = false)

@Serializable
object SearchRoute

@Serializable
object SettingsRoute

@Composable
fun AppNavigation(openNoteRequests: Flow<String> = emptyFlow()) {
    val nav = rememberNavController()
    val app = LocalContext.current.applicationContext as OpenNotesApp
    val scope = rememberCoroutineScope()

    LaunchedEffect(openNoteRequests) {
        openNoteRequests.collect { id -> nav.navigate(EditorRoute(id, isNew = true)) }
    }

    fun newNote(folderId: String?) {
        scope.launch {
            val settings = app.container.settings.settings.first()
            val doc = if (settings.startWithTitle) NoteDocument.new()
            else NoteDocument(blocks = listOf(TextBlock(style = BlockStyle.Body)))
            val id = app.container.notes.createNote(folderId, doc)
            nav.navigate(EditorRoute(id, isNew = true))
        }
    }

    Surface(color = MaterialTheme.colorScheme.surface) {
        NavHost(navController = nav, startDestination = FoldersRoute) {
            composable<FoldersRoute> {
                FoldersScreen(
                    onOpenFilter = { nav.navigate(NotesRoute.of(it)) },
                    onSearch = { nav.navigate(SearchRoute) },
                    onSettings = { nav.navigate(SettingsRoute) },
                    onNewNote = { newNote(null) },
                )
            }
            composable<NotesRoute> { entry ->
                val route = entry.toRoute<NotesRoute>()
                NotesListScreen(
                    filter = route.toFilter(),
                    onBack = { nav.popBackStack() },
                    onOpenNote = { nav.navigate(EditorRoute(it)) },
                    onNewNote = ::newNote,
                    onSearch = { nav.navigate(SearchRoute) },
                )
            }
            composable<EditorRoute> { entry ->
                val route = entry.toRoute<EditorRoute>()
                NoteEditorScreen(
                    noteId = route.noteId,
                    focusOnOpen = route.isNew,
                    onBack = { nav.popBackStackSafely() },
                    onOpenNote = { nav.navigate(EditorRoute(it)) },
                )
            }
            composable<SearchRoute> {
                SearchScreen(onBack = { nav.popBackStack() }, onOpenNote = { nav.navigate(EditorRoute(it)) })
            }
            composable<SettingsRoute> {
                SettingsScreen(onBack = { nav.popBackStack() })
            }
        }
    }
}

private fun NavController.popBackStackSafely() {
    if (previousBackStackEntry != null) popBackStack()
}
