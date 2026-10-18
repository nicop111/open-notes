package com.example.opennotes.ui.common

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Description
import androidx.compose.material.icons.outlined.Search
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.example.opennotes.OpenNotesApp
import com.example.opennotes.data.repo.NoteFilter

/** Bottom sheet to choose a note, used for links between notes. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun NotePickerSheet(
    excludeId: String?,
    onPick: (id: String, title: String) -> Unit,
    onDismiss: () -> Unit,
) {
    val app = LocalContext.current.applicationContext as OpenNotesApp
    val notes by app.container.notes.observeNotes(NoteFilter.All).collectAsStateWithLifecycle(emptyList())
    var query by remember { mutableStateOf("") }
    val shown = notes
        .filter { it.id != excludeId && it.title.contains(query.trim(), ignoreCase = true) }
        .sortedByDescending { it.updatedAt }
    ModalBottomSheet(onDismissRequest = onDismiss) {
        Text(
            "Link to note",
            style = MaterialTheme.typography.titleMedium,
            modifier = Modifier.padding(horizontal = 24.dp, vertical = 8.dp),
        )
        OutlinedTextField(
            value = query,
            onValueChange = { query = it },
            singleLine = true,
            leadingIcon = { Icon(Icons.Outlined.Search, null) },
            placeholder = { Text("Search note titles") },
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp),
        )
        LazyColumn(
            Modifier
                .heightIn(max = 420.dp)
                .navigationBarsPadding(),
        ) {
            items(shown, key = { it.id }) { note ->
                ListItem(
                    headlineContent = { Text(note.title.ifBlank { "New Note" }, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                    supportingContent = { Text(formatListDate(note.updatedAt)) },
                    leadingContent = { Icon(Icons.Outlined.Description, null, tint = MaterialTheme.colorScheme.primary) },
                    colors = ListItemDefaults.colors(containerColor = Color.Transparent),
                    modifier = Modifier.clickable { onPick(note.id, note.title) },
                )
            }
        }
    }
}
