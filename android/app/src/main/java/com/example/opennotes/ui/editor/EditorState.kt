package com.example.opennotes.ui.editor

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.OffsetMapping
import androidx.compose.ui.text.input.TextFieldValue
import com.example.opennotes.core.model.BlockStyle
import com.example.opennotes.core.model.Mark
import com.example.opennotes.core.model.MarkSpec
import com.example.opennotes.core.model.noteLinkUrl
import com.example.opennotes.core.model.NoteDocument
import com.example.opennotes.core.model.RichText
import com.example.opennotes.core.model.TextBlock
import com.example.opennotes.core.text.Links
import com.example.opennotes.core.text.ListMove
import com.example.opennotes.core.text.listItemMoveByIndent
import com.example.opennotes.core.text.MarkdownShortcuts
import com.example.opennotes.core.text.hiddenByCollapse
import com.example.opennotes.ffi.SlashCommandInfo
import com.example.opennotes.ffi.slashQuery

/** Invisible character kept at the start of every paragraph field to detect backspace at its start. */
internal const val SENTINEL = '​'

/** A request to move focus into a field and place the cursor; [token] makes repeated requests distinct. */
data class FocusRequest(val field: RichFieldState, val selection: TextRange, val token: Int)

/**
 * Holds the blocks of the note being edited and implements all editing operations
 * (splitting/merging paragraphs, list behaviour, formatting, tables, undo/redo).
 */
