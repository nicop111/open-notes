package com.example.opennotes.ui.editor

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.FormatIndentDecrease
import androidx.compose.material.icons.automirrored.filled.FormatIndentIncrease
import androidx.compose.material.icons.automirrored.filled.FormatListBulleted
import androidx.compose.material.icons.automirrored.filled.OpenInNew
import androidx.compose.material.icons.filled.ArrowDownward
import androidx.compose.material.icons.filled.ArrowUpward
import androidx.compose.material.icons.filled.Checklist
import androidx.compose.material.icons.filled.Code
import androidx.compose.material.icons.filled.FormatBold
import androidx.compose.material.icons.filled.FormatClear
import androidx.compose.material.icons.filled.FormatItalic
import androidx.compose.material.icons.filled.FormatListNumbered
import androidx.compose.material.icons.filled.FormatQuote
import androidx.compose.material.icons.filled.FormatStrikethrough
import androidx.compose.material.icons.filled.FormatUnderlined
import androidx.compose.material.icons.filled.Functions
import androidx.compose.material.icons.filled.HorizontalRule
import androidx.compose.material.icons.filled.Link
import androidx.compose.material.icons.filled.Remove
import androidx.compose.material.icons.outlined.AttachFile
import androidx.compose.material.icons.outlined.Brush
import androidx.compose.material.icons.outlined.Description
import androidx.compose.material.icons.outlined.DocumentScanner
import androidx.compose.material.icons.outlined.Draw
import androidx.compose.material.icons.outlined.Image
import androidx.compose.material.icons.outlined.PhotoCamera
import androidx.compose.material.icons.outlined.Search
import androidx.compose.material.icons.outlined.TableChart
import androidx.compose.material.icons.outlined.TextFields
import androidx.compose.material3.AssistChip
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilledTonalIconToggleButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconToggleButton
import androidx.compose.material3.LocalMinimumInteractiveComponentSize
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.VerticalDivider
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.example.opennotes.core.model.BlockStyle
import com.example.opennotes.core.model.Mark
import com.example.opennotes.core.model.noteIdFromLink

/**
 * Bottom toolbar of the editor, shown above the keyboard. The "Aa" button expands a
 * formatting panel with paragraph styles, inline marks and list controls.
 */
