package com.example.opennotes.ui.search

import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Close
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import android.content.ClipData
import android.content.ClipboardManager
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.outlined.ContentPaste
import androidx.compose.material.icons.automirrored.outlined.InsertDriveFile
import androidx.compose.ui.Alignment
import androidx.compose.ui.draw.clip
import com.example.opennotes.OpenNotesApp
import com.example.opennotes.data.db.SearchResult
import com.example.opennotes.ffi.Clip
import com.example.opennotes.ffi.TextMatch
import com.example.opennotes.ffi.searchCountMatches
import com.example.opennotes.ffi.searchMatchText
import com.example.opennotes.ui.common.FilePreviewDialog
import com.example.opennotes.ui.common.PreviewFile
import com.example.opennotes.ui.common.formatListDate
import com.example.opennotes.ui.notes.EmptyState
import kotlinx.coroutines.flow.flowOf

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SearchScreen(onBack: () -> Unit, onOpenNote: (String) -> Unit) {
    val app = LocalContext.current.applicationContext as OpenNotesApp
    var query by rememberSaveable { mutableStateOf("") }
    val results by remember(query) {
        if (query.isBlank()) flowOf(emptyList()) else app.container.notes.search(query)
    }.collectAsStateWithLifecycle(emptyList())
    // Clipboard clips match too (their text, or a file clip's name), after the notes.
    val clips by app.container.clipboard.clips.collectAsStateWithLifecycle(emptyList())
    val now = remember(clips) { System.currentTimeMillis() }
    val clipHits = remember(clips, query) {
        if (query.isBlank()) {
            emptyList()
        } else {
            clips.filter { it.expiresAt > now }.mapNotNull { clip ->
                searchMatchText(clip.file?.fileName ?: clip.text, query)?.let { clip to it }
            }
        }
    }
    val context = LocalContext.current
    val system = remember { context.getSystemService(ClipboardManager::class.java) }
    var previewing by remember { mutableStateOf<PreviewFile?>(null) }
    previewing?.let { FilePreviewDialog(it, onDismiss = { previewing = null }) }
    val focus = remember { FocusRequester() }
    val keyboard = LocalSoftwareKeyboardController.current
    LaunchedEffect(Unit) { focus.requestFocus() }

    Scaffold(
        topBar = {
            TopAppBar(
                navigationIcon = { IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") } },
                title = {
                    BasicTextField(
                        value = query,
                        onValueChange = { query = it },
                        singleLine = true,
                        textStyle = MaterialTheme.typography.titleLarge.copy(
                            color = MaterialTheme.colorScheme.onSurface,
                            fontWeight = FontWeight.Normal,
                        ),
                        cursorBrush = SolidColor(MaterialTheme.colorScheme.primary),
                        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                        keyboardActions = KeyboardActions(onSearch = { keyboard?.hide() }),
                        decorationBox = { inner ->
                            if (query.isEmpty()) {
                                Text("Search notes", style = MaterialTheme.typography.titleLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
                            }
                            inner()
                        },
                        modifier = Modifier
                            .fillMaxWidth()
                            .focusRequester(focus),
                    )
                },
                actions = {
                    if (query.isNotEmpty()) IconButton(onClick = { query = "" }) { Icon(Icons.Filled.Close, "Clear") }
                },
            )
        },
    ) { padding ->
        if (query.isNotBlank() && results.isEmpty() && clipHits.isEmpty()) {
            EmptyState("No results", Modifier.padding(padding))
            return@Scaffold
        }
        // The keyboard stays open while searching: results must scroll above it.
        LazyColumn(Modifier.imePadding(), contentPadding = PaddingValues(top = padding.calculateTopPadding(), bottom = 32.dp)) {
            if (results.isNotEmpty() || clipHits.isNotEmpty()) {
                item {
                    Text(
                        resultsHeading(results.size, clipHits.size),
                        style = MaterialTheme.typography.titleSmall,
                        color = MaterialTheme.colorScheme.primary,
                        modifier = Modifier.padding(horizontal = 20.dp, vertical = 8.dp),
                    )
                }
            }
            items(results, key = { it.note.id }) { result ->
                SearchRow(result, query, onClick = { onOpenNote(result.note.id) })
                HorizontalDivider(Modifier.padding(start = 20.dp), color = MaterialTheme.colorScheme.outlineVariant)
            }
            if (clipHits.isNotEmpty()) {
                item {
                    Text(
                        "Clipboard",
                        style = MaterialTheme.typography.titleSmall,
                        color = MaterialTheme.colorScheme.primary,
                        modifier = Modifier.padding(start = 20.dp, end = 20.dp, top = 20.dp, bottom = 8.dp),
                    )
                }
                items(clipHits, key = { "clip:" + it.first.id }) { (clip, found) ->
                    ClipRow(clip, found, onClick = {
                        val file = clip.file
                        if (file == null) {
                            // Android 13+ confirms copies itself.
                            system.setPrimaryClip(ClipData.newPlainText("Open Notes", clip.text))
                        } else {
                            previewing = PreviewFile("clip", clip.id, file.fileName, file.mimeType, file.byteSize, clip.createdAt)
                        }
                    })
                    HorizontalDivider(Modifier.padding(start = 20.dp), color = MaterialTheme.colorScheme.outlineVariant)
                }
            }
        }
    }
}

@Composable
private fun SearchRow(result: SearchResult, query: String, onClick: () -> Unit) {
    val highlight = SpanStyle(
        background = MaterialTheme.colorScheme.primaryContainer,
        color = MaterialTheme.colorScheme.onPrimaryContainer,
        fontWeight = FontWeight.SemiBold,
    )
    val matches = remember(result.plainText, query) { searchCountMatches(result.plainText, query).toInt() }
    Column(
        Modifier
            .fillMaxWidth()
            .clickable(onClick = onClick)
            .padding(horizontal = 20.dp, vertical = 12.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(
                highlightTerms(result.note.title.ifBlank { "New Note" }, query, highlight),
                style = MaterialTheme.typography.titleMedium,
                fontWeight = FontWeight.SemiBold,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            if (matches > 1) MatchCount(matches)
        }
        Row {
            Text(
                formatListDate(result.note.updatedAt),
                style = MaterialTheme.typography.bodyMedium,
                modifier = Modifier.padding(end = 8.dp),
            )
            Text(
                markedSnippet(result.snippet, highlight),
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

/** Turns an FTS snippet with ⟦match⟧ markers into a highlighted string. */
private fun markedSnippet(snippet: String, style: SpanStyle): AnnotatedString = buildAnnotatedString {
    var rest = snippet.replace('\n', ' ')
    while (true) {
        val start = rest.indexOf('⟦')
        val end = rest.indexOf('⟧', start + 1)
        if (start < 0 || end < 0) {
            append(rest)
            break
        }
        append(rest.substring(0, start))
        withStyle(style) { append(rest.substring(start + 1, end)) }
        rest = rest.substring(end + 1)
    }
}

/** Highlights words of [text] that start with one of the query terms. */
private fun highlightTerms(text: String, query: String, style: SpanStyle): AnnotatedString {
    val terms = query.split(Regex("""[^\p{L}\p{N}]+""")).filter { it.isNotBlank() }.map { it.lowercase() }
    return buildAnnotatedString {
        append(text)
        Regex("""[\p{L}\p{N}]+""").findAll(text).forEach { word ->
            val lower = word.value.lowercase()
            val term = terms.firstOrNull { lower.startsWith(it) } ?: return@forEach
            addStyle(style, word.range.first, word.range.first + term.length)
        }
    }
}

/** "3 notes and 1 clip found". */
private fun resultsHeading(notes: Int, clips: Int): String {
    fun plural(n: Int, one: String, many: String) = "$n ${if (n == 1) one else many}"
    return when {
        clips == 0 -> "${plural(notes, "note", "notes")} found"
        notes == 0 -> "${plural(clips, "clip", "clips")} found"
        else -> "${plural(notes, "note", "notes")} and ${plural(clips, "clip", "clips")} found"
    }
}

/** How often a result matches ("3 matches"). */
@Composable
private fun MatchCount(count: Int) {
    Text(
        "$count matches",
        style = MaterialTheme.typography.labelMedium,
        color = MaterialTheme.colorScheme.onSecondaryContainer,
        modifier = Modifier
            .padding(start = 8.dp)
            .clip(CircleShape)
            .background(MaterialTheme.colorScheme.secondaryContainer)
            .padding(horizontal = 8.dp, vertical = 2.dp),
    )
}

/** A clipboard clip among the results: tap copies its text or previews its file. */
@Composable
private fun ClipRow(clip: Clip, found: TextMatch, onClick: () -> Unit) {
    val highlight = SpanStyle(
        background = MaterialTheme.colorScheme.primaryContainer,
        color = MaterialTheme.colorScheme.onPrimaryContainer,
        fontWeight = FontWeight.SemiBold,
    )
    Row(
        Modifier
            .fillMaxWidth()
            .clickable(onClick = onClick)
            .padding(horizontal = 20.dp, vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        Icon(
            if (clip.file != null) Icons.AutoMirrored.Outlined.InsertDriveFile else Icons.Outlined.ContentPaste,
            contentDescription = null,
            tint = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.size(24.dp),
        )
        Column(Modifier.weight(1f)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    markedSnippet(found.snippet, highlight),
                    style = MaterialTheme.typography.bodyLarge,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                if (found.count > 1u) MatchCount(found.count.toInt())
            }
            Text(
                if (clip.file != null) "File · tap to preview" else "Tap to copy",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}