class EditorState(
    document: NoteDocument,
    private val sortCheckedItems: () -> Boolean = { false },
    private val cleanLinks: () -> Boolean = { false },
) {
    val blocks = mutableStateListOf<EditorBlock>()

    /** The note's own "sort checked items" choice; `null` follows the setting. */
    var noteSortChecked by mutableStateOf<Boolean?>(null)
        private set

    /** The field that currently has focus, used by the formatting toolbar. */
    var focusedField by mutableStateOf<RichFieldState?>(null)
        private set

    var focusRequest by mutableStateOf<FocusRequest?>(null)
        private set
    private var focusToken = 0

    /** Changes whenever the document content changes; observed for autosave and undo. */
    var contentVersion by mutableIntStateOf(0)
        private set

    private val history = EditorHistory()
    private var recordedVersion by mutableIntStateOf(0)

    /** Content changed since the last undo step was recorded. */
    val hasUnrecordedChanges: Boolean get() = contentVersion != recordedVersion
    var canUndo by mutableStateOf(false)
        private set
    var canRedo by mutableStateOf(false)
        private set

    init {
        load(document)
        history.reset(document)
    }

    private fun load(document: NoteDocument) {
        noteSortChecked = document.sortChecked
        blocks.clear()
        val loaded = document.blocks.map(EditorBlock::from)
        blocks.addAll(loaded.ifEmpty { listOf(TextEditorBlock(style = BlockStyle.Title)) })
        ensureTrailingParagraph()
    }

    fun toDocument(): NoteDocument = NoteDocument(blocks = blocks.map { it.toBlock() }, sortChecked = noteSortChecked)

    // region Focus

    fun onFocusChanged(field: RichFieldState, focused: Boolean) {
        field.isFocused = focused
        if (focused) focusedField = field
        else if (focusedField === field) focusedField = null
    }

    fun requestFocus(field: RichFieldState, selection: TextRange = TextRange(field.rich.length)) {
        field.selection = selection
        focusRequest = FocusRequest(field, selection, ++focusToken)
    }

    fun focusEnd() {
        val last = blocks.lastOrNull { it is TextEditorBlock } as? TextEditorBlock ?: return
        requestFocus(last.field)
    }

    val focusedBlock: EditorBlock?
        get() {
            val field = focusedField ?: return null
            return blocks.firstOrNull { block ->
                when (block) {
                    is TextEditorBlock -> block.field === field
                    is TableEditorBlock -> block.position(field) != null
                    else -> false
                }
            }
        }

    val focusedTextBlock: TextEditorBlock? get() = focusedBlock as? TextEditorBlock

    // endregion

    // region Text input

    /** Value shown by the text field of a paragraph: sentinel + text. */
    fun displayValue(block: TextEditorBlock): TextFieldValue {
        val field = block.field
        return TextFieldValue(
            text = SENTINEL + field.rich.text,
            selection = TextRange(field.selection.start + 1, field.selection.end + 1),
            composition = field.safeComposition?.let { TextRange(it.start + 1, it.end + 1) },
        )
    }

    fun onParagraphValueChange(block: TextEditorBlock, value: TextFieldValue) {
        paragraphValueChange(block, value)
        updateSlash(block)
    }

    // region Slash menu

    /** The slash menu (core `slash`) for [block]: its line is "/" + [query] with the cursor at the end. */
    data class SlashRequest(val block: TextEditorBlock, val query: String)

    var slashRequest by mutableStateOf<SlashRequest?>(null)
        private set

    /** The line text the menu was closed on (it stays closed until the text changes). */
    private var slashDismissed: Pair<TextEditorBlock, String>? = null

    private fun updateSlash(block: TextEditorBlock) {
        val field = block.field
        val text = field.rich.text
        val query = if (field.selection.collapsed && field.selection.end == text.length && !selectionMode) {
            slashQuery(text)
        } else {
            null
        }
        if (query == null) slashDismissed = null
        slashRequest = when {
            query == null || block !in blocks -> null
            slashDismissed?.let { it.first === block && it.second == text } == true -> null
            else -> SlashRequest(block, query)
        }
    }

    /** Closes the menu for this line (the typed text stays). */
    fun dismissSlash() {
        slashRequest?.let { slashDismissed = it.block to it.block.field.rich.text }
        slashRequest = null
    }

    /**
     * Removes the typed "/query" and applies [command]: a style, a divider, a table or the formula
     * dialog here; image, file, drawing and link are returned (by id) for the screen to start.
     */
    fun applySlash(command: SlashCommandInfo): String? {
        val request = slashRequest ?: return null
        slashRequest = null
        val block = request.block
        val field = block.field
        field.rich = field.rich.replace(0, field.rich.length, "", typingMarks = emptySet())
        requestFocus(field, TextRange(0))
        val style = command.style?.let { wire -> BlockStyle.entries.firstOrNull { it.wireName == wire } }
        if (style != null) {
            block.style = style
            if (!style.isList && style != BlockStyle.Quote) block.indent = 0
            changed()
            return null
        }
        changed()
        when (command.id) {
            "divider" -> insertDivider()
            "table" -> insertTable()
            "formula" -> requestFormula()
            else -> return command.id
        }
        return null
    }

    // endregion

    private fun paragraphValueChange(block: TextEditorBlock, value: TextFieldValue) {
        val field = block.field
        if (!value.text.startsWith(SENTINEL)) {
            // The sentinel was deleted: backspace at the start of the paragraph.
            val rest = value.text.replace(SENTINEL.toString(), "")
            if (rest == field.rich.text) {
                backspaceAtStart(block)
            } else {
                // The selection included the sentinel and was replaced (e.g. select all + type).
                field.rich = field.rich.withText(rest, field.typingMarks)
                field.typingMarks = null
                field.selection = TextRange((value.selection.end).coerceIn(0, rest.length))
                field.composition = null
                changed()
            }
            return
        }
        val text = value.text.substring(1).replace(SENTINEL.toString(), "")
        val selection = TextRange((value.selection.start - 1).coerceAtLeast(0), (value.selection.end - 1).coerceAtLeast(0))
        val composition = value.composition?.let { TextRange((it.start - 1).coerceAtLeast(0), (it.end - 1).coerceAtLeast(0)) }

        if (text == field.rich.text) {
            if (selection != field.selection) field.typingMarks = null
            field.selection = snapOutOfFormulas(field, selection)
            field.composition = composition
            return
        }

        if ('\n' in text) {
            handleNewlines(block, text, selection)
            return
        }

        val previousLength = field.rich.length
        val pasted = cleanPastedLinks(field.rich.text, text, selection)
        if (pasted != null) {
            applyEdit(field, pasted.first, pasted.second, null)
        } else {
            applyEdit(field, text, selection, composition)
        }
        applyShortcut(block)
        detectNoteLinkTrigger(field, previousLength)
        detectMentionTrigger(field, previousLength)
        changed()
    }

    /**
     * "Cleanup links": when more than one character arrives at once (a paste) and holds a web
     * address, its tracking parameters go. Returns the new text and selection, or null.
     */
    private fun cleanPastedLinks(old: String, new: String, selection: TextRange): Pair<String, TextRange>? {
        if (!cleanLinks()) return null
        val prefix = old.commonPrefixWith(new).length
        val suffix = old.substring(prefix).commonSuffixWith(new.substring(prefix)).length
        val inserted = new.substring(prefix, new.length - suffix)
        if (inserted.length < 2) return null
        val cleaned = Links.cleanText(inserted)
        if (cleaned == inserted) return null
        val delta = cleaned.length - inserted.length
        val insertedEnd = prefix + inserted.length
        fun shift(i: Int) = if (i >= insertedEnd) i + delta else i.coerceAtMost(prefix + cleaned.length)
        return new.substring(0, prefix) + cleaned + new.substring(insertedEnd) to TextRange(shift(selection.start), shift(selection.end))
    }

    /** Typing ">>" asks the UI to pick a note to link to (like Apple Notes). */
    private fun detectNoteLinkTrigger(field: RichFieldState, previousLength: Int) {
        val cursor = field.selection.end
        if (!field.selection.collapsed || field.rich.length != previousLength + 1 || cursor < 2) return
        if (field.rich.text.substring(cursor - 2, cursor) == ">>") {
            noteLinkRequest = NoteLinkRequest(field, cursor - 2, cursor)
        }
    }

    /** "@" typed at the start of a word: ask the UI to pick a person to mention. */
    private fun detectMentionTrigger(field: RichFieldState, previousLength: Int) {
        val cursor = field.selection.end
        if (!field.selection.collapsed || field.rich.length != previousLength + 1 || cursor < 1) return
        val text = field.rich.text
        if (text[cursor - 1] == '@' && (cursor == 1 || text[cursor - 2].isWhitespace())) {
            mentionRequest = NoteLinkRequest(field, cursor - 1, cursor)
        }
    }

    var mentionRequest by mutableStateOf<NoteLinkRequest?>(null)

    fun insertMention(request: NoteLinkRequest, name: String) {
        mentionRequest = null
        val field = request.field
        val label = "@$name"
        field.rich = field.rich.replace(request.start, request.end, "$label ", typingMarks = emptySet())
            .addMark(request.start, request.start + label.length, MarkSpec(Mark.Mention, name))
        requestFocus(field, TextRange(request.start + label.length + 1))
        changed()
    }

    /** Pending "link to note" request; [start]..[end] is the text to replace (the ">>"), or the selection. */
    data class NoteLinkRequest(val field: RichFieldState, val start: Int, val end: Int, val replaceText: Boolean = true)

    var noteLinkRequest by mutableStateOf<NoteLinkRequest?>(null)

    /** Opens the note picker for the focused field, linking the selection if there is one. */
    fun requestNoteLink() {
        val field = focusedField ?: return
        val sel = field.selection
        noteLinkRequest = NoteLinkRequest(field, sel.min, sel.max, replaceText = sel.collapsed)
    }

    fun insertNoteLink(request: NoteLinkRequest, noteId: String, title: String) {
        noteLinkRequest = null
        val field = request.field
        val url = noteLinkUrl(noteId)
        if (request.replaceText) {
            val label = title.ifBlank { "Untitled note" }
            field.rich = field.rich.replace(request.start, request.end, label, typingMarks = emptySet())
                .addMark(request.start, request.start + label.length, MarkSpec(Mark.Link, url))
            requestFocus(field, TextRange(request.start + label.length))
            field.typingMarks = emptySet()
        } else {
            field.rich = field.rich.addMark(request.start, request.end, MarkSpec(Mark.Link, url))
        }
        changed()
    }

    fun onCellValueChange(table: TableEditorBlock, field: RichFieldState, value: TextFieldValue) {
        val newline = value.text.indexOf('\n')
        if (newline >= 0 && value.text.length == field.rich.length + 1) {
            // Return moves to the cell below (like Apple Notes) instead of adding a line break.
            onCellValueChange(table, field, TextFieldValue(value.text.removeRange(newline, newline + 1), TextRange(newline)))
            cellBelow(table, field)
            return
        }
        if (value.text == field.rich.text) {
            if (value.selection != field.selection) field.typingMarks = null
            field.selection = snapOutOfFormulas(field, value.selection)
            field.composition = value.composition
            return
        }
        applyEdit(field, value.text, value.selection, value.composition)
        changed()
    }

    /**
     * Applies a text change from the text field. Formulas change only as a whole (see
     * [RichText.withText]); when that makes the text differ from what the field sent, the cursor
     * keeps its distance from the end and the composition is dropped.
     */
    private fun applyEdit(field: RichFieldState, text: String, selection: TextRange, composition: TextRange?) {
        field.rich = field.rich.withText(text, field.typingMarks, cursor = selection.min)
        field.typingMarks = null
        if (field.rich.text == text) {
            field.selection = selection
            field.composition = composition
        } else {
            field.selection = TextRange((field.rich.length - (text.length - selection.end)).coerceIn(0, field.rich.length))
            field.composition = null
        }
    }

    /** The cursor never stays inside a formula: it moves to the edge in the direction it moved. */
    private fun snapOutOfFormulas(field: RichFieldState, selection: TextRange): TextRange {
        if (!selection.collapsed) return selection
        val forward = selection.end >= field.selection.end
        return TextRange(field.rich.snapOutOfFormula(selection.end, forward))
    }


    private fun applyShortcut(block: TextEditorBlock) {
        if (block.style != BlockStyle.Body) return
        val field = block.field
        val (length, style) = MarkdownShortcuts.match(field.rich.text) ?: return
        if (field.selection.start != length) return
        field.rich = field.rich.replace(0, length, "")
        field.selection = TextRange(0)
        field.composition = null
        block.style = style
    }

    /** Enter key or pasted text containing line breaks. */
    private fun handleNewlines(block: TextEditorBlock, text: String, selection: TextRange) {
        val field = block.field
        val previousText = field.rich.text
        // Enter on an empty list item / quote leaves the list instead of adding an item.
        if (text == "\n" && previousText.isEmpty() && block.style != BlockStyle.Body) {
            if (block.indent > 0) block.indent -= 1
            else block.style = BlockStyle.Body
            field.composition = null
            changed()
            return
        }

        val updated = field.rich.withText(text, field.typingMarks)
        field.typingMarks = null
        val pieces = mutableListOf<RichText>()
        var start = 0
        updated.text.forEachIndexed { i, c ->
            if (c == '\n') {
                pieces += updated.subText(start, i)
                start = i + 1
            }
        }
        pieces += updated.subText(start)

        // The cursor ends up after the inserted text: count newlines before it.
        val cursor = selection.end.coerceIn(0, updated.length)
        val pieceIndex = updated.text.substring(0, cursor).count { it == '\n' }
        val offsetInPiece = cursor - (updated.text.lastIndexOf('\n', cursor - 1) + 1)

        field.rich = pieces.first()
        field.composition = null
        val nextStyle = when {
            block.style.continuesOnEnter -> block.style
            else -> BlockStyle.Body
        }
        var index = blocks.indexOf(block)
        if (block.collapsed) {
            // Insert after the collapsed section instead of inside it.
            val hidden = hiddenByCollapse(blocks.map { it.toBlock() })
            while (index + 1 < blocks.size && hidden[index + 1]) index++
        }
        val created = pieces.drop(1).map { piece ->
            TextEditorBlock(style = nextStyle, indent = if (nextStyle == block.style) block.indent else 0, field = RichFieldState(piece))
        }
        blocks.addAll(index + 1, created)
        val target = if (pieceIndex == 0) block else created[pieceIndex - 1]
        requestFocus(target.field, TextRange(offsetInPiece))
        changed()
    }

    private fun backspaceAtStart(block: TextEditorBlock) {
        val field = block.field
        when {
            block.indent > 0 -> block.indent -= 1
            block.style.isList || block.style == BlockStyle.Quote || block.style == BlockStyle.Monospaced -> block.style = BlockStyle.Body
            else -> {
                val index = blocks.indexOf(block)
                val previous = blocks.getOrNull(index - 1)
                when (previous) {
                    null -> {}
                    is TextEditorBlock -> {
                        val joinAt = previous.field.rich.length
                        previous.field.rich = previous.field.rich + field.rich
                        blocks.removeAt(index)
                        if (focusedField === field) focusedField = null
                        requestFocus(previous.field, TextRange(joinAt))
                    }
                    is TableEditorBlock -> {
                        if (field.rich.text.isEmpty() && index != blocks.lastIndex) blocks.removeAt(index)
                        val lastRow = previous.rows.lastOrNull()
                        lastRow?.cells?.lastOrNull()?.let { requestFocus(it) }
                    }
                    else -> blocks.removeAt(index - 1)
                }
            }
        }
        // Re-render the sentinel and keep the cursor at the start.
        field.selection = TextRange(0)
        field.composition = null
        changed()
    }

    // endregion

    // region Formulas

    /** Pending formula dialog for `[start, end)` of [field]: a new formula replacing it, or the formula there. */
    data class FormulaRequest(val field: RichFieldState, val start: Int, val end: Int, val source: String, val existing: Boolean)

    var formulaRequest by mutableStateOf<FormulaRequest?>(null)

    /** Opens the formula dialog at the cursor; selected text becomes the source, a selected formula is edited. */
    fun requestFormula() {
        val field = focusedField ?: return
        val sel = field.selection
        val formula = field.rich.spans.firstOrNull {
            it.mark == Mark.Math && !sel.collapsed && it.start <= sel.min && it.end >= sel.max
        }
        formulaRequest = if (formula != null) {
            FormulaRequest(field, formula.start, formula.end, field.rich.text.substring(formula.start, formula.end), existing = true)
        } else {
            val selected = field.rich.text.substring(sel.min, sel.max).takeIf { '\n' !in it }.orEmpty()
            FormulaRequest(field, sel.min, sel.max, selected, existing = false)
        }
    }

    /** A formula was tapped. */
    fun editFormula(field: RichFieldState, start: Int, end: Int) {
        if (selectionMode || end > field.rich.length) return
        formulaRequest = FormulaRequest(field, start, end, field.rich.text.substring(start, end), existing = true)
    }

    fun applyFormula(request: FormulaRequest, source: String) {
        formulaRequest = null
        val field = request.field
        if (request.end > field.rich.length) return
        field.rich = field.rich.withFormula(request.start, request.end, source)
        field.typingMarks = null
        field.composition = null
        requestFocus(field, TextRange(request.start + source.length))
        changed()
    }

    fun removeFormula(request: FormulaRequest) {
        formulaRequest = null
        val field = request.field
        if (request.end > field.rich.length) return
        field.rich = field.rich.replace(request.start, request.end, "", typingMarks = emptySet())
        field.composition = null
        requestFocus(field, TextRange(request.start))
        changed()
    }

    // endregion


    /** Applies a paragraph style to the focused paragraph; applying a list style again removes it. */
    // region Selection across paragraphs

    /** A caret position in a paragraph, in [RichText] coordinates. */
    data class TextPosition(val blockId: String, val offset: Int)

    var selectionMode by mutableStateOf(false)
        private set

    /** Paragraphs touched by the selection; paragraph styles apply to these. */
    var selectedIds by mutableStateOf(emptySet<String>())
        private set

    /**
     * Character range selected by dragging, possibly spanning several paragraphs
     * (anchor, focus – not ordered). null means whole paragraphs are selected ([selectedIds]).
     */
    var textRange by mutableStateOf<Pair<TextPosition, TextPosition>?>(null)
        private set

    val selectedTextBlocks: List<TextEditorBlock>
        get() = blocks.filterIsInstance<TextEditorBlock>().filter { it.id in selectedIds }

    fun startSelection() {
        selectionMode = true
        textRange = null
        selectedIds = setOfNotNull(focusedTextBlock?.id)
    }

    fun endSelection() {
        selectionMode = false
        textRange = null
        selectedIds = emptySet()
    }

    fun toggleSelected(block: TextEditorBlock) {
        if (textRange != null) {
            textRange = null
            selectedIds = emptySet()
        }
        selectedIds = if (block.id in selectedIds) selectedIds - block.id else selectedIds + block.id
    }

    fun selectAll() {
        textRange = null
        selectedIds = blocks.filterIsInstance<TextEditorBlock>().map { it.id }.toSet()
    }

    private val textBlocks: List<TextEditorBlock> get() = blocks.filterIsInstance<TextEditorBlock>()

    /** Selects the characters between two positions, across paragraphs. */
    fun selectText(anchor: TextPosition, focus: TextPosition) {
        val texts = textBlocks
        val a = texts.indexOfFirst { it.id == anchor.blockId }
        val b = texts.indexOfFirst { it.id == focus.blockId }
        if (a < 0 || b < 0) return
        textRange = anchor to focus
        selectedIds = texts.subList(minOf(a, b), maxOf(a, b) + 1).map { it.id }.toSet()
    }

    /** The selected `[start, end)` part of each selected paragraph. */
    fun selectedRanges(): List<Pair<TextEditorBlock, IntRange>> {
        val range = textRange ?: return selectedTextBlocks.map { it to (0 until it.field.rich.length) }
        val texts = textBlocks
        val ia = texts.indexOfFirst { it.id == range.first.blockId }
        val ib = texts.indexOfFirst { it.id == range.second.blockId }
        if (ia < 0 || ib < 0) return emptyList()
        val (start, end) = if (ia < ib || (ia == ib && range.first.offset <= range.second.offset)) {
            range.first to range.second
        } else {
            range.second to range.first
        }
        val i = minOf(ia, ib)
        val j = maxOf(ia, ib)
        return (i..j).map { k ->
            val block = texts[k]
            val len = block.field.rich.length
            val from = if (k == i) start.offset.coerceIn(0, len) else 0
            val to = if (k == j) end.offset.coerceIn(0, len) else len
            block to (from until maxOf(from, to))
        }
    }

    /** Highlighted characters of [blockId] while a text range is selected. */
    fun selectionHighlight(blockId: String): IntRange? =
        if (textRange == null) null else selectedRanges().firstOrNull { it.first.id == blockId }?.second?.takeIf { !it.isEmpty() }

    // Geometry reported by the paragraph fields, used to map touches to text positions.
    /** Top..bottom of each paragraph in root coordinates (lookups take column coordinates). */
    internal val paragraphBounds = HashMap<String, ClosedFloatingPointRange<Float>>()
    internal val textLayouts = HashMap<String, TextLayoutResult>()
    /** Layout offsets → text offsets of each paragraph (formulas are one character in the layout). */
    internal val offsetMappings = HashMap<String, OffsetMapping>()
    internal val fieldOrigins = HashMap<String, Offset>()
    internal var columnOrigin = Offset.Zero
    private var dragAnchor: TextPosition? = null

    internal fun forgetParagraph(id: String) {
        paragraphBounds.remove(id)
        textLayouts.remove(id)
        offsetMappings.remove(id)
        fieldOrigins.remove(id)
    }

    internal fun paragraphAt(columnY: Float): String? {
        val y = columnY + columnOrigin.y
        val texts = textBlocks.filter { it.id in paragraphBounds }
        return texts.firstOrNull { y in paragraphBounds.getValue(it.id) }?.id
            ?: texts.minByOrNull { b ->
                paragraphBounds.getValue(b.id).let { minOf(kotlin.math.abs(y - it.start), kotlin.math.abs(y - it.endInclusive)) }
            }?.id
    }

    /** The text paragraph whose area contains [y] (no nearest-paragraph fallback, unlike [paragraphAt]). */
    internal fun textParagraphAt(columnY: Float): String? {
        val y = columnY + columnOrigin.y
        return textBlocks.firstOrNull { b -> paragraphBounds[b.id]?.let { y in it } == true }?.id
    }

    /** Bounds of the editor's visible area in root coordinates (for scrolling while a handle is dragged). */
    internal var viewportInRoot: Rect? = null

    /** The caret of [position] in editor column coordinates: x, and the top and bottom of its line. */
    internal fun caretAt(position: TextPosition): Rect? {
        val layout = textLayouts[position.blockId] ?: return null
        val origin = fieldOrigins[position.blockId] ?: return null
        val mapping = offsetMappings[position.blockId] ?: OffsetMapping.Identity
        val displayed = mapping.originalToTransformed(position.offset + 1) // plus the sentinel
            .coerceIn(0, layout.layoutInput.text.length)
        return layout.getCursorRect(displayed).translate(origin - columnOrigin)
    }

    /** Start and end of the selected text, in document order. */
    fun orderedTextRange(): Pair<TextPosition, TextPosition>? {
        val range = textRange ?: return null
        val texts = textBlocks
        val ia = texts.indexOfFirst { it.id == range.first.blockId }
        val ib = texts.indexOfFirst { it.id == range.second.blockId }
        return if (ia < ib || (ia == ib && range.first.offset <= range.second.offset)) range else range.second to range.first
    }

    /** Dragging a selection handle: [fixed] is the other end of the selection, which stays. */
    fun startHandleDrag(fixed: TextPosition) {
        dragAnchor = fixed
        dragWord = null
    }

    /** A tap while text is selected ends the selection and puts the cursor where the finger was. */
    fun endSelectionAt(point: Offset) {
        val position = textParagraphAt(point.y)?.let { hitTest(point) }
        endSelection()
        val block = position?.let { p -> textBlocks.firstOrNull { it.id == p.blockId } } ?: return
        requestFocus(block.field, TextRange(position.offset))
    }

    /** Text position under [point] (in editor column coordinates). */
    private fun hitTest(point: Offset): TextPosition? {
        val id = paragraphAt(point.y) ?: return null
        val block = textBlocks.firstOrNull { it.id == id } ?: return null
        val layout = textLayouts[id]
        val origin = fieldOrigins[id]
        val offset = if (layout == null || origin == null) 0
        else {
            val displayed = layout.getOffsetForPosition(point + columnOrigin - origin)
            (offsetMappings[id] ?: OffsetMapping.Identity).transformedToOriginal(displayed) - 1 // minus the sentinel
        }
        return TextPosition(id, offset.coerceIn(0, block.field.rich.length))
    }

    /** Long press selects the word under the finger; dragging extends the selection across paragraphs. */
    fun startDragSelection(point: Offset) {
        val position = hitTest(point) ?: return
        val text = textBlocks.first { it.id == position.blockId }.field.rich.text
        var start = position.offset
        var end = position.offset
        while (start > 0 && text[start - 1].isLetterOrDigit()) start--
        while (end < text.length && text[end].isLetterOrDigit()) end++
        dragAnchor = TextPosition(position.blockId, start)
        dragWord = Triple(position.blockId, start, end)
        selectText(TextPosition(position.blockId, start), TextPosition(position.blockId, end))
    }

    /** The long-pressed word (paragraph, start, end): a drag that starts on it keeps it selected. */
    private var dragWord: Triple<String, Int, Int>? = null

    /**
     * A long-press drag that started while typing left its paragraph: switch to selection mode
     * and select from the long-pressed word to the current position.
     */
    fun beginSelectionFromTyping(start: Offset, current: Offset) {
        // Drop the text field's own selection (and with it its copy/paste popup).
        for (block in textBlocks) block.field.selection = TextRange(block.field.selection.min)
        startSelection()
        startDragSelection(start)
        dragSelectionTo(current)
    }

    fun dragSelectionTo(point: Offset) {
        val anchor = dragAnchor ?: return
        val focus = hitTest(point) ?: return
        val word = dragWord
        if (word == null) {
            selectText(anchor, focus)
            return
        }
        val (id, start, end) = word
        val texts = textBlocks
        val wordIndex = texts.indexOfFirst { it.id == id }
        val focusIndex = texts.indexOfFirst { it.id == focus.blockId }
        val before = focusIndex < wordIndex || (focusIndex == wordIndex && focus.offset < start)
        val after = focusIndex > wordIndex || (focusIndex == wordIndex && focus.offset > end)
        when {
            before -> selectText(TextPosition(id, end), focus)
            after -> selectText(TextPosition(id, start), focus)
            else -> selectText(TextPosition(id, start), TextPosition(id, end))
        }
    }

    fun selectedPlainText(): String = selectedRanges().joinToString("\n") { (block, range) ->
        block.field.rich.text.substring(range.first, range.last + 1)
    }

    fun deleteSelected() {
        if (textRange == null) {
            val ids = selectedIds
            blocks.removeAll { it.id in ids }
        } else {
            val ranges = selectedRanges()
            if (ranges.isNotEmpty()) {
                val (first, firstRange) = ranges.first()
                val (last, lastRange) = ranges.last()
                val firstIndex = blocks.indexOf(first)
                val lastIndex = blocks.indexOf(last)
                val onlyText = blocks.subList(firstIndex, lastIndex + 1).all { it is TextEditorBlock }
                if (first === last) {
                    first.field.rich = first.field.rich.replace(firstRange.first, firstRange.last + 1, "")
                } else if (onlyText) {
                    // Like deleting a selection in any text editor: the remainders are joined.
                    first.field.rich = first.field.rich.subText(0, firstRange.first) + last.field.rich.subText(lastRange.last + 1)
                    blocks.removeAll(blocks.subList(firstIndex + 1, lastIndex + 1).toList())
                } else {
                    first.field.rich = first.field.rich.subText(0, firstRange.first)
                    last.field.rich = last.field.rich.subText(lastRange.last + 1)
                    val middle = ranges.drop(1).dropLast(1).map { it.first.id }.toSet()
                    blocks.removeAll { it.id in middle }
                }
            }
        }
        if (blocks.none { it is TextEditorBlock }) blocks.add(TextEditorBlock(style = BlockStyle.Title))
        ensureTrailingParagraph()
        endSelection()
        changed()
    }

    /** Paragraphs that paragraph-level formatting applies to. */
    private val formatTargets: List<TextEditorBlock>
        get() = if (selectionMode) selectedTextBlocks else listOfNotNull(focusedTextBlock)

    /** The style shared by all target paragraphs, if any. */
    val targetStyle: BlockStyle?
        get() = formatTargets.map { it.style }.distinct().singleOrNull()

    val canFormatParagraphs: Boolean get() = formatTargets.isNotEmpty()
    val canFormatText: Boolean get() = if (selectionMode) selectedIds.isNotEmpty() else focusedField != null
    val canOutdent: Boolean get() = formatTargets.any { it.indent > 0 }

    private fun nonEmptySelectedRanges() = selectedRanges().filter { !it.second.isEmpty() }

    fun isMarkActive(mark: Mark): Boolean =
        if (selectionMode) {
            val ranges = nonEmptySelectedRanges()
            ranges.isNotEmpty() && ranges.all { (b, r) -> b.field.rich.hasMark(r.first, r.last + 1, mark) }
        } else {
            focusedField?.hasActiveMark(mark) == true
        }

    // endregion

    // region Formatting

    /** Applies a paragraph style; applying the style all targets already have reverts them to Body. */
    fun setStyle(style: BlockStyle) {
        val targets = formatTargets
        if (targets.isEmpty()) return
        val newStyle = if (targets.all { it.style == style } && style != BlockStyle.Body) BlockStyle.Body else style
        for (block in targets) {
            block.style = newStyle
            if (!newStyle.isList && newStyle != BlockStyle.Quote) block.indent = 0
        }
        changed()
    }

    // region Moving list items

    /** How the focused list item would move ([up] or down), or null if it can't. */
    fun listMove(up: Boolean): ListMove? {
        val block = focusedTextBlock ?: return null
        if (!block.style.isList) return null
        val indents = blocks.map { b -> (b as? TextEditorBlock)?.takeIf { it.style.isList }?.indent }
        return listItemMoveByIndent(indents, blocks.indexOf(block), up)
    }

    /**
     * Swaps the focused list item, children included, with its previous or next sibling
     * (spec/FORMAT.md, "Moving list items"). The cursor stays where it was in the moved item.
     */
    fun moveListItem(up: Boolean) {
        val block = focusedTextBlock ?: return
        val move = listMove(up) ?: return
        val selection = block.field.selection
        val moved = blocks.subList(move.start, move.end).toList()
        blocks.removeRange(move.start, move.end)
        blocks.addAll(move.to, moved)
        requestFocus(block.field, selection)
        changed()
    }

    // endregion

    fun indent(delta: Int) {
        val targets = formatTargets
        if (targets.isEmpty()) return
        for (block in targets) block.indent = (block.indent + delta).coerceIn(0, TextBlock.MAX_INDENT)
        changed()
    }

    fun toggleMark(mark: Mark, value: String? = null) {
        if (selectionMode) {
            val remove = isMarkActive(mark)
            for ((block, range) in nonEmptySelectedRanges()) {
                val rich = block.field.rich
                block.field.rich = if (remove) rich.removeMark(range.first, range.last + 1, mark)
                else rich.addMark(range.first, range.last + 1, MarkSpec(mark, value))
            }
            changed()
            return
        }
        val field = focusedField ?: return
        val before = field.rich
        field.toggleMark(mark, value)
        if (field.rich != before) changed()
    }

    fun setLink(url: String?) {
        val field = focusedField ?: return
        field.setLink(url)
        changed()
    }

    fun clearFormatting() {
        if (selectionMode) {
            for ((block, range) in nonEmptySelectedRanges()) {
                block.field.rich = block.field.rich.clearFormatting(range.first, range.last + 1)
            }
            changed()
            return
        }
        val field = focusedField ?: return
        field.clearFormatting()
        changed()
    }

    fun toggleCollapsed(block: TextEditorBlock) {
        block.collapsed = !block.collapsed
        // Don't leave the cursor inside a section that just disappeared.
        if (block.collapsed) requestFocus(block.field)
        changed()
    }

    fun toggleChecked(block: TextEditorBlock) {
        block.checked = !block.checked
        if (sortsChecked()) sortChecklistGroup(block)
        changed()
    }

    private fun sortsChecked() = noteSortChecked ?: sortCheckedItems()

    /** Changes the note's own choice; turning sorting on sorts its checklists right away. */
    fun chooseSortChecked(sort: Boolean?) {
        if (sort == noteSortChecked) return
        noteSortChecked = sort
        if (sortsChecked()) {
            var previous: EditorBlock? = null
            for (block in blocks.toList()) {
                val item = block is TextEditorBlock && block.style == BlockStyle.Checklist
                val previousItem = previous is TextEditorBlock && previous.style == BlockStyle.Checklist
                if (item && !previousItem) sortChecklistGroup(block as TextEditorBlock)
                previous = block
            }
        }
        changed()
    }

    /** Moves checked items to the end of the contiguous checklist the block belongs to. */
    private fun sortChecklistGroup(block: TextEditorBlock) {
        val index = blocks.indexOf(block)
        fun isItem(b: EditorBlock?) = b is TextEditorBlock && b.style == BlockStyle.Checklist
        var start = index
        while (isItem(blocks.getOrNull(start - 1))) start--
        var end = index
        while (isItem(blocks.getOrNull(end + 1))) end++
        val group = blocks.subList(start, end + 1).map { it as TextEditorBlock }
        val sorted = group.filter { !it.checked } + group.filter { it.checked }
        if (sorted == group) return
        for (i in sorted.indices) blocks[start + i] = sorted[i]
    }

    fun toggleChecklist() {
        val block = focusedTextBlock
        if (block == null) {
            // Nothing focused: append a new checklist item at the end.
            val last = blocks.lastOrNull() as? TextEditorBlock
            val target = if (last != null && last.field.rich.text.isEmpty()) last
            else TextEditorBlock().also { blocks.add(it) }
            target.style = BlockStyle.Checklist
            requestFocus(target.field)
            changed()
            return
        }
        setStyle(BlockStyle.Checklist)
    }

    // endregion

    // region Inserting blocks

    /** Inserts [newBlock] after the focused paragraph, splitting it at the cursor if needed. */
    fun insertBlock(newBlock: EditorBlock) {
        val anchor = focusedBlock
        val index: Int
        if (anchor is TextEditorBlock) {
            val field = anchor.field
            val cursor = field.selection.end
            val i = blocks.indexOf(anchor)
            if (field.rich.text.isEmpty() && anchor.style != BlockStyle.Title) {
                blocks.removeAt(i)
                index = i
            } else if (cursor < field.rich.length && cursor > 0) {
                val (left, right) = field.rich.splitAt(cursor)
                field.rich = left
                blocks.add(i + 1, TextEditorBlock(style = anchor.style, indent = anchor.indent, field = RichFieldState(right)))
                index = i + 1
            } else if (cursor == 0 && field.rich.length > 0) {
                index = i
            } else {
                index = i + 1
            }
        } else if (anchor != null) {
            index = blocks.indexOf(anchor) + 1
        } else {
            val last = blocks.lastOrNull()
            index = if (last is TextEditorBlock && last.field.rich.text.isEmpty() && blocks.size > 1) {
                blocks.removeAt(blocks.lastIndex)
                blocks.size
            } else {
                blocks.size
            }
        }
        blocks.add(index, newBlock)
        ensureTrailingParagraph()
        when (newBlock) {
            is TableEditorBlock -> newBlock.cell(0, 0)?.let { requestFocus(it) }
            else -> (blocks.getOrNull(index + 1) as? TextEditorBlock)?.let { requestFocus(it.field, TextRange(0)) }
        }
        changed()
    }

    fun insertTable(rows: Int = 3, columns: Int = 3) {
        insertBlock(
            TableEditorBlock(rows = List(rows) { TableRowState(cells = List(columns) { RichFieldState(RichText.Empty) }) }),
        )
    }

    fun insertDivider() = insertBlock(DividerEditorBlock())

    fun insertAttachment(attachmentId: String) = insertBlock(AttachmentEditorBlock(attachmentId = attachmentId))

    /** Changes an image block's size as an edit of the note. */
    fun updateImage(block: AttachmentEditorBlock, change: AttachmentEditorBlock.() -> Unit) {
        block.change()
        changed()
    }

    /**
     * Points image blocks at revived copies of deleted attachments (decision 0015), keeping the
     * history: undoing to a state with an old id revives it to the same copy again.
     */
    fun remapAttachments(ids: Map<String, String>) {
        for (block in blocks) {
            if (block is AttachmentEditorBlock) ids[block.attachmentId]?.let { block.attachmentId = it }
        }
    }

    fun removeBlock(block: EditorBlock) {
        val index = blocks.indexOf(block)
        if (index < 0) return
        blocks.removeAt(index)
        if (blocks.isEmpty()) blocks.add(TextEditorBlock(style = BlockStyle.Title))
        ensureTrailingParagraph()
        changed()
    }

    /** There is always an editable paragraph after a table or attachment so the user can keep typing. */
    private fun ensureTrailingParagraph() {
        if (blocks.lastOrNull() !is TextEditorBlock) blocks.add(TextEditorBlock())
    }

    // endregion

    // region Tables

    fun tableAction(table: TableEditorBlock, action: TableAction) {
        val (row, column) = focusedField?.let(table::position)
            ?: table.lastFocused?.let(table::position)
            ?: (0 to 0)
        when (action) {
            TableAction.AddRowAbove -> table.insertRow(row)
            TableAction.AddRowBelow -> table.insertRow(row + 1)
            TableAction.AddColumnLeft -> table.insertColumn(column)
            TableAction.AddColumnRight -> table.insertColumn(column + 1)
            TableAction.DeleteRow -> if (table.rows.size > 1) table.removeRow(row) else removeBlock(table)
            TableAction.DeleteColumn -> if (table.columnCount > 1) table.removeColumn(column) else removeBlock(table)
            TableAction.ToggleHeader -> table.headerRow = !table.headerRow
            TableAction.DeleteTable -> removeBlock(table)
        }
        when (action) {
            TableAction.AddRowBelow -> table.cell(row + 1, column)
            TableAction.AddRowAbove -> table.cell(row, column)
            TableAction.AddColumnRight -> table.cell(row, column + 1)
            TableAction.AddColumnLeft -> table.cell(row, column)
            TableAction.DeleteRow -> table.cell(row.coerceAtMost(table.rows.lastIndex), column)
            TableAction.DeleteColumn -> table.cell(row, column.coerceAtMost(table.columnCount - 1))
            TableAction.ToggleHeader -> table.cell(row, column)
            TableAction.DeleteTable -> null
        }?.let { requestFocus(it) }
        changed()
    }

    /** Moves to the cell below, adding a row at the end of the table. */
    fun cellBelow(table: TableEditorBlock, field: RichFieldState) {
        val (row, column) = table.position(field) ?: return
        if (row == table.rows.lastIndex) {
            table.insertRow(table.rows.size)
            changed()
        }
        table.cell(row + 1, column)?.let { requestFocus(it, TextRange(it.rich.length)) }
    }

    /** Moves to the next cell, adding a row at the end of the table. */
    fun nextCell(table: TableEditorBlock, field: RichFieldState) {
        val (row, column) = table.position(field) ?: return
        val next = table.cell(row, column + 1) ?: table.cell(row + 1, 0) ?: run {
            table.insertRow(table.rows.size)
            changed()
            table.cell(row + 1, 0)
        }
        next?.let { requestFocus(it) }
    }

    // endregion

    // region Find in note

    /** Text searched with "Find in note"; empty when the find bar is closed. */
    var findQuery by mutableStateOf("")
    var findIndex by mutableIntStateOf(0)

    data class FindMatch(val field: RichFieldState, val range: IntRange)

    /** All case-insensitive occurrences of [findQuery], in document order. */
    val findMatches: List<FindMatch>
        get() {
            val query = findQuery
            if (query.isBlank()) return emptyList()
            val fields = blocks.flatMap { block ->
                when (block) {
                    is TextEditorBlock -> listOf(block.field)
                    is TableEditorBlock -> block.rows.flatMap { it.cells }
                    else -> emptyList()
                }
            }
            return fields.flatMap { field ->
                val text = field.rich.text
                buildList {
                    var i = text.indexOf(query, ignoreCase = true)
                    while (i >= 0) {
                        add(FindMatch(field, i until i + query.length))
                        i = text.indexOf(query, i + query.length, ignoreCase = true)
                    }
                }
            }
        }

    fun matchesIn(field: RichFieldState): List<IntRange> =
        if (findQuery.isBlank()) emptyList() else findMatches.filter { it.field === field }.map { it.range }

    val currentMatch: FindMatch?
        get() = findMatches.let { if (it.isEmpty()) null else it[findIndex.mod(it.size)] }

    /** A match to scroll into view; the field showing it reacts (never takes the focus). */
    data class FindReveal(val match: FindMatch, val token: Int)

    var findReveal by mutableStateOf<FindReveal?>(null)
        private set

    /**
     * Highlights the next/previous match and scrolls to it. The focus stays where it is, so a
     * closed keyboard stays closed (and typing in the find field goes on).
     */
    fun findStep(delta: Int) {
        val matches = findMatches
        if (matches.isEmpty()) return
        findIndex = (findIndex + delta).mod(matches.size)
        revealCurrentMatch()
    }

    fun revealCurrentMatch() {
        findReveal = currentMatch?.let { FindReveal(it, ++focusToken) }
    }

    // endregion

    // region History

    private fun changed() {
        contentVersion++
    }

    /** Called (debounced) by the screen after content changes, to record an undo step. */
    fun recordHistory() {
        history.record(toDocument())
        recordedVersion = contentVersion
        canUndo = history.canUndo
        canRedo = history.canRedo
    }

    fun undo() = restore(history.undo(toDocument()))

    fun redo() = restore(history.redo())

    private fun restore(document: NoteDocument?) {
        document ?: return
        val focusedId = focusedBlock?.id
        load(document)
        canUndo = history.canUndo
        canRedo = history.canRedo
        val target = blocks.firstOrNull { it.id == focusedId } as? TextEditorBlock
            ?: blocks.lastOrNull { it is TextEditorBlock } as? TextEditorBlock
        target?.let { requestFocus(it.field) }
        contentVersion++
        recordedVersion = contentVersion
    }

    // endregion
}

