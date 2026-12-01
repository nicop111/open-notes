package com.example.opennotes.ui.folders

import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.key
import com.example.opennotes.ui.common.FolderNode
import androidx.compose.ui.layout.positionInParent
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.zIndex
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.material3.TextButton
import androidx.compose.material.icons.outlined.SwapVert
import androidx.compose.material.icons.filled.DragHandle
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.Notes
import androidx.compose.material.icons.outlined.CreateNewFolder
import androidx.compose.material.icons.outlined.Delete
import androidx.compose.material.icons.automirrored.outlined.DriveFileMove
import androidx.compose.material.icons.outlined.Edit
import androidx.compose.material.icons.outlined.EditNote
import androidx.compose.material.icons.outlined.Folder
import androidx.compose.material.icons.outlined.FolderCopy
import androidx.compose.material.icons.outlined.FolderSpecial
import com.example.opennotes.core.model.SmartFolder
import com.example.opennotes.data.repo.SmartFolderWithCount
import androidx.compose.material.icons.outlined.Search
import androidx.compose.material.icons.outlined.Settings
import androidx.compose.material3.AssistChip
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FloatingActionButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LargeTopAppBar
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.example.opennotes.OpenNotesApp
import com.example.opennotes.data.db.FolderWithCount
import com.example.opennotes.data.repo.NoteFilter
import com.example.opennotes.ui.common.ConfirmDialog
import com.example.opennotes.ui.common.DEFAULT_FOLDER_NAME
import com.example.opennotes.ui.common.FolderPickerSheet
import com.example.opennotes.ui.common.TextInputDialog
import com.example.opennotes.data.settings.Settings
import com.example.opennotes.data.settings.SyncedSettings
import kotlinx.coroutines.flow.map
import androidx.compose.material.icons.outlined.ContentPaste
import com.example.opennotes.ui.common.visibleFolderTree
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.KeyboardArrowDown
import kotlinx.coroutines.launch

