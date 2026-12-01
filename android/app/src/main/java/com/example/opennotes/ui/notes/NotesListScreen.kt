package com.example.opennotes.ui.notes

import kotlin.math.sign
import kotlin.math.ln
import kotlin.math.exp
import kotlin.math.abs
import androidx.compose.ui.platform.LocalView
import android.view.HapticFeedbackConstants
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animate
import androidx.compose.animation.core.spring
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.clickable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.IntOffset
import kotlin.math.roundToInt
import androidx.compose.material.icons.outlined.SelectAll
import androidx.compose.material.icons.outlined.Circle
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.foundation.BorderStroke
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.outlined.ContentCopy
import androidx.compose.material.icons.outlined.Delete
import androidx.compose.material.icons.outlined.DeleteForever
import androidx.compose.material.icons.automirrored.outlined.DriveFileMove
import androidx.compose.material.icons.outlined.EditNote
import androidx.compose.material.icons.outlined.Folder
import androidx.compose.material.icons.outlined.GridView
import androidx.compose.material.icons.outlined.Lock
import androidx.compose.material.icons.automirrored.outlined.Sort
import androidx.compose.material.icons.outlined.PushPin
import androidx.compose.material.icons.outlined.Restore
import androidx.compose.material.icons.outlined.Search
import androidx.compose.material.icons.outlined.ViewAgenda
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FloatingActionButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LargeTopAppBar
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import coil3.compose.AsyncImage
import com.example.opennotes.OpenNotesApp
import com.example.opennotes.data.db.NoteSummary
import com.example.opennotes.data.repo.NoteFilter
import com.example.opennotes.data.repo.NotesRepository
import com.example.opennotes.ffi.ListSort
import com.example.opennotes.data.settings.NotesLayout
import com.example.opennotes.ui.common.AttachmentImage
import com.example.opennotes.ui.common.ConfirmDialog
import com.example.opennotes.ui.common.TextInputDialog
import com.example.opennotes.core.model.folderPath
import com.example.opennotes.ui.common.DEFAULT_FOLDER_NAME
import com.example.opennotes.ui.common.FolderPickerSheet
import com.example.opennotes.ui.common.formatListDate
import com.example.opennotes.ui.folders.SectionHeader
import kotlinx.coroutines.launch

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun NotesListScreen(
    filter: NoteFilter,
    onBack: () -> Unit,
    onOpenNote: (String) -> Unit,
    onNewNote: (folderId: String?) -> Unit,
    onSearch: () -> Unit,
    onOpenSync: () -> Unit,
    selectedNoteId: String? = null,
) {
    val app = LocalContext.current.applicationContext as OpenNotesApp
    val vm: NotesListViewModel = viewModel(key = "notes-$filter") { NotesListViewModel(app, filter) }
    val state by vm.state.collectAsStateWithLifecycle()
    val isTrash = filter == NoteFilter.Trash
    val scrollBehavior = TopAppBarDefaults.exitUntilCollapsedScrollBehavior()
    val snackbar = remember { SnackbarHostState() }
    val scope = rememberCoroutineScope()
    var menuOpen by remember { mutableStateOf(false) }
    var movingNote by remember { mutableStateOf<NoteSummary?>(null) }
    var trashedNote by remember { mutableStateOf<NoteSummary?>(null) }
    var confirmEmpty by remember { mutableStateOf(false) }
    var renaming by remember { mutableStateOf(false) }
    /** Ids of the notes marked in selection mode (started by a long press). */
    var selected by remember(filter) { mutableStateOf(emptySet<String>()) }
    var movingSelection by remember { mutableStateOf(false) }
    var confirmDeleteSelection by remember { mutableStateOf(false) }
    val selecting = selected.isNotEmpty()
    BackHandler(enabled = selecting) { selected = emptySet() }
    // Notes that disappear from the list (deleted, moved elsewhere) leave the selection.
    LaunchedEffect(state.sections) {
        val visible = state.sections.flatMap { s -> s.notes.map { it.id } }.toSet()
        if (!visible.containsAll(selected)) selected = selected intersect visible
    }

    fun trashWithUndo(note: NoteSummary) {
        vm.trash(note.id)
        scope.launch {
            val result = snackbar.showSnackbar("Note deleted", "Undo", duration = SnackbarDuration.Short)
            if (result == SnackbarResult.ActionPerformed) vm.restore(note.id)
        }
    }

    val shownFolderId = (filter as? NoteFilter.InFolder)?.folderId
    fun pathLabel(folderId: String, below: String? = null) =
        folderPath(folderId, state.folderParents, below).mapNotNull { state.folderNames[it] }.joinToString(" / ")
    val actions = NoteActions(
        folderLabel = { note ->
            val folderId = note.folderId
            when {
                // Views that mix folders (All Notes, smart folders, tags): the full path, e.g. "A / B / C".
                filter == NoteFilter.All || filter is NoteFilter.Smart || filter is NoteFilter.WithTag ->
                    if (folderId == null) DEFAULT_FOLDER_NAME else pathLabel(folderId)
                // Inside a folder: the path below it for notes in subfolders, e.g. "B / C" in A.
                shownFolderId != null && folderId != null && folderId != shownFolderId -> pathLabel(folderId, below = shownFolderId)
                else -> null
            }?.ifEmpty { null }
        },
        selectedId = selectedNoteId,
        open = { note -> if (isTrash) trashedNote = note else onOpenNote(note.id) },
        togglePin = vm::togglePin,
        trash = ::trashWithUndo,
        move = { movingNote = it },
        duplicate = { vm.duplicate(it.id) },
        selected = selected,
        toggleSelected = { note -> selected = if (note.id in selected) selected - note.id else selected + note.id },
    )
    val selectedNotes = state.sections.flatMap { it.notes }.filter { it.id in selected }

    Scaffold(
        modifier = Modifier.nestedScroll(scrollBehavior.nestedScrollConnection),
        snackbarHost = { SnackbarHost(snackbar) },
        topBar = {
            if (selecting) {
                SelectionTopBar(
                    count = selected.size,
                    isTrash = isTrash,
                    allPinned = selectedNotes.isNotEmpty() && selectedNotes.all { it.pinned },
                    onClose = { selected = emptySet() },
                    onSelectAll = { selected = state.sections.flatMap { s -> s.notes.map { it.id } }.toSet() },
                    onPin = { pin -> vm.setPinned(selected, pin); selected = emptySet() },
                    onMove = { movingSelection = true },
                    onDelete = {
                        if (isTrash) {
                            confirmDeleteSelection = true
                        } else {
                            val ids = selected
                            vm.trashAll(ids)
                            selected = emptySet()
                            scope.launch {
                                val result = snackbar.showSnackbar(
                                    if (ids.size == 1) "Note deleted" else "${ids.size} notes deleted",
                                    "Undo",
                                    duration = SnackbarDuration.Short,
                                )
                                if (result == SnackbarResult.ActionPerformed) vm.restoreAll(ids)
                            }
                        }
                    },
                    onRestore = { vm.restoreAll(selected); selected = emptySet() },
                )
                return@Scaffold
            }
            Column {
                LargeTopAppBar(
                    title = {
                        Column {
                            Text(
                                state.title,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = if (vm.folderId != null) {
                                    Modifier.clickable(onClickLabel = "Rename folder") { renaming = true }
                                } else {
                                    Modifier
                                },
                            )
                        }
                    },
                    navigationIcon = { IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") } },
                    actions = {
                        com.example.opennotes.ui.update.UpdateIndicator()
                        com.example.opennotes.ui.sync.SyncIndicator()
                        IconButton(onClick = onSearch) { Icon(Icons.Outlined.Search, "Search") }
                        if (isTrash) {
                            IconButton(onClick = { confirmEmpty = true }, enabled = state.count > 0) {
                                Icon(Icons.Outlined.DeleteForever, "Delete all")
                            }
                        } else {
                            val gallery = state.settings.layout == NotesLayout.Gallery
                            IconButton(onClick = { vm.setLayout(if (gallery) NotesLayout.List else NotesLayout.Gallery) }) {
                                Icon(if (gallery) Icons.Outlined.ViewAgenda else Icons.Outlined.GridView, if (gallery) "View as list" else "View as gallery")
                            }
                            Box {
                                IconButton(onClick = { menuOpen = true }) { Icon(Icons.AutoMirrored.Outlined.Sort, "Sort and group") }
                                SortMenu(
                                    expanded = menuOpen,
                                    sort = state.view.sort,
                                    group = state.view.group,
                                    onSort = { vm.setSort(it); menuOpen = false },
                                    onGroup = { vm.setGroup(it); menuOpen = false },
                                    onDismiss = { menuOpen = false },
                                )
                            }
                        }
                    },
                    scrollBehavior = scrollBehavior,
                )
                com.example.opennotes.ui.sync.StorageFullBanner(onOpenSync)
            }
        },
        floatingActionButton = {
            if (!isTrash && !selecting) FloatingActionButton(onClick = { onNewNote(vm.newNoteFolderId) }) {
                Icon(Icons.Outlined.EditNote, "New note")
            }
        },
    ) { padding ->
        val contentPadding = PaddingValues(top = padding.calculateTopPadding(), bottom = padding.calculateBottomPadding() + 96.dp)
        when {
            !state.loaded -> {}
            state.count == 0 -> EmptyState(if (isTrash) "No recently deleted notes" else "No notes", Modifier.padding(padding))
            state.settings.layout == NotesLayout.Gallery && !isTrash -> NotesGallery(state.sections, actions, contentPadding)
            else -> NotesList(state.sections, actions, contentPadding, isTrash)
        }
    }

    if (movingSelection) {
        FolderPickerSheet(
            currentFolderId = selectedNotes.map { it.folderId }.distinct().singleOrNull(),
            onPick = { folderId ->
                vm.moveAll(selected, folderId)
                selected = emptySet()
                movingSelection = false
            },
            onDismiss = { movingSelection = false },
        )
    }
    if (confirmDeleteSelection) {
        ConfirmDialog(
            title = if (selected.size == 1) "Delete note?" else "Delete ${selected.size} notes?",
            message = "They will be permanently deleted. This can’t be undone.",
            confirmLabel = "Delete",
            onDismiss = { confirmDeleteSelection = false },
            onConfirm = {
                vm.deleteForeverAll(selected)
                selected = emptySet()
                confirmDeleteSelection = false
            },
        )
    }
    movingNote?.let { note ->
        FolderPickerSheet(
            currentFolderId = note.folderId,
            onPick = { vm.move(note.id, it); movingNote = null },
            onDismiss = { movingNote = null },
        )
    }
    trashedNote?.let { note ->
        TrashedNoteDialog(
            note = note,
            onRestore = { vm.restore(note.id); trashedNote = null },
            onDelete = { vm.deleteForever(note.id); trashedNote = null },
            onDismiss = { trashedNote = null },
        )
    }
    if (confirmEmpty) {
        ConfirmDialog(
            title = "Delete all notes?",
            message = "All notes in Recently Deleted will be permanently deleted. This can’t be undone.",
            confirmLabel = "Delete all",
            onDismiss = { confirmEmpty = false },
            onConfirm = { vm.emptyTrash(); confirmEmpty = false },
        )
    }
    if (renaming) {
        TextInputDialog(
            title = "Rename folder",
            initial = state.title,
            onDismiss = { renaming = false },
            onConfirm = { name -> vm.renameFolder(name); renaming = false },
        )
    }
}

class NoteActions(
    val selectedId: String?,
    val open: (NoteSummary) -> Unit,
    val togglePin: (NoteSummary) -> Unit,
    val trash: (NoteSummary) -> Unit,
    val move: (NoteSummary) -> Unit,
    val duplicate: (NoteSummary) -> Unit,
    /** Name of the subfolder a note is in, when it is not directly in the shown folder. */
    val folderLabel: (NoteSummary) -> String? = { null },
    /** Selection mode: marked notes; while any is marked, taps toggle instead of opening. */
    val selected: Set<String> = emptySet(),
    val toggleSelected: (NoteSummary) -> Unit = {},
) {
    val selecting: Boolean get() = selected.isNotEmpty()

    fun tap(note: NoteSummary) = if (selecting) toggleSelected(note) else open(note)
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun SelectionTopBar(
    count: Int,
    isTrash: Boolean,
    allPinned: Boolean,
    onClose: () -> Unit,
    onSelectAll: () -> Unit,
    onPin: (Boolean) -> Unit,
    onMove: () -> Unit,
    onDelete: () -> Unit,
    onRestore: () -> Unit,
) {
    TopAppBar(
        navigationIcon = { IconButton(onClick = onClose) { Icon(Icons.Filled.Close, "Done") } },
        title = { Text(if (count == 1) "1 selected" else "$count selected") },
        actions = {
            IconButton(onClick = onSelectAll) { Icon(Icons.Outlined.SelectAll, "Select all") }
            if (isTrash) {
                IconButton(onClick = onRestore) { Icon(Icons.Outlined.Restore, "Restore") }
                IconButton(onClick = onDelete) { Icon(Icons.Outlined.DeleteForever, "Delete permanently") }
            } else {
                IconButton(onClick = { onPin(!allPinned) }) {
                    Icon(Icons.Outlined.PushPin, if (allPinned) "Unpin" else "Pin")
                }
                IconButton(onClick = onMove) { Icon(Icons.AutoMirrored.Outlined.DriveFileMove, "Move") }
                IconButton(onClick = onDelete) { Icon(Icons.Outlined.Delete, "Delete") }
            }
        },
    )
}

@Composable
private fun SortMenu(
    expanded: Boolean,
    sort: ListSort,
    group: Boolean,
    onSort: (ListSort) -> Unit,
    onGroup: (Boolean) -> Unit,
    onDismiss: () -> Unit,
) {
    DropdownMenu(expanded = expanded, onDismissRequest = onDismiss) {
        Text("Sort by", style = MaterialTheme.typography.labelMedium, modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp))
        listOf(ListSort.EDITED to "Date edited", ListSort.CREATED to "Date created", ListSort.TITLE to "Title").forEach { (s, label) ->
            DropdownMenuItem(
                text = { Text(label, fontWeight = if (s == sort) FontWeight.Bold else null) },
                onClick = { onSort(s) },
                trailingIcon = { if (s == sort) Text("✓") },
            )
        }
        HorizontalDivider()
        DropdownMenuItem(
            text = { Text("Group") },
            onClick = { onGroup(!group) },
            trailingIcon = { if (group) Text("✓") },
        )
    }
}

@Composable
fun EmptyState(text: String, modifier: Modifier = Modifier) {
    Box(modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
        Text(text, style = MaterialTheme.typography.titleMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

@Composable
private fun NotesList(sections: List<NoteSection>, actions: NoteActions, contentPadding: PaddingValues, isTrash: Boolean) {
    val listState = rememberLazyListState()
    val scope = rememberCoroutineScope()
    // A newly pinned note moves to the top: scroll there so it doesn't seem to vanish.
    val listActions = NoteActions(
        selectedId = actions.selectedId, open = actions.open,
        togglePin = { note ->
            actions.togglePin(note)
            if (!note.pinned) scope.launch { delay(150); listState.animateScrollToItem(0) }
        },
        trash = actions.trash, move = actions.move, duplicate = actions.duplicate,
        folderLabel = actions.folderLabel, selected = actions.selected, toggleSelected = actions.toggleSelected,
    )
    val swipes = remember { SwipeCoordinator() }
    var listOrigin by remember { mutableStateOf(Offset.Zero) }
    LazyColumn(
        state = listState,
        contentPadding = contentPadding,
        modifier = Modifier
            .onGloballyPositioned { listOrigin = it.positionInRoot() }
            // Any touch outside the row with revealed buttons closes them (also scrolling).
            .pointerInput(swipes) {
                awaitEachGesture {
                    val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
                    val open = swipes.openBounds
                    if (swipes.openId != null && (open == null || !open.contains(down.position + listOrigin))) {
                        swipes.openId = null
                        // This touch only closes the buttons: no note opens under the finger.
                        // (Only the press is consumed, so scrolling still works.)
                        down.consume()
                    }
                }
            },
    ) {
        for (section in sections) {
            if (section.title.isNotEmpty()) item(key = "header-${section.title}") { SectionHeader(section.title) }
            else item(key = "spacer-${section.hashCode()}") { Spacer(Modifier.padding(top = 8.dp)) }
            items(section.notes, key = { it.id }) { note ->
                val index = section.notes.indexOf(note)
                val shape = groupedShape(index, section.notes.size)
                Box(Modifier.padding(horizontal = 16.dp).animateItem()) {
                    if (isTrash || listActions.selecting) {
                        NoteRow(note, shape, index > 0, listActions)
                    } else {
                        SwipeableNoteRow(note, shape, index > 0, listActions, swipes)
                    }
                }
            }
        }
    }
}

private fun groupedShape(index: Int, size: Int): RoundedCornerShape {
    val big = 20.dp
    val small = 4.dp
    return RoundedCornerShape(
        topStart = if (index == 0) big else small,
        topEnd = if (index == 0) big else small,
        bottomStart = if (index == size - 1) big else small,
        bottomEnd = if (index == size - 1) big else small,
    )
}

/** Which row has its "Move"/"Delete" buttons revealed (at most one) and where it is. */
private class SwipeCoordinator {
    var openId by mutableStateOf<String?>(null)
    var openBounds: Rect? = null
}

/**
 * Swipe gestures on a note: to the right pins/unpins (the row always springs back), to the left
 * reveals "Move" and "Delete". The row snaps to closed or fully open, never stays in between.
 */
@Composable
private fun SwipeableNoteRow(
    note: NoteSummary,
    shape: RoundedCornerShape,
    divider: Boolean,
    actions: NoteActions,
    swipes: SwipeCoordinator,
) {
    val density = LocalDensity.current
    val scope = rememberCoroutineScope()
    val buttonWidth = 88.dp
    val revealPx = with(density) { (buttonWidth * 2).toPx() }
    val pinPx = with(density) { 96.dp.toPx() }
    val flingPx = with(density) { 600.dp.toPx() }
    val view = LocalView.current
    // Updated synchronously while dragging; animations write the same value.
    var offset by remember(note.id) { mutableFloatStateOf(0f) }
    // Rubber band: the row follows the finger less the further it goes, so a swipe has to
    // overcome some resistance. `limit` is what the row approaches but never reaches.
    fun limit(towards: Float) = if (towards > 0f) pinPx * 1.6f else revealPx * 1.3f
    fun resist(finger: Float): Float {
        val l = limit(finger)
        return sign(finger) * l * (1f - exp(-abs(finger) / l))
    }
    fun unresist(shown: Float): Float {
        val l = limit(shown)
        return -sign(shown) * l * ln(1f - (abs(shown) / l).coerceAtMost(0.99f))
    }
    var finger by remember(note.id) { mutableFloatStateOf(0f) }
    // A light tick when letting go would pin or open the buttons.
    fun armed(value: Float) = value >= pinPx || value <= -revealPx / 2
    var animation by remember { mutableStateOf<Job?>(null) }
    var bounds by remember { mutableStateOf<Rect?>(null) }
    fun settle(target: Float) {
        animation?.cancel()
        animation = scope.launch {
            animate(offset, target, animationSpec = spring(stiffness = Spring.StiffnessMediumLow)) { value, _ ->
                offset = value
            }
        }
        if (target < 0f) {
            swipes.openId = note.id
            swipes.openBounds = bounds
        } else if (swipes.openId == note.id) {
            swipes.openId = null
        }
    }
    // Another row opened, or a touch elsewhere: close.
    LaunchedEffect(swipes.openId) {
        if (swipes.openId != note.id && offset < 0f) settle(0f)
    }
    Box(
        Modifier
            .padding(top = if (divider) 2.dp else 0.dp)
            .height(IntrinsicSize.Min)
            .onGloballyPositioned {
                bounds = it.boundsInRoot()
                if (swipes.openId == note.id) swipes.openBounds = bounds
            },
    ) {
        // Behind the row: pin on the left, move and delete on the right.
        Row(
            Modifier
                .matchParentSize()
                .clip(shape),
        ) {
            val pinning = offset > 0f
            Box(
                Modifier
                    .weight(1f)
                    .fillMaxHeight()
                    .background(if (pinning) MaterialTheme.colorScheme.primaryContainer else Color.Transparent)
                    .padding(horizontal = 24.dp),
                contentAlignment = Alignment.CenterStart,
            ) {
                if (pinning) {
                    Icon(
                        Icons.Outlined.PushPin,
                        if (note.pinned) "Unpin" else "Pin",
                        tint = MaterialTheme.colorScheme.onPrimaryContainer,
                    )
                }
            }
            if (offset < 0f) {
                SwipeAction(
                    Icons.AutoMirrored.Outlined.DriveFileMove, "Move",
                    MaterialTheme.colorScheme.secondaryContainer, MaterialTheme.colorScheme.onSecondaryContainer, buttonWidth,
                ) {
                    settle(0f)
                    actions.move(note)
                }
                SwipeAction(
                    Icons.Outlined.Delete, "Delete",
                    MaterialTheme.colorScheme.errorContainer, MaterialTheme.colorScheme.onErrorContainer, buttonWidth,
                ) {
                    animation?.cancel()
                    offset = 0f
                    if (swipes.openId == note.id) swipes.openId = null
                    actions.trash(note)
                }
            }
        }
        Box(
            Modifier
                .offset { IntOffset(offset.roundToInt(), 0) }
                .draggable(
                    orientation = Orientation.Horizontal,
                    state = rememberDraggableState { delta ->
                        val before = offset
                        finger += delta
                        offset = resist(finger)
                        if (armed(offset) != armed(before)) {
                            view.performHapticFeedback(HapticFeedbackConstants.GESTURE_THRESHOLD_ACTIVATE)
                        }
                    },
                    onDragStarted = {
                        animation?.cancel()
                        finger = unresist(offset)
                    },
                    onDragStopped = { velocity ->
                        when {
                            offset >= pinPx -> {
                                actions.togglePin(note)
                                settle(0f)
                            }
                            offset > 0f -> settle(0f)
                            // Snap: open past half way or with a fast flick to the left, else close.
                            velocity < -flingPx -> settle(-revealPx)
                            velocity > flingPx -> settle(0f)
                            offset <= -revealPx / 2 -> settle(-revealPx)
                            else -> settle(0f)
                        }
                    },
                ),
        ) {
            NoteRow(
                note, shape, divider = false,
                actions = if (offset != 0f) {
                    // A tap on a row with revealed buttons closes them instead of opening the note.
                    NoteActions(
                        selectedId = actions.selectedId,
                        open = { settle(0f) },
                        togglePin = actions.togglePin, trash = actions.trash, move = actions.move,
                        duplicate = actions.duplicate, folderLabel = actions.folderLabel,
                        selected = actions.selected, toggleSelected = actions.toggleSelected,
                    )
                } else actions,
            )
        }
    }
}

@Composable
private fun SwipeAction(
    icon: androidx.compose.ui.graphics.vector.ImageVector,
    label: String,
    container: Color,
    content: Color,
    width: androidx.compose.ui.unit.Dp,
    onClick: () -> Unit,
) {
    Column(
        Modifier
            .width(width)
            .fillMaxHeight()
            .background(container)
            .clickable(onClick = onClick),
        verticalArrangement = Arrangement.Center,
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Icon(icon, null, tint = content)
        Text(label, style = MaterialTheme.typography.labelMedium, color = content)
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun NoteRow(note: NoteSummary, shape: RoundedCornerShape, divider: Boolean, actions: NoteActions) {
    Box(Modifier.padding(top = if (divider) 2.dp else 0.dp)) {
        Surface(
            shape = shape,
            color = if (note.id in actions.selected) MaterialTheme.colorScheme.primaryContainer
            else if (note.id == actions.selectedId) MaterialTheme.colorScheme.secondaryContainer
            else MaterialTheme.colorScheme.surfaceContainerLow,
            modifier = Modifier
                .fillMaxWidth()
                .clip(shape)
                .combinedClickable(onClick = { actions.tap(note) }, onLongClick = { actions.toggleSelected(note) }),
        ) {
            Row(Modifier.padding(horizontal = 16.dp, vertical = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                if (actions.selecting) {
                    Icon(
                        if (note.id in actions.selected) Icons.Filled.CheckCircle else Icons.Outlined.Circle,
                        contentDescription = if (note.id in actions.selected) "Selected" else "Not selected",
                        tint = MaterialTheme.colorScheme.primary,
                        modifier = Modifier.padding(end = 12.dp),
                    )
                }
                Column(Modifier.weight(1f)) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        if (note.isLocked) {
                            Icon(
                                Icons.Outlined.Lock,
                                contentDescription = "Locked",
                                tint = MaterialTheme.colorScheme.primary,
                                modifier = Modifier.padding(end = 6.dp).size(18.dp),
                            )
                        }
                        Text(
                            note.title.ifBlank { "New Note" },
                            style = MaterialTheme.typography.titleMedium,
                            fontWeight = FontWeight.SemiBold,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    Row {
                        Text(
                            formatListDate(note.trashedAt ?: note.updatedAt),
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurface,
                            maxLines = 1,
                        )
                        Text(
                            subtitle(note),
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.padding(start = 8.dp),
                        )
                    }
                    actions.folderLabel(note)?.let { folderName ->
                        Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.padding(top = 2.dp)) {
                            Icon(
                                Icons.Outlined.Folder,
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.size(14.dp),
                            )
                            Text(
                                folderName,
                                style = MaterialTheme.typography.labelMedium,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.padding(start = 4.dp),
                            )
                        }
                    }
                }
                note.firstAttachmentId?.let { id ->
                    AttachmentImage(
                        attachmentId = id,
                        modifier = Modifier
                            .padding(start = 12.dp)
                            .size(48.dp)
                            .clip(RoundedCornerShape(8.dp)),
                    )
                }
            }
        }
    }
}

private fun subtitle(note: NoteSummary): String = when {
    note.isLocked -> "Locked"
    note.preview.isNotBlank() -> note.preview
    note.checklistTotal > 0 -> "${note.checklistDone}/${note.checklistTotal} done"
    note.firstAttachmentId != null -> "Attachment"
    else -> "No additional text"
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun NotesGallery(sections: List<NoteSection>, actions: NoteActions, contentPadding: PaddingValues) {
    val app = LocalContext.current.applicationContext as OpenNotesApp
    LazyVerticalGrid(
        columns = GridCells.Adaptive(minSize = 160.dp),
        contentPadding = PaddingValues(
            start = 16.dp, end = 16.dp,
            top = contentPadding.calculateTopPadding(), bottom = contentPadding.calculateBottomPadding(),
        ),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        for (section in sections) {
            if (section.title.isNotEmpty()) {
                item(key = "header-${section.title}", span = { GridItemSpan(maxLineSpan) }) {
                    Text(
                        section.title,
                        style = MaterialTheme.typography.titleSmall,
                        color = MaterialTheme.colorScheme.primary,
                        modifier = Modifier.padding(start = 12.dp, top = 12.dp),
                    )
                }
            }
            items(section.notes, key = { it.id }) { note ->
                val marked = note.id in actions.selected
                Column(
                    Modifier.combinedClickable(onClick = { actions.tap(note) }, onLongClick = { actions.toggleSelected(note) }),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    Box {
                        Surface(
                            shape = RoundedCornerShape(16.dp),
                            color = MaterialTheme.colorScheme.surfaceContainerHigh,
                            border = if (marked) BorderStroke(3.dp, MaterialTheme.colorScheme.primary) else null,
                            modifier = Modifier
                                .fillMaxWidth()
                                .aspectRatio(0.85f),
                        ) {
                            val attachment = note.firstAttachmentId
                            if (attachment != null) {
                                AttachmentImage(attachmentId = attachment)
                            } else {
                                Column(Modifier.padding(12.dp)) {
                                    Text(note.title, style = MaterialTheme.typography.labelLarge, maxLines = 2, overflow = TextOverflow.Ellipsis)
                                    Text(
                                        note.preview,
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                }
                            }
                        }
                        if (marked) {
                            Icon(
                                Icons.Filled.CheckCircle,
                                "Selected",
                                tint = MaterialTheme.colorScheme.primary,
                                modifier = Modifier.align(Alignment.TopEnd).padding(8.dp),
                            )
                        }
                    }
                    Text(
                        note.title.ifBlank { "New Note" },
                        style = MaterialTheme.typography.titleSmall,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.padding(top = 6.dp).width(150.dp),
                        textAlign = androidx.compose.ui.text.style.TextAlign.Center,
                    )
                    Text(
                        formatListDate(note.updatedAt),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
        }
    }
}

@Composable
private fun TrashedNoteDialog(note: NoteSummary, onRestore: () -> Unit, onDelete: () -> Unit, onDismiss: () -> Unit) {
    androidx.compose.material3.AlertDialog(
        onDismissRequest = onDismiss,
        icon = { Icon(Icons.Outlined.Restore, null) },
        title = { Text(note.title.ifBlank { "New Note" }) },
        text = {
            Text(
                "Recently deleted notes can’t be edited. They are permanently deleted after " +
                    "${NotesRepository.TRASH_RETENTION_DAYS} days.",
            )
        },
        confirmButton = { androidx.compose.material3.TextButton(onClick = onRestore) { Text("Recover") } },
        dismissButton = { androidx.compose.material3.TextButton(onClick = onDelete) { Text("Delete permanently") } },
    )
}
