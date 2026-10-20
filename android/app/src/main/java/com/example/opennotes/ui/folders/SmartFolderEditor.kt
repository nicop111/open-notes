package com.example.opennotes.ui.folders

import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.example.opennotes.OpenNotesApp
import com.example.opennotes.core.model.DateFilter
import com.example.opennotes.core.model.SmartFilter
import com.example.opennotes.core.model.SmartFolder
import com.example.opennotes.core.model.TagMatch
import com.example.opennotes.ui.common.DEFAULT_FOLDER_NAME
import com.example.opennotes.ui.common.flattenFolders

/** Full screen editor for the name and criteria of a smart folder. */
@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
fun SmartFolderEditor(
    existing: SmartFolder?,
    onDismiss: () -> Unit,
    onSave: (name: String, filter: SmartFilter) -> Unit,
) {
    val app = LocalContext.current.applicationContext as OpenNotesApp
    val allTags by app.container.notes.observeTags().collectAsStateWithLifecycle(emptyList())
    val folders by app.container.notes.observeFolders().collectAsStateWithLifecycle(emptyList())
    var name by remember { mutableStateOf(existing?.name.orEmpty()) }
    var filter by remember { mutableStateOf(existing?.filter ?: SmartFilter()) }

    Dialog(onDismissRequest = onDismiss, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        Scaffold(
            topBar = {
                TopAppBar(
                    title = { Text(if (existing == null) "New Smart Folder" else "Edit Smart Folder") },
                    navigationIcon = { IconButton(onClick = onDismiss) { Icon(Icons.Filled.Close, "Cancel") } },
                    actions = {
                        TextButton(onClick = { onSave(name, filter) }, enabled = name.isNotBlank()) { Text("Save") }
                    },
                )
            },
        ) { padding ->
            Column(
                Modifier
                    .fillMaxSize()
                    .padding(padding)
                    .consumeWindowInsets(padding)
                    .imePadding()
                    .verticalScroll(rememberScrollState())
                    .padding(horizontal = 20.dp, vertical = 8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it },
                    label = { Text("Name") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                Text(filter.describe(), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)

                Label("Tags")
                if (allTags.isEmpty()) {
                    Text("Add #tags to notes to filter by them.", style = MaterialTheme.typography.bodySmall)
                } else {
                    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        for (tag in allTags) {
                            val selected = tag.tag in filter.tags
                            FilterChip(
                                selected = selected,
                                onClick = {
                                    filter = filter.copy(tags = if (selected) filter.tags - tag.tag else filter.tags + tag.tag)
                                },
                                label = { Text("#${tag.tag}") },
                            )
                        }
                    }
                    if (filter.tags.size > 1) {
                        Choice(
                            options = listOf(TagMatch.Any to "Any tag", TagMatch.All to "All tags"),
                            selected = filter.tagMatch,
                            onSelect = { filter = filter.copy(tagMatch = it) },
                        )
                    }
                }

                Label("Date edited")
                DateChoice(filter.edited) { filter = filter.copy(edited = it) }
                Label("Date created")
                DateChoice(filter.created) { filter = filter.copy(created = it) }

                Label("Checklists")
                TriState(filter.hasChecklist, "With", "Without") { filter = filter.copy(hasChecklist = it) }
                Label("Attachments")
                TriState(filter.hasAttachments, "With", "Without") { filter = filter.copy(hasAttachments = it) }
                Label("Pinned")
                TriState(filter.pinned, "Pinned", "Not pinned") { filter = filter.copy(pinned = it) }

                Label("Mentions")
                TriState(filter.hasMentions, "With", "Without") { filter = filter.copy(hasMentions = it) }

                Label("Folders")
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    val options = listOf("" to DEFAULT_FOLDER_NAME) + flattenFolders(folders).map { it.first.id to it.first.name }
                    for ((id, label) in options) {
                        val selected = id in filter.folderIds
                        FilterChip(
                            selected = selected,
                            onClick = {
                                filter = filter.copy(folderIds = if (selected) filter.folderIds - id else filter.folderIds + id)
                            },
                            label = { Text(label) },
                        )
                    }
                }
                Text(
                    "No folder selected means all folders.",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(bottom = 24.dp),
                )
            }
        }
    }
}

@Composable
private fun Label(text: String) {
    Text(text, style = MaterialTheme.typography.titleSmall, color = MaterialTheme.colorScheme.primary, modifier = Modifier.padding(top = 12.dp))
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun DateChoice(value: DateFilter?, onChange: (DateFilter?) -> Unit) {
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        listOf(
            null to "Any time",
            DateFilter.Today to "Today",
            DateFilter.Last7Days to "Last 7 days",
            DateFilter.Last30Days to "Last 30 days",
            DateFilter.LastYear to "Last year",
        ).forEach { (option, label) ->
            FilterChip(selected = value == option, onClick = { onChange(option) }, label = { Text(label) })
        }
    }
}

@Composable
private fun TriState(value: Boolean?, yes: String, no: String, onChange: (Boolean?) -> Unit) {
    Choice(listOf(null to "Any", true to yes, false to no), value, onChange)
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun <T> Choice(options: List<Pair<T, String>>, selected: T, onSelect: (T) -> Unit) {
    SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
        options.forEachIndexed { i, (option, label) ->
            SegmentedButton(
                selected = option == selected,
                onClick = { onSelect(option) },
                shape = SegmentedButtonDefaults.itemShape(i, options.size),
            ) { Text(label) }
        }
    }
}