private sealed interface FolderDialog {
    data class Create(val parentId: String?) : FolderDialog
    data class Rename(val folder: FolderWithCount) : FolderDialog
    data class Delete(val folder: FolderWithCount) : FolderDialog
    data class Move(val folder: FolderWithCount) : FolderDialog
    data class EditSmart(val folder: SmartFolder?) : FolderDialog
    data class DeleteSmart(val folder: SmartFolder) : FolderDialog
}

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
fun FoldersScreen(
    onOpenFilter: (NoteFilter) -> Unit,
    onSearch: () -> Unit,
    onSettings: () -> Unit,
    onNewNote: () -> Unit,
    onOpenClipboard: () -> Unit,
    onOpenSync: () -> Unit,
) {
    val app = LocalContext.current.applicationContext as OpenNotesApp
    val repo = app.container.notes
    val scope = rememberCoroutineScope()
    val folders by repo.observeFolders().collectAsStateWithLifecycle(emptyList())
    val defaultCount by repo.observeDefaultFolderCount().collectAsStateWithLifecycle(0)
    val allCount by repo.observeAllCount().collectAsStateWithLifecycle(0)
    val trashCount by repo.observeTrashCount().collectAsStateWithLifecycle(0)
    val tags by repo.observeTags().collectAsStateWithLifecycle(emptyList())
    val smartFolders by repo.observeSmartFolders().collectAsStateWithLifecycle(emptyList())
    val settingsRepo = app.container.settings
    val settings by settingsRepo.settings.collectAsStateWithLifecycle(Settings())
    val synced by app.container.syncedSettings.settings.collectAsStateWithLifecycle(SyncedSettings())
    val clipCount by app.container.clipboard.clips
        .map { clips -> clips.count { it.expiresAt > System.currentTimeMillis() } }
        .collectAsStateWithLifecycle(0)
    var newMenu by remember { mutableStateOf(false) }
    var dialog by remember { mutableStateOf<FolderDialog?>(null) }
    var reordering by remember { mutableStateOf(false) }
    val reorder = remember { FolderReorder { id, index -> scope.launch { repo.reorderFolder(id, index) } } }
    // The database order arrived (or something else changed): show it instead of the local one.
    LaunchedEffect(folders) { if (reorder.draggingId == null) reorder.order = null }
    BackHandler(enabled = reordering) { reordering = false }
    val scrollBehavior = TopAppBarDefaults.exitUntilCollapsedScrollBehavior()

    Scaffold(
        modifier = Modifier.nestedScroll(scrollBehavior.nestedScrollConnection),
        topBar = {
            Column {
                LargeTopAppBar(
                    title = { Text("Open Notes") },
                    actions = {
                        if (reordering) {
                            TextButton(onClick = { reordering = false }) { Text("Done") }
                            return@LargeTopAppBar
                        }
                        com.example.opennotes.ui.update.UpdateIndicator()
                        com.example.opennotes.ui.sync.SyncIndicator()
                        IconButton(onClick = onSearch) { Icon(Icons.Outlined.Search, "Search") }
                        Box {
                            IconButton(onClick = { newMenu = true }) {
                                Icon(Icons.Outlined.CreateNewFolder, "New folder")
                            }
                            DropdownMenu(expanded = newMenu, onDismissRequest = { newMenu = false }) {
                                DropdownMenuItem(
                                    text = { Text("New Folder") },
                                    leadingIcon = { Icon(Icons.Outlined.Folder, null) },
                                    onClick = { newMenu = false; dialog = FolderDialog.Create(null) },
                                )
                                DropdownMenuItem(
                                    text = { Text("New Smart Folder") },
                                    leadingIcon = { Icon(Icons.Outlined.FolderSpecial, null) },
                                    onClick = { newMenu = false; dialog = FolderDialog.EditSmart(null) },
                                )
                            }
                        }
                        IconButton(onClick = onSettings) { Icon(Icons.Outlined.Settings, "Settings") }
                    },
                    scrollBehavior = scrollBehavior,
                )
                com.example.opennotes.ui.sync.StorageFullBanner(onOpenSync)
            }
        },
        floatingActionButton = {
            if (!reordering) FloatingActionButton(onClick = onNewNote) { Icon(Icons.Outlined.EditNote, "New note") }
        },
    ) { padding ->
        LazyColumn(
            contentPadding = PaddingValues(
                top = padding.calculateTopPadding(),
                bottom = padding.calculateBottomPadding() + 96.dp,
            ),
        ) {
            if (reordering) {
                item { SectionHeader("Drag to change the order") }
                item {
                    GroupedCard {
                        val shown = reorder.order ?: folders
                        visibleFolderTree(shown, settings.expandedFolderIds, synced.showSubfolderNotes).forEachIndexed { i, node ->
                            // Keyed, so the dragged row keeps its running gesture when it moves.
                            key(node.folder.id) {
                                if (i > 0) RowDivider()
                                ReorderFolderRow(node, reorder, shown) {
                                    scope.launch { settingsRepo.setFolderExpanded(node.folder.id, !node.expanded) }
                                }
                            }
                        }
                    }
                }
                return@LazyColumn
            }
            item {
                SearchPill(onSearch, Modifier.padding(horizontal = 16.dp, vertical = 8.dp))
            }
            if (settings.clipboardEnabled) {
                item { SectionHeader("Clipboard") }
                item {
                    GroupedCard {
                        FolderRow(Icons.Outlined.ContentPaste, "Clipboard", clipCount, onClick = onOpenClipboard)
                    }
                }
            }
            item { SectionHeader("Notes folders") }
            item {
                GroupedCard {
                    FolderRow(Icons.Outlined.FolderCopy, "All Notes", allCount, onClick = { onOpenFilter(NoteFilter.All) })
                    RowDivider()
                    FolderRow(Icons.AutoMirrored.Outlined.Notes, DEFAULT_FOLDER_NAME, defaultCount, onClick = {
                        onOpenFilter(NoteFilter.InFolder(null))
                    })
                    for (node in visibleFolderTree(folders, settings.expandedFolderIds, synced.showSubfolderNotes)) {
                        val folder = node.folder
                        RowDivider()
                        FolderRowWithMenu(
                            folder = folder,
                            depth = node.depth,
                            totalCount = node.totalCount,
                            expanded = if (node.hasChildren) node.expanded else null,
                            onToggleExpanded = { scope.launch { settingsRepo.setFolderExpanded(folder.id, !node.expanded) } },
                            onClick = { onOpenFilter(NoteFilter.InFolder(folder.id)) },
                            onRename = { dialog = FolderDialog.Rename(folder) },
                            onAddSubfolder = { dialog = FolderDialog.Create(folder.id) },
                            onMove = { dialog = FolderDialog.Move(folder) },
                            onDelete = { dialog = FolderDialog.Delete(folder) },
                            onReorder = { reordering = true },
                        )
                    }
                    for (smart in smartFolders) {
                        RowDivider()
                        SmartFolderRow(
                            item = smart,
                            onClick = { onOpenFilter(NoteFilter.Smart(smart.folder.id)) },
                            onEdit = { dialog = FolderDialog.EditSmart(smart.folder) },
                            onDelete = { dialog = FolderDialog.DeleteSmart(smart.folder) },
                        )
                    }
                    if (trashCount > 0) {
                        RowDivider()
                        FolderRow(Icons.Outlined.Delete, "Recently Deleted", trashCount, onClick = { onOpenFilter(NoteFilter.Trash) })
                    }
                }
            }
            if (tags.isNotEmpty()) {
                item { SectionHeader("Tags") }
                item {
                    FlowRow(
                        Modifier.padding(horizontal = 16.dp),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        for (tag in tags) {
                            AssistChip(
                                onClick = { onOpenFilter(NoteFilter.WithTag(tag.tag)) },
                                label = { Text("#${tag.tag}") },
                            )
                        }
                    }
                }
            }
        }
    }

    when (val d = dialog) {
        is FolderDialog.Create -> TextInputDialog(
            title = if (d.parentId == null) "New folder" else "New subfolder",
            confirmLabel = "Create",
            onDismiss = { dialog = null },
            onConfirm = { name ->
                scope.launch {
                    repo.createFolder(name, d.parentId)
                    // Show the new subfolder right away.
                    d.parentId?.let { settingsRepo.setFolderExpanded(it, true) }
                }
                dialog = null
            },
        )
        is FolderDialog.Rename -> TextInputDialog(
            title = "Rename folder",
            initial = d.folder.name,
            onDismiss = { dialog = null },
            onConfirm = { name ->
                scope.launch { repo.renameFolder(d.folder.id, name) }
                dialog = null
            },
        )
        is FolderDialog.Delete -> ConfirmDialog(
            title = "Delete “${d.folder.name}”?",
            message = "The folder and its subfolders will be deleted. Their notes are moved to Recently Deleted.",
            confirmLabel = "Delete",
            onDismiss = { dialog = null },
            onConfirm = {
                scope.launch { repo.deleteFolder(d.folder.id) }
                dialog = null
            },
        )
        is FolderDialog.Move -> FolderPickerSheet(
            currentFolderId = d.folder.parentId,
            title = "Move “${d.folder.name}” into",
            onPick = { parent ->
                scope.launch { repo.moveFolder(d.folder.id, parent) }
                dialog = null
            },
            onDismiss = { dialog = null },
        )
        is FolderDialog.EditSmart -> SmartFolderEditor(
            existing = d.folder,
            onDismiss = { dialog = null },
            onSave = { name, filter ->
                scope.launch { repo.saveSmartFolder(d.folder?.id, name, filter) }
                dialog = null
            },
        )
        is FolderDialog.DeleteSmart -> ConfirmDialog(
            title = "Delete “${d.folder.name}”?",
            message = "Only the smart folder is deleted. Its notes stay where they are.",
            confirmLabel = "Delete",
            onDismiss = { dialog = null },
            onConfirm = {
                scope.launch { repo.deleteSmartFolder(d.folder.id) }
                dialog = null
            },
        )
        null -> {}
    }
}