enum class TableAction {
    AddRowAbove, AddRowBelow, AddColumnLeft, AddColumnRight, DeleteRow, DeleteColumn, ToggleHeader, DeleteTable,
}

/** Linear undo history of document snapshots. */
private class EditorHistory(private val limit: Int = 100) {
    private val undoStack = ArrayDeque<NoteDocument>()
    private val redoStack = ArrayDeque<NoteDocument>()
    private var current: NoteDocument? = null

    val canUndo get() = undoStack.isNotEmpty()
    val canRedo get() = redoStack.isNotEmpty()

    fun reset(document: NoteDocument) {
        undoStack.clear()
        redoStack.clear()
        current = document
    }

    fun record(document: NoteDocument) {
        val previous = current
        if (previous == document) return
        if (previous != null) {
            undoStack.addLast(previous)
            if (undoStack.size > limit) undoStack.removeFirst()
        }
        redoStack.clear()
        current = document
    }

    fun undo(live: NoteDocument): NoteDocument? {
        // Unrecorded live changes count as the latest step.
        record(live)
        val target = undoStack.removeLastOrNull() ?: return null
        current?.let { redoStack.addLast(it) }
        current = target
        return target
    }

    fun redo(): NoteDocument? {
        val target = redoStack.removeLastOrNull() ?: return null
        current?.let { undoStack.addLast(it) }
        current = target
        return target
    }
}