@Composable
fun EditorToolbar(
    state: EditorState,
    showFormatting: Boolean,
    onToggleFormatting: () -> Unit,
    onPickImage: () -> Unit,
    onPickFile: () -> Unit,
    onScan: () -> Unit,
    onTakePhoto: () -> Unit,
    onDraw: () -> Unit,
    onLink: () -> Unit,
    onOpenLink: (String) -> Unit,
    findOpen: Boolean,
    onToggleFind: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Surface(color = MaterialTheme.colorScheme.surfaceContainer, modifier = modifier) {
        Column {
            val link = state.focusedField?.linkAtCursor()
            if (link != null) {
                Row(Modifier.padding(horizontal = 12.dp, vertical = 4.dp)) {
                    AssistChip(
                        onClick = { onOpenLink(link) },
                        label = {
                            Text(
                                if (noteIdFromLink(link) != null) "Open linked note" else link,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        },
                        leadingIcon = { Icon(Icons.AutoMirrored.Filled.OpenInNew, null) },
                    )
                }
            }
            AnimatedVisibility(visible = showFormatting) {
                FormattingPanel(state, onLink)
            }
            if (showFormatting) HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            Row(
                Modifier
                    .fillMaxWidth()
                    .height(56.dp)
                    .padding(horizontal = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceEvenly,
            ) {
                IconToggleButton(checked = showFormatting, onCheckedChange = { onToggleFormatting() }) {
                    Icon(Icons.Outlined.TextFields, "Formatting")
                }
                AttachMenu(onPickImage, onTakePhoto, onPickFile, onScan, onDivider = state::insertDivider)
                IconButton(onClick = onDraw) { Icon(Icons.Outlined.Draw, "Drawing") }
                IconToggleButton(checked = findOpen, onCheckedChange = { onToggleFind() }) {
                    Icon(Icons.Outlined.Search, if (findOpen) "Close find in note" else "Find in note")
                }
                // In a list item: move it (with its children) among its siblings.
                if (state.focusedTextBlock?.style?.isList == true) {
                    IconButton(onClick = { state.moveListItem(up = true) }, enabled = state.listMove(up = true) != null) {
                        Icon(Icons.Filled.ArrowUpward, "Move item up")
                    }
                    IconButton(onClick = { state.moveListItem(up = false) }, enabled = state.listMove(up = false) != null) {
                        Icon(Icons.Filled.ArrowDownward, "Move item down")
                    }
                }
            }
        }
    }
}

@Composable
private fun AttachMenu(
    onPickImage: () -> Unit,
    onTakePhoto: () -> Unit,
    onPickFile: () -> Unit,
    onScan: () -> Unit,
    onDivider: () -> Unit,
) {
    var open by remember { mutableStateOf(false) }
    androidx.compose.foundation.layout.Box {
        IconButton(onClick = { open = true }) { Icon(Icons.Outlined.AttachFile, "Attach") }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            DropdownMenuItem(
                text = { Text("Photo") },
                leadingIcon = { Icon(Icons.Outlined.Image, null) },
                onClick = { open = false; onPickImage() },
            )
            DropdownMenuItem(
                text = { Text("Take photo") },
                leadingIcon = { Icon(Icons.Outlined.PhotoCamera, null) },
                onClick = { open = false; onTakePhoto() },
            )
            DropdownMenuItem(
                text = { Text("Scan document") },
                leadingIcon = { Icon(Icons.Outlined.DocumentScanner, null) },
                onClick = { open = false; onScan() },
            )
            DropdownMenuItem(
                text = { Text("File") },
                leadingIcon = { Icon(Icons.Outlined.AttachFile, null) },
                onClick = { open = false; onPickFile() },
            )
            DropdownMenuItem(
                text = { Text("Divider line") },
                leadingIcon = { Icon(Icons.Filled.HorizontalRule, null) },
                onClick = { open = false; onDivider() },
            )
        }
    }
}

@Composable
private fun FormattingPanel(state: EditorState, onLink: () -> Unit) {
    val field = state.focusedField
    val enabled = state.canFormatText
    val paragraphs = state.canFormatParagraphs
    val style = state.targetStyle
    // Compact: no 48 dp minimum touch height for the chips and buttons of this panel.
    CompositionLocalProvider(LocalMinimumInteractiveComponentSize provides 40.dp) {
    Column(Modifier.padding(vertical = 4.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
        // Paragraph styles
        Row(
            Modifier
                .fillMaxWidth()
                .horizontalScroll(rememberScrollState())
                .padding(horizontal = 12.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            listOf(
                BlockStyle.Title to "Title",
                BlockStyle.Heading to "Heading",
                BlockStyle.Subheading to "Subheading",
                BlockStyle.Body to "Body",
                BlockStyle.Monospaced to "Monospaced",
            ).forEach { (style, label) ->
                FilterChip(
                    selected = state.targetStyle == style,
                    onClick = { state.setStyle(style) },
                    enabled = paragraphs,
                    label = { Text(label, style = MaterialTheme.typography.forBlock(style).let { MaterialTheme.typography.labelLarge.copy(fontWeight = it.fontWeight, fontFamily = it.fontFamily) }) },
                )
            }
        }
        // Inline marks
        Row(
            Modifier
                .fillMaxWidth()
                .horizontalScroll(rememberScrollState())
                .padding(horizontal = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            MarkButton(state, Mark.Bold, Icons.Filled.FormatBold, "Bold", enabled)
            MarkButton(state, Mark.Italic, Icons.Filled.FormatItalic, "Italic", enabled)
            MarkButton(state, Mark.Underline, Icons.Filled.FormatUnderlined, "Underline", enabled)
            MarkButton(state, Mark.Strikethrough, Icons.Filled.FormatStrikethrough, "Strikethrough", enabled)
            MarkButton(state, Mark.Highlight, Icons.Outlined.Brush, "Highlight", enabled)
            MarkButton(state, Mark.Code, Icons.Filled.Code, "Inline code", enabled)
            FilledTonalIconToggleButton(
                checked = field?.hasActiveMark(Mark.Link) == true,
                onCheckedChange = { onLink() },
                enabled = enabled && !state.selectionMode,
                modifier = Compact,
            ) { Icon(Icons.Filled.Link, "Link") }
            IconButton(onClick = state::requestNoteLink, enabled = enabled && !state.selectionMode, modifier = Compact) {
                Icon(Icons.Outlined.Description, "Link to note")
            }
            IconButton(onClick = state::requestFormula, enabled = enabled && !state.selectionMode, modifier = Compact) {
                Icon(Icons.Filled.Functions, "Formula")
            }
            IconButton(onClick = state::clearFormatting, enabled = enabled, modifier = Compact) {
                Icon(Icons.Filled.FormatClear, "Clear formatting")
            }
        }
        // Lists and indentation
        Row(
            Modifier
                .fillMaxWidth()
                .horizontalScroll(rememberScrollState())
                .padding(horizontal = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            StyleButton(state, style, paragraphs, BlockStyle.BulletList, Icons.AutoMirrored.Filled.FormatListBulleted, "Bulleted list")
            StyleButton(state, style, paragraphs, BlockStyle.DashedList, Icons.Filled.Remove, "Dashed list")
            StyleButton(state, style, paragraphs, BlockStyle.NumberedList, Icons.Filled.FormatListNumbered, "Numbered list")
            StyleButton(state, style, paragraphs, BlockStyle.Checklist, Icons.Filled.Checklist, "Checklist")
            StyleButton(state, style, paragraphs, BlockStyle.Quote, Icons.Filled.FormatQuote, "Block quote")
            VerticalDivider(Modifier.height(24.dp).padding(horizontal = 4.dp))
            Spacer(Modifier.width(4.dp))
            IconButton(onClick = { state.indent(-1) }, enabled = state.canOutdent, modifier = Compact) {
                Icon(Icons.AutoMirrored.Filled.FormatIndentDecrease, "Decrease indent")
            }
            IconButton(onClick = { state.indent(1) }, enabled = paragraphs, modifier = Compact) {
                Icon(Icons.AutoMirrored.Filled.FormatIndentIncrease, "Increase indent")
            }
            VerticalDivider(Modifier.height(24.dp).padding(horizontal = 4.dp))
            Spacer(Modifier.width(4.dp))
            IconButton(onClick = { state.insertTable() }, modifier = Compact) {
                Icon(Icons.Outlined.TableChart, "Insert table")
            }
        }
    }
    }
}

/** Buttons of the formatting panel: a bit smaller than the default 48 dp to save space. */
private val Compact = Modifier.size(40.dp)

@Composable
private fun MarkButton(state: EditorState, mark: Mark, icon: ImageVector, label: String, enabled: Boolean) {
    FilledTonalIconToggleButton(
        checked = state.isMarkActive(mark),
        onCheckedChange = { state.toggleMark(mark) },
        enabled = enabled,
        modifier = Compact,
    ) { Icon(icon, label) }
}

@Composable
private fun StyleButton(
    state: EditorState,
    current: BlockStyle?,
    enabled: Boolean,
    style: BlockStyle,
    icon: ImageVector,
    label: String,
) {
    FilledTonalIconToggleButton(
        checked = current == style,
        onCheckedChange = { state.setStyle(style) },
        enabled = enabled,
        modifier = Compact,
    ) { Icon(icon, label) }
}