@Composable
private fun SmartFolderRow(item: SmartFolderWithCount, onClick: () -> Unit, onEdit: () -> Unit, onDelete: () -> Unit) {
    var menu by remember { mutableStateOf(false) }
    Box {
        FolderRow(Icons.Outlined.FolderSpecial, item.folder.name, item.noteCount, onClick = onClick, onLongClick = { menu = true })
        DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
            DropdownMenuItem(text = { Text("Edit Smart Folder") }, leadingIcon = { Icon(Icons.Outlined.Edit, null) }, onClick = { menu = false; onEdit() })
            DropdownMenuItem(text = { Text("Delete") }, leadingIcon = { Icon(Icons.Outlined.Delete, null) }, onClick = { menu = false; onDelete() })
        }
    }
}

@Composable
private fun RowDivider() {
    HorizontalDivider(
        Modifier.padding(start = 56.dp),
        thickness = 0.5.dp,
        color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.6f),
    )
}

@Composable
fun SearchPill(onClick: () -> Unit, modifier: Modifier = Modifier) {
    Surface(
        onClick = onClick,
        shape = RoundedCornerShape(28.dp),
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        modifier = modifier
            .fillMaxWidth()
            .height(52.dp),
    ) {
        Row(Modifier.padding(horizontal = 16.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(Icons.Outlined.Search, null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
            Text(
                "Search",
                style = MaterialTheme.typography.bodyLarge,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(start = 12.dp),
            )
        }
    }
}

@Composable
fun SectionHeader(text: String) {
    Text(
        text,
        style = MaterialTheme.typography.titleSmall,
        color = MaterialTheme.colorScheme.primary,
        modifier = Modifier.padding(start = 28.dp, end = 16.dp, top = 20.dp, bottom = 8.dp),
    )
}

/** Inset grouped container, the Material take on Apple's grouped lists. */
@Composable
fun GroupedCard(modifier: Modifier = Modifier, content: @Composable () -> Unit) {
    Surface(
        shape = RoundedCornerShape(20.dp),
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp),
    ) {
        Column { content() }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun FolderRow(
    icon: ImageVector,
    name: String,
    count: Int,
    depth: Int = 0,
    onClick: () -> Unit,
    onLongClick: (() -> Unit)? = null,
    /** null: no subfolders; otherwise whether they are shown. */
    expanded: Boolean? = null,
    onToggleExpanded: () -> Unit = {},
) {
    ListItem(
        headlineContent = { Text(name) },
        leadingContent = { Icon(icon, null, tint = MaterialTheme.colorScheme.primary) },
        trailingContent = {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(count.toString(), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                if (expanded != null) {
                    IconButton(onClick = onToggleExpanded, modifier = Modifier.padding(start = 4.dp).size(32.dp)) {
                        Icon(
                            if (expanded) Icons.Filled.KeyboardArrowDown else Icons.AutoMirrored.Filled.KeyboardArrowRight,
                            contentDescription = if (expanded) "Hide subfolders" else "Show subfolders",
                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            }
        },
        colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        modifier = Modifier
            .combinedClickable(onClick = onClick, onLongClick = onLongClick)
            .padding(start = (depth * 20).dp),
    )
}

@Composable
private fun FolderRowWithMenu(
    folder: FolderWithCount,
    depth: Int,
    totalCount: Int,
    expanded: Boolean?,
    onToggleExpanded: () -> Unit,
    onClick: () -> Unit,
    onRename: () -> Unit,
    onAddSubfolder: () -> Unit,
    onMove: () -> Unit,
    onDelete: () -> Unit,
    onReorder: () -> Unit,
) {
    var menu by remember { mutableStateOf(false) }
    Box {
        FolderRow(
            Icons.Outlined.Folder, folder.name, totalCount, depth, onClick,
            onLongClick = { menu = true },
            expanded = expanded,
            onToggleExpanded = onToggleExpanded,
        )
        DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
            DropdownMenuItem(text = { Text("Rename") }, leadingIcon = { Icon(Icons.Outlined.Edit, null) }, onClick = { menu = false; onRename() })
            DropdownMenuItem(
                text = { Text("Add subfolder") },
                leadingIcon = { Icon(Icons.Outlined.CreateNewFolder, null) },
                onClick = { menu = false; onAddSubfolder() },
            )
            DropdownMenuItem(text = { Text("Move") }, leadingIcon = { Icon(Icons.AutoMirrored.Outlined.DriveFileMove, null) }, onClick = { menu = false; onMove() })
            DropdownMenuItem(text = { Text("Reorder folders") }, leadingIcon = { Icon(Icons.Outlined.SwapVert, null) }, onClick = { menu = false; onReorder() })
            DropdownMenuItem(text = { Text("Delete") }, leadingIcon = { Icon(Icons.Outlined.Delete, null) }, onClick = { menu = false; onDelete() })
        }
    }
}

/**
 * Drag-to-reorder of folders among their siblings. While a drag runs, [order] holds the folders
 * in the order shown (a folder moves with its subfolders); on release the new position is saved.
 */
private class FolderReorder(private val onDrop: (id: String, index: Int) -> Unit) {
    var order by mutableStateOf<List<FolderWithCount>?>(null)
    var draggingId by mutableStateOf<String?>(null)
    /** How far the dragged row is drawn from its place in the layout. */
    var offset by mutableFloatStateOf(0f)
    private val tops = mutableMapOf<String, Float>()
    private val heights = mutableMapOf<String, Float>()

    fun positioned(id: String, top: Float, height: Float) {
        val previous = tops[id]
        // The dragged row got a new place in the layout: keep it under the finger.
        if (id == draggingId && previous != null) offset -= top - previous
        tops[id] = top
        heights[id] = height
    }

    fun start(id: String, folders: List<FolderWithCount>) {
        order = folders
        draggingId = id
        offset = 0f
    }

    fun drag(delta: Float) {
        val id = draggingId ?: return
        val list = order ?: return
        offset += delta
        val me = list.firstOrNull { it.id == id } ?: return
        val siblings = list.filter { it.parentId == me.parentId }
        val i = siblings.indexOf(me)
        val center = (tops[id] ?: return) + offset + (heights[id] ?: 0f) / 2
        fun centerOf(f: FolderWithCount) = (tops[f.id] ?: Float.NaN) + (heights[f.id] ?: 0f) / 2
        val below = siblings.getOrNull(i + 1)
        val above = siblings.getOrNull(i - 1)
        val target = when {
            below != null && center > centerOf(below) -> below
            above != null && center < centerOf(above) -> above
            else -> return
        }
        val rest = list - me
        val at = rest.indexOf(target) + if (target == below) 1 else 0
        order = rest.subList(0, at) + me + rest.subList(at, rest.size)
    }

    fun end() {
        val id = draggingId ?: return
        val list = order
        draggingId = null
        offset = 0f
        val me = list?.firstOrNull { it.id == id } ?: return
        onDrop(id, list.filter { it.parentId == me.parentId }.indexOf(me))
    }
}

@Composable
private fun ReorderFolderRow(
    node: FolderNode,
    reorder: FolderReorder,
    folders: List<FolderWithCount>,
    onToggleExpanded: () -> Unit,
) {
    val id = node.folder.id
    val dragging = reorder.draggingId == id
    val currentFolders by rememberUpdatedState(folders)
    Surface(
        color = if (dragging) MaterialTheme.colorScheme.surfaceContainerHighest else Color.Transparent,
        shadowElevation = if (dragging) 6.dp else 0.dp,
        modifier = Modifier
            .zIndex(if (dragging) 1f else 0f)
            // Before the translation: the layout place, not where the row is drawn.
            .onGloballyPositioned { reorder.positioned(id, it.positionInParent().y, it.size.height.toFloat()) }
            .graphicsLayer { translationY = if (dragging) reorder.offset else 0f },
    ) {
        ListItem(
            headlineContent = { Text(node.folder.name) },
            leadingContent = { Icon(Icons.Outlined.Folder, null, tint = MaterialTheme.colorScheme.primary) },
            trailingContent = {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    if (node.hasChildren) {
                        IconButton(onClick = onToggleExpanded, modifier = Modifier.size(32.dp)) {
                            Icon(
                                if (node.expanded) Icons.Filled.KeyboardArrowDown else Icons.AutoMirrored.Filled.KeyboardArrowRight,
                                contentDescription = if (node.expanded) "Hide subfolders" else "Show subfolders",
                                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                    Icon(
                        Icons.Filled.DragHandle,
                        contentDescription = "Drag to reorder",
                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier
                            .padding(start = 8.dp)
                            .size(40.dp)
                            .padding(8.dp)
                            .pointerInput(id) {
                                detectVerticalDragGestures(
                                    onDragStart = { reorder.start(id, currentFolders) },
                                    onVerticalDrag = { change, delta -> change.consume(); reorder.drag(delta) },
                                    onDragEnd = { reorder.end() },
                                    onDragCancel = { reorder.end() },
                                )
                            },
                    )
                }
            },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
            modifier = Modifier.padding(start = (node.depth * 20).dp),
        )
    }
}
