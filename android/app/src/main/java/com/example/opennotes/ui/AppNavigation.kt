package com.example.opennotes.ui

import androidx.activity.compose.LocalActivity
import androidx.compose.animation.EnterTransition
import androidx.compose.animation.ExitTransition
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.runtime.withFrameNanos
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.width
import androidx.compose.material3.Text
import androidx.compose.material3.VerticalDivider
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModelStore
import androidx.lifecycle.ViewModelStoreOwner
import androidx.lifecycle.viewmodel.compose.LocalViewModelStoreOwner
import androidx.navigation.NavDestination.Companion.hasRoute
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

/** [kind] is one of "all", "folder", "tag", "trash", "smart" (with [folderId] = smart folder id). */
@Serializable
data class NotesRoute(val kind: String, val folderId: String? = null, val tag: String? = null) {
    fun toFilter(): NoteFilter = when (kind) {
        "all" -> NoteFilter.All
        "tag" -> NoteFilter.WithTag(tag.orEmpty())
        "trash" -> NoteFilter.Trash
        "smart" -> NoteFilter.Smart(folderId.orEmpty())
        else -> NoteFilter.InFolder(folderId)
    }

    companion object {
        fun of(filter: NoteFilter) = when (filter) {
            NoteFilter.All -> NotesRoute("all")
            NoteFilter.Trash -> NotesRoute("trash")
            is NoteFilter.WithTag -> NotesRoute("tag", tag = filter.tag)
            is NoteFilter.InFolder -> NotesRoute("folder", folderId = filter.folderId)
            is NoteFilter.Smart -> NotesRoute("smart", folderId = filter.smartFolderId)
        }
    }
}

@Serializable
data class EditorRoute(val noteId: String, val isNew: Boolean = false)

@Serializable
object SearchRoute

/** [updates]: scrolled to the update section (the update icon in the top bars). */
@Serializable
data class SettingsRoute(val updates: Boolean = false)

@Serializable
object SyncRoute

@Serializable
object ClipboardRoute

/** Width from which the note list and the open note are shown side by side (tablets, unfolded foldables). */
private val TwoPaneMinWidth = 840.dp

private data class OpenNote(val id: String, val isNew: Boolean)

