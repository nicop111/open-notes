package com.example.opennotes.ui.common

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.outlined.Folder
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.example.opennotes.OpenNotesApp
import com.example.opennotes.data.db.FolderWithCount

/** Name of the default folder that holds notes without a folder id. */
const val DEFAULT_FOLDER_NAME = "Notes"

/** Folders in display order with their nesting depth. */
fun flattenFolders(folders: List<FolderWithCount>): List<Pair<FolderWithCount, Int>> {
    val ids = folders.map { it.id }.toSet()
    val byParent = folders.groupBy { it.parentId?.takeIf { p -> p in ids } }
    val out = mutableListOf<Pair<FolderWithCount, Int>>()
    fun visit(parent: String?, depth: Int) {
        for (folder in byParent[parent].orEmpty()) {
            out += folder to depth
            visit(folder.id, depth + 1)
        }
    }
    visit(null, 0)
    return out
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun FolderPickerSheet(
    currentFolderId: String?,
    onPick: (String?) -> Unit,
    onDismiss: () -> Unit,
    title: String = "Move to folder",
) {
    val app = LocalContext.current.applicationContext as OpenNotesApp
    val folders by app.container.notes.observeFolders().collectAsStateWithLifecycle(emptyList())
    ModalBottomSheet(onDismissRequest = onDismiss) {
        Column(
            Modifier
                .verticalScroll(rememberScrollState())
                .navigationBarsPadding()
                .padding(bottom = 16.dp),
        ) {
            Text(
                title,
                style = MaterialTheme.typography.titleMedium,
                modifier = Modifier.padding(horizontal = 24.dp, vertical = 8.dp),
            )
            FolderOption(DEFAULT_FOLDER_NAME, 0, currentFolderId == null) { onPick(null) }
            for ((folder, depth) in flattenFolders(folders)) {
                FolderOption(folder.name, depth, currentFolderId == folder.id) { onPick(folder.id) }
            }
        }
    }
}

@Composable
private fun FolderOption(name: String, depth: Int, selected: Boolean, onClick: () -> Unit) {
    ListItem(
        headlineContent = { Text(name) },
        leadingContent = { Icon(Icons.Outlined.Folder, null, tint = MaterialTheme.colorScheme.primary) },
        trailingContent = { if (selected) Icon(Icons.Filled.Check, "Current folder") },
        colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        modifier = Modifier
            .clickable(onClick = onClick)
            .padding(start = (depth * 20).dp),
    )
}