@Composable
fun AppNavigation(openNoteRequests: Flow<String> = emptyFlow()) {
    val nav = rememberNavController()
    val app = LocalContext.current.applicationContext as OpenNotesApp
    val scope = rememberCoroutineScope()

    BoxWithConstraints(Modifier.fillMaxSize()) {
        val twoPane = maxWidth >= TwoPaneMinWidth
        val listPaneWidth = maxWidth * 0.38f
        var selectedId by rememberSaveable { mutableStateOf<String?>(null) }
        var selectedIsNew by rememberSaveable { mutableStateOf(false) }
        val selected = selectedId?.let { OpenNote(it, selectedIsNew) }

        fun openNote(id: String, isNew: Boolean = false) {
            if (twoPane) {
                selectedId = id
                selectedIsNew = isNew
            } else {
                nav.navigate(EditorRoute(id, isNew))
            }
        }

        // The update icon next to the sync icon opens Settings at the update section.
        LaunchedEffect(Unit) {
            app.updates.openRequests.collect { nav.navigate(SettingsRoute(updates = true)) { launchSingleTop = true } }
        }

        // Moving between layouts (e.g. unfolding) keeps the open note visible.
        LaunchedEffect(twoPane) {
            val current = nav.currentBackStackEntry
            if (twoPane && current?.destination?.hasRoute<EditorRoute>() == true) {
                val route = current.toRoute<EditorRoute>()
                nav.popBackStack()
                selectedId = route.noteId
                selectedIsNew = false
            } else if (!twoPane && selectedId != null) {
                nav.navigate(EditorRoute(selectedId!!))
                selectedId = null
            }
        }

        // "Start in All Notes": once per app start (not after rotation), on top of the folders so
        // Back leads there, without the usual fade. A note opened by an intent meanwhile wins.
        var startHandled by rememberSaveable { mutableStateOf(false) }
        var instantEntryId by remember { mutableStateOf<String?>(null) }
        LaunchedEffect(Unit) {
            if (startHandled) return@LaunchedEffect
            startHandled = true
            if (!app.settings.settings.first().startInAllNotes) return@LaunchedEffect
            if (nav.currentBackStackEntry?.destination?.hasRoute<FoldersRoute>() != true) return@LaunchedEffect
            nav.navigate(NotesRoute.of(NoteFilter.All))
            instantEntryId = nav.currentBackStackEntry?.id
            // The transition is set up in the next frames; later moves to this list fade again.
            repeat(2) { withFrameNanos { } }
            instantEntryId = null
        }

        LaunchedEffect(openNoteRequests) {
            openNoteRequests.collect { id -> openNote(id, isNew = true) }
        }

        fun newNote(folderId: String?) {
            scope.launch {
                val doc = if (app.container.syncedSettings.current().startWithTitle) NoteDocument.new()
                else NoteDocument(blocks = listOf(TextBlock(style = BlockStyle.Body)))
                openNote(app.container.notes.createNote(folderId, doc), isNew = true)
            }
        }

        Surface(color = MaterialTheme.colorScheme.surface) {
            Row(Modifier.fillMaxSize()) {
                Box(if (twoPane) Modifier.width(listPaneWidth) else Modifier.weight(1f)) {
                    NavHost(
                        navController = nav,
                        startDestination = FoldersRoute,
                        // Navigation's default fade, except for the jump to All Notes at start.
                        enterTransition = {
                            if (targetState.id == instantEntryId) EnterTransition.None else fadeIn(tween(700))
                        },
                        exitTransition = {
                            if (targetState.id == instantEntryId) ExitTransition.None else fadeOut(tween(700))
                        },
                    ) {
                        composable<FoldersRoute> {
                            FoldersScreen(
                                onOpenFilter = { nav.navigate(NotesRoute.of(it)) },
                                onSearch = { nav.navigate(SearchRoute) },
                                onSettings = { nav.navigate(SettingsRoute()) },
                                onNewNote = { newNote(null) },
                                onOpenClipboard = { nav.navigate(ClipboardRoute) },
                                onOpenSync = { nav.navigate(SyncRoute) },
                            )
                        }
                        composable<ClipboardRoute> {
                            com.example.opennotes.ui.clipboard.ClipboardScreen(onBack = { nav.popBackStack() })
                        }
                        composable<NotesRoute> { entry ->
                            val route = entry.toRoute<NotesRoute>()
                            NotesListScreen(
                                filter = route.toFilter(),
                                onBack = { nav.popBackStack() },
                                onOpenNote = { openNote(it) },
                                onNewNote = ::newNote,
                                onSearch = { nav.navigate(SearchRoute) },
                                onOpenSync = { nav.navigate(SyncRoute) },
                                selectedNoteId = if (twoPane) selectedId else null,
                            )
                        }
                        composable<EditorRoute> { entry ->
                            val route = entry.toRoute<EditorRoute>()
                            NoteEditorScreen(
                                noteId = route.noteId,
                                focusOnOpen = route.isNew,
                                onBack = { nav.popBackStackSafely() },
                                onOpenNote = { openNote(it) },
                            )
                        }
                        composable<SearchRoute> {
                            SearchScreen(onBack = { nav.popBackStack() }, onOpenNote = { openNote(it) })
                        }
                        composable<SettingsRoute> { entry ->
                            SettingsScreen(
                                onBack = { nav.popBackStack() },
                                onOpenSync = { nav.navigate(SyncRoute) },
                                showUpdates = entry.toRoute<SettingsRoute>().updates,
                            )
                        }
                        composable<SyncRoute> {
                            com.example.opennotes.ui.sync.SyncScreen(onBack = { nav.popBackStack() })
                        }
                    }
                }
                if (twoPane) {
                    VerticalDivider(color = MaterialTheme.colorScheme.outlineVariant)
                    Box(Modifier.weight(1f)) {
                        if (selected == null) {
                            Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                                Text(
                                    "No note selected",
                                    style = MaterialTheme.typography.titleMedium,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                        } else {
                            key(selected.id) {
                                NoteScopedViewModels(selected.id) {
                                    NoteEditorScreen(
                                        noteId = selected.id,
                                        focusOnOpen = selected.isNew,
                                        onBack = { selectedId = null },
                                        onOpenNote = { openNote(it) },
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/** Gives the detail pane its own ViewModel scope, cleared when another note is opened. */
@Composable
private fun NoteScopedViewModels(key: String, content: @Composable () -> Unit) {
    val activity = LocalActivity.current
    val owner = remember(key) {
        object : ViewModelStoreOwner {
            override val viewModelStore = ViewModelStore()
        }
    }
    DisposableEffect(owner) {
        onDispose { if (activity?.isChangingConfigurations != true) owner.viewModelStore.clear() }
    }
    CompositionLocalProvider(LocalViewModelStoreOwner provides owner, content = content)
}

private fun NavController.popBackStackSafely() {
    if (previousBackStackEntry != null) popBackStack()
}
