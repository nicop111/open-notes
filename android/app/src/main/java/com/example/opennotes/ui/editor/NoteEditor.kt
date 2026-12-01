package com.example.opennotes.ui.editor

import com.example.opennotes.core.model.AttachmentBlock

import androidx.compose.foundation.ScrollState
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.FormatListBulleted
import androidx.compose.material.icons.filled.Checklist
import androidx.compose.material.icons.filled.Code
import androidx.compose.material.icons.filled.FormatListNumbered
import androidx.compose.material.icons.filled.FormatQuote
import androidx.compose.material.icons.filled.Functions
import androidx.compose.material.icons.filled.HorizontalRule
import androidx.compose.material.icons.filled.Link
import androidx.compose.material.icons.filled.MoreHoriz
import androidx.compose.material.icons.filled.Remove
import androidx.compose.material.icons.filled.Title
import androidx.compose.material.icons.outlined.AttachFile
import androidx.compose.material.icons.outlined.Image
import androidx.compose.material.icons.outlined.TableChart
import androidx.compose.material.icons.outlined.TextFields
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.window.PopupProperties
import com.example.opennotes.ffi.slashCommands
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.outlined.Crop
import androidx.compose.material.icons.outlined.Draw
import androidx.compose.material.icons.outlined.Delete
import androidx.compose.material.icons.outlined.CloudDownload
import androidx.compose.material.icons.outlined.Description
import androidx.compose.material.icons.outlined.MoreHoriz
import androidx.compose.material.icons.outlined.Share
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.LocalTextToolbar
import androidx.compose.ui.platform.TextToolbar
import androidx.compose.ui.platform.TextToolbarStatus
import androidx.compose.ui.geometry.Rect
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.runtime.DisposableEffect
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import coil3.compose.AsyncImage
import com.example.opennotes.core.model.BlockStyle
import com.example.opennotes.core.model.TextBlock
import com.example.opennotes.core.text.LineDisplay
import com.example.opennotes.core.text.hiddenByCollapse
import com.example.opennotes.core.text.lineDisplay
import com.example.opennotes.core.text.listNumbers
import com.example.opennotes.core.text.numberLabel
import com.example.opennotes.data.db.AttachmentEntity
import java.io.File

/** Resolves attachment metadata and files for rendering. */
interface AttachmentResolver {
    suspend fun metadata(id: String): AttachmentEntity?

    /** What the image loader should display: a [File], or decrypted bytes for locked notes. */
    suspend fun imageModel(id: String): Any?

    /** [imageModel], again once the bytes arrive (sync downloads images after the note). */
    fun imageModels(id: String): kotlinx.coroutines.flow.Flow<Any?> =
        kotlinx.coroutines.flow.flow { emit(imageModel(id)) }

    /** A file other apps can read (decrypted copy for attachments of locked notes). */
    suspend fun shareableFile(id: String): File?

    /** Whether the bytes are on the phone (with sync, files other than images are downloaded on demand). */
    fun isOnDevice(id: String): Boolean = true
}

@Composable
fun NoteEditor(
    state: EditorState,
    attachments: AttachmentResolver,
    onOpenAttachment: (String) -> Unit,
    onCropImage: (AttachmentEditorBlock) -> Unit,
    onDrawOnImage: (AttachmentEditorBlock) -> Unit,
    onShareAttachment: (String) -> Unit,
    modifier: Modifier = Modifier,
    /** The scroll state of the container, so dragging a selection handle to an edge scrolls on. */
    scrollState: ScrollState? = null,
    /** A slash-menu command the screen starts (image, file, drawing, link). */
    onSlashInsert: (String) -> Unit = {},
    /**
     * Margin beside the text. Inside the editor's gesture area: the start handle of a selection
     * that begins a line is drawn in it, and must still be draggable.
     */
    horizontalPadding: Dp = 0.dp,
    header: @Composable () -> Unit = {},
) {
    val blocks = state.blocks
    val documentBlocks = blocks.map { it.toBlock() }
    val numbers = listNumbers(documentBlocks)
    val hidden = hiddenByCollapse(documentBlocks)
    // Code and formula lines (spec/FORMAT.md, "Code lines and formula lines"); consecutive shown
    // code lines share one box.
    val displays = documentBlocks.map { (it as? TextBlock)?.let { t -> lineDisplay(t.style, t.content) } ?: LineDisplay.Normal }
    val codeAbove = BooleanArray(blocks.size)
    val codeBelow = BooleanArray(blocks.size)
    blocks.indices.filterNot { hidden.getOrElse(it) { false } }.zipWithNext { a, b ->
        if (displays[a] == LineDisplay.Code && displays[b] == LineDisplay.Code) {
            codeBelow[a] = true
            codeAbove[b] = true
        }
    }
    val focusManager = LocalFocusManager.current
    val textToolbar = LocalTextToolbar.current
    // The paragraph's own copy/paste popup does not apply to a selection across paragraphs
    // (the selection bar offers copy/delete), so keep it hidden while one is active.
    LaunchedEffect(state.selectionMode, state.textRange) {
        if (state.selectionMode) {
            withFrameNanos { }
            textToolbar.hide()
        }
    }
    val haptics = LocalHapticFeedback.current
    val density = LocalDensity.current
    val handleRadius = with(density) { 11.dp.toPx() }
    val handleTouch = with(density) { 28.dp.toPx() }
    val scrollEdge = with(density) { 56.dp.toPx() }
    val handleColor = MaterialTheme.colorScheme.primary
    // A handle at the start of a line sits at the screen edge, where the system back gesture
    // would take the touch (and "back" ends the selection): exclude a square around each handle.
    // Set on the view directly: the modifier only updates when its node moves, not the handles.
    val view = LocalView.current
    var excluded by remember { mutableStateOf(emptyList<android.graphics.Rect>()) }
    fun setExcluded(rects: List<android.graphics.Rect>) {
        val others = view.systemGestureExclusionRects.filterNot { it in excluded }
        excluded = rects
        view.systemGestureExclusionRects = others + rects
    }
    LaunchedEffect(state.selectionMode, state.textRange, scrollState?.value) {
        withFrameNanos { } // after the fields laid out the new selection
        val range = state.orderedTextRange()
        setExcluded(
            if (!state.selectionMode || range == null) emptyList()
            else listOf(range.first to true, range.second to false).mapNotNull { (position, isStart) ->
                val caret = state.caretAt(position) ?: return@mapNotNull null
                val center = Offset(caret.left + if (isStart) -handleRadius else handleRadius, caret.bottom + handleRadius) +
                    state.columnOrigin
                android.graphics.Rect(
                    (center.x - handleTouch).toInt(), (center.y - handleTouch).toInt(),
                    (center.x + handleTouch).toInt(), (center.y + handleTouch).toInt(),
                )
            },
        )
    }
    DisposableEffect(view) { onDispose { setExcluded(emptyList()) } }
    Column(
        modifier.pointerInput(state) {
            // One gesture handler for both modes (each line is its own text field, and a field's
            // own selection handles can't leave it):
            //  - long press on text selects the word under the finger in selection mode (across
            //    paragraphs); dragging on extends the selection,
            //  - the two handles of a selected text range can be dragged over every line; the
            //    note scrolls while a handle is near its top or bottom edge,
            //  - a tap while text is selected ends the selection and puts the cursor there.
            awaitEachGesture {
                val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
                val startText = state.textParagraphAt(down.position.y)
                var active = false
                // Where the finger touches relative to the point it drags (a handle hangs below its line).
                var grab = Offset.Zero
                val handle = if (state.selectionMode) {
                    state.orderedTextRange()?.let { (start, end) ->
                        listOf(start to end, end to start).firstNotNullOfOrNull { (moved, fixed) ->
                            val caret = state.caretAt(moved) ?: return@firstNotNullOfOrNull null
                            val isStart = moved === start
                            val center = Offset(caret.left + if (isStart) -handleRadius else handleRadius, caret.bottom + handleRadius)
                            if ((down.position - center).getDistance() <= handleTouch) Triple(fixed, caret, center) else null
                        }
                    }
                } else {
                    null
                }
                if (handle != null) {
                    active = true
                    state.startHandleDrag(handle.first)
                    grab = Offset(handle.second.left, handle.second.center.y) - down.position
                    down.consume()
                }
                // A finger that moves before the long-press timeout scrolls: even a slow scroll
                // across paragraphs must never turn into a selection.
                var scrolling = false
                var fingerInRoot = down.position + state.columnOrigin
                while (true) {
                    val waitMillis = when {
                        active -> 16L // keeps scrolling while the finger rests near an edge
                        scrolling || startText == null -> Long.MAX_VALUE
                        // A little before the text field's own long press, which would select in its line only.
                        else -> (viewConfiguration.longPressTimeoutMillis - 40 - (currentEvent.changes.first().uptimeMillis - down.uptimeMillis))
                            .coerceAtLeast(1)
                    }
                    val event = if (waitMillis == Long.MAX_VALUE) awaitPointerEvent(PointerEventPass.Initial)
                    else withTimeoutOrNull(waitMillis) { awaitPointerEvent(PointerEventPass.Initial) }
                    if (event == null) {
                        if (!active) {
                            active = true
                            haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                            if (state.selectionMode) {
                                state.startDragSelection(down.position)
                            } else {
                                focusManager.clearFocus()
                                textToolbar.hide()
                                state.beginSelectionFromTyping(down.position, down.position)
                            }
                        } else {
                            val viewport = state.viewportInRoot
                            val delta = when {
                                viewport == null -> 0f
                                fingerInRoot.y < viewport.top + scrollEdge -> -(viewport.top + scrollEdge - fingerInRoot.y) / 4
                                fingerInRoot.y > viewport.bottom - scrollEdge -> (fingerInRoot.y - viewport.bottom + scrollEdge) / 4
                                else -> 0f
                            }
                            if (delta != 0f && scrollState != null && scrollState.dispatchRawDelta(delta) != 0f) {
                                state.dragSelectionTo(fingerInRoot - state.columnOrigin + grab)
                            }
                        }
                        continue
                    }
                    val change = event.changes.firstOrNull { it.id == down.id } ?: break
                    if (!change.pressed) {
                        if (active) {
                            // Don't let the paragraph react to the release (it would show its popup).
                            change.consume()
                        } else if (!scrolling && state.selectionMode && state.textRange != null) {
                            change.consume()
                            state.endSelectionAt(down.position)
                        }
                        break
                    }
                    if (!active && (change.position - down.position).getDistance() > viewConfiguration.touchSlop) {
                        scrolling = true
                    }
                    if (active) {
                        fingerInRoot = change.position + state.columnOrigin
                        state.dragSelectionTo(change.position + grab)
                        change.consume()
                    }
                }
            }
        }.onGloballyPositioned { state.columnOrigin = it.positionInRoot() }
            .drawWithContent {
                drawContent()
                // The selection handles: a drop below each end, its point at the caret.
                val (start, end) = state.orderedTextRange() ?: return@drawWithContent
                if (!state.selectionMode) return@drawWithContent
                for ((position, isStart) in listOf(start to true, end to false)) {
                    val caret = state.caretAt(position) ?: continue
                    val center = Offset(caret.left + if (isStart) -handleRadius else handleRadius, caret.bottom + handleRadius)
                    drawCircle(handleColor, handleRadius, center)
                    drawRect(
                        handleColor,
                        topLeft = Offset(if (isStart) center.x else caret.left, caret.bottom),
                        size = Size(handleRadius, handleRadius),
                    )
                }
            }
            .padding(horizontal = horizontalPadding),
    ) {
        // While selecting across paragraphs, the fields must not show their own copy/paste popup.
        CompositionLocalProvider(LocalTextToolbar provides if (state.selectionMode) NoTextToolbar else textToolbar) {
        header()
        blocks.forEachIndexed { index, block ->
            if (hidden.getOrElse(index) { false }) return@forEachIndexed
            key(block.id) {
                when (block) {
                    is TextEditorBlock -> Box {
                        ParagraphField(
                            state = state,
                            block = block,
                            number = numbers.getOrNull(index),
                            isOnlyBlock = blocks.size <= 2 && index == 0,
                            display = displays[index],
                            codeAbove = codeAbove[index],
                            codeBelow = codeBelow[index],
                        )
                        val slash = state.slashRequest
                        if (slash != null && slash.block === block) {
                            SlashMenu(state, slash.query, onSlashInsert)
                        }
                    }
                    is TableEditorBlock -> TableView(state, block)
                    is AttachmentEditorBlock -> AttachmentView(
                        block = block,
                        resolver = attachments,
                        onOpen = { onOpenAttachment(block.attachmentId) },
                        onSize = { width -> state.updateImage(block) { this.width = width } },
                        onCrop = { onCropImage(block) },
                        onDraw = { onDrawOnImage(block) },
                        onShare = { onShareAttachment(block.attachmentId) },
                        onDelete = { state.removeBlock(block) },
                    )
                    is DividerEditorBlock -> DividerView(onDelete = { state.removeBlock(block) })
                    is UnknownEditorBlock -> UnknownBlockView(block)
                }
            }
        }
        }
    }
}

private object NoTextToolbar : TextToolbar {
    override val status: TextToolbarStatus get() = TextToolbarStatus.Hidden
    override fun hide() {}
    override fun showMenu(
        rect: Rect,
        onCopyRequested: (() -> Unit)?,
        onPasteRequested: (() -> Unit)?,
        onCutRequested: (() -> Unit)?,
        onSelectAllRequested: (() -> Unit)?,
    ) {}
}

/**
 * Scrolls a find match of [field] into view (see [EditorState.findStep]). [sentinel] is the number
 * of invisible characters before the text in the field's layout.
 */
@Composable
private fun RevealEffect(
    state: EditorState,
    field: RichFieldState,
    requester: BringIntoViewRequester,
    sentinel: Int,
    layout: () -> TextLayoutResult?,
) {
    val reveal = state.findReveal
    val margin = with(LocalDensity.current) { 48.dp.toPx() }
    LaunchedEffect(reveal) {
        if (reveal == null || reveal.match.field !== field) return@LaunchedEffect
        val text = layout()
        val rect = text?.let {
            val offset = (reveal.match.range.first + sentinel).coerceIn(0, it.layoutInput.text.length)
            val line = it.getLineForOffset(offset)
            Rect(0f, it.getLineTop(line) - margin, it.size.width.toFloat(), it.getLineBottom(line) + margin)
        }
        runCatching { requester.bringIntoView(rect) }
    }
}

@Composable
private fun FocusEffect(state: EditorState, field: RichFieldState) {
    val request = state.focusRequest
    LaunchedEffect(request) {
        if (request != null && request.field === field) {
            // Wait a frame so newly inserted fields are attached before requesting focus.
            withFrameNanos { }
            runCatching { field.focusRequester.requestFocus() }
        }
    }
}

@Composable
private fun ParagraphField(
    state: EditorState,
    block: TextEditorBlock,
    number: Int?,
    isOnlyBlock: Boolean,
    display: LineDisplay,
    /** A code line joined to the code line shown above / below it (one box). */
    codeAbove: Boolean,
    codeBelow: Boolean,
) {
    val field = block.field
    val typography = MaterialTheme.typography
    val colors = MaterialTheme.colorScheme
    // The code block's box replaces the background of the code marks inside it.
    val markColors = markColors().let { if (display == LineDisplay.Code) it.copy(codeBackground = Color.Transparent) else it }
    val checkedDim = block.style == BlockStyle.Checklist && block.checked
    val baseStyle = typography.forBlock(block.style).copy(
        color = if (checkedDim) colors.onSurfaceVariant else colors.onSurface,
    )
    FocusEffect(state, field)
    val reveal = remember { BringIntoViewRequester() }

    val topPadding = when (block.style) {
        BlockStyle.Title -> 4.dp
        BlockStyle.Heading, BlockStyle.Subheading -> 10.dp
        // A little air between list items, so two items read apart (as on the desktop).
        else -> if (block.style.isList) 5.dp else 0.dp
    }
    val selecting = state.selectionMode
    val formulas = rememberFormulaSlots(field.rich, baseStyle)
    var layout by remember { mutableStateOf<TextLayoutResult?>(null) }
    RevealEffect(state, field, reveal, sentinel = 1) { layout }
    state.offsetMappings[block.id] = formulaMapping(formulas, 1)
    // Whole-paragraph highlight only when paragraphs were tapped; dragged ranges highlight characters.
    val selected = selecting && block.id in state.selectedIds && state.textRange == null
    DisposableEffect(block.id) { onDispose { state.forgetParagraph(block.id) } }
    Box(
        Modifier
            .fillMaxWidth()
            .onGloballyPositioned { coordinates ->
                // In root coordinates, unclipped: the paragraph sits in wrappers (the slash menu's
                // Box), so bounds in its parent are not column coordinates.
                val top = coordinates.positionInRoot().y
                state.paragraphBounds[block.id] = top..top + coordinates.size.height
            }
            .then(
                if (selected) Modifier.background(colors.secondaryContainer.copy(alpha = 0.7f), RoundedCornerShape(6.dp))
                else Modifier,
            ),
    ) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(top = topPadding)
            .padding(start = (block.indent * 24).dp)
            .then(
                when {
                    block.style == BlockStyle.Monospaced -> Modifier
                        .padding(vertical = 1.dp)
                        .background(colors.surfaceContainerHigh, RoundedCornerShape(6.dp))
                        .padding(horizontal = 10.dp, vertical = 4.dp)
                    display == LineDisplay.Code -> {
                        val top = if (codeAbove) 0.dp else 6.dp
                        val bottom = if (codeBelow) 0.dp else 6.dp
                        Modifier
                            .padding(top = top / 3, bottom = bottom / 3)
                            .background(colors.surfaceContainerHigh, RoundedCornerShape(top, top, bottom, bottom))
                            .padding(start = 10.dp, end = 10.dp, top = top * 2 / 3, bottom = bottom * 2 / 3)
                    }
                    display == LineDisplay.Formula -> Modifier.padding(vertical = 12.dp)
                    else -> Modifier
                },
            ),
        verticalAlignment = Alignment.Top,
    ) {
        if (block.style.headingLevel != null && block.style != BlockStyle.Title) {
            val lineHeight = with(LocalDensity.current) { baseStyle.lineHeight.toDp() }
            Box(
                Modifier
                    .padding(end = 4.dp)
                    .height(lineHeight)
                    .clip(CircleShape)
                    .clickable { state.toggleCollapsed(block) },
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    if (block.collapsed) Icons.AutoMirrored.Filled.KeyboardArrowRight else Icons.Filled.KeyboardArrowDown,
                    contentDescription = if (block.collapsed) "Expand section" else "Collapse section",
                    tint = if (block.collapsed) colors.primary else colors.outlineVariant,
                    modifier = Modifier.size(20.dp),
                )
            }
        }
        when (block.style) {
            BlockStyle.BulletList -> ListMarker(if (block.indent % 2 == 0) "•" else "◦", baseStyle)
            BlockStyle.DashedList -> ListMarker("–", baseStyle)
            BlockStyle.NumberedList -> ListMarker(numberLabel(number ?: 1, block.indent), baseStyle, wide = true)
            BlockStyle.Checklist -> ChecklistCircle(
                checked = block.checked,
                lineHeight = baseStyle,
                onToggle = { state.toggleChecked(block) },
            )
            BlockStyle.Quote -> Box(
                Modifier
                    .padding(end = 12.dp)
                    .width(3.dp)
                    .height(with(LocalDensity.current) { baseStyle.lineHeight.toDp() })
                    .background(colors.outline, RoundedCornerShape(2.dp)),
            )
            else -> {}
        }
        // Re-created when entering selection mode so a text menu it was showing goes away with it.
        key(selecting) {
            BasicTextField(
                value = state.displayValue(block),
                onValueChange = { state.onParagraphValueChange(block, it) },
                readOnly = selecting,
                textStyle = if (display == LineDisplay.Formula) baseStyle.copy(textAlign = TextAlign.Center) else baseStyle,
                cursorBrush = SolidColor(colors.primary),
                visualTransformation = RichTextTransformation(
                    field.rich, markColors, sentinel = true,
                    matches = state.matchesIn(field),
                    current = state.currentMatch?.takeIf { it.field === field }?.range,
                    selection = state.selectionHighlight(block.id),
                    formulas = formulas,
                ),
                onTextLayout = {
                    state.textLayouts[block.id] = it
                    layout = it
                },
                keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences),
                modifier = Modifier
                    .weight(1f)
                    .bringIntoViewRequester(reveal)
                    .focusRequester(field.focusRequester)
                    .onFocusChanged { state.onFocusChanged(field, it.isFocused) }
                    .onGloballyPositioned { state.fieldOrigins[block.id] = it.positionInRoot() }
                    .formulas(formulas, offset = 1, layout = { layout }, onTap = if (selecting) null else { slot ->
                        state.editFormula(field, slot.start, slot.end)
                    })
                    .onPreviewKeyEvent { event ->
                        if (event.type == KeyEventType.KeyDown && event.key == Key.Tab) {
                            if (block.style.isList || block.style == BlockStyle.Quote) {
                                state.indent(if (event.isShiftPressed) -1 else 1)
                            }
                            true
                        } else {
                            false
                        }
                    },
                decorationBox = { inner ->
                    // The inner field takes the full width, so a centered formula line centers.
                    Box(propagateMinConstraints = true) {
                        if (isOnlyBlock && field.rich.text.isEmpty() && block.style == BlockStyle.Title) {
                            Text("Title", style = baseStyle.copy(color = colors.onSurfaceVariant.copy(alpha = 0.5f)))
                        }
                        inner()
                    }
                },
            )
        }
    }
        if (selecting) {
            // In selection mode taps select paragraphs instead of editing them.
            Box(
                Modifier
                    .matchParentSize()
                    .clickable(interactionSource = remember { MutableInteractionSource() }, indication = null) {
                        state.toggleSelected(block)
                    },
            )
        }
    }
}

@Composable
private fun ListMarker(text: String, style: TextStyle, wide: Boolean = false) {
    Text(
        text = text,
        style = style.copy(fontWeight = if (wide) FontWeight.Medium else style.fontWeight),
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier
            .widthIn(min = if (wide) 28.dp else 20.dp)
            .padding(end = 6.dp),
    )
}

@Composable
private fun ChecklistCircle(checked: Boolean, lineHeight: TextStyle, onToggle: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    val density = LocalDensity.current
    val height = with(density) { lineHeight.lineHeight.toDp() }
    Box(
        modifier = Modifier
            .padding(end = 10.dp)
            .height(height),
        contentAlignment = Alignment.Center,
    ) {
        Box(
            modifier = Modifier
                .size(22.dp)
                .clip(CircleShape)
                .then(
                    if (checked) Modifier.background(colors.primary)
                    else Modifier.border(BorderStroke(1.5.dp, colors.outline), CircleShape),
                )
                .clickable(onClick = onToggle),
            contentAlignment = Alignment.Center,
        ) {
            if (checked) Icon(Icons.Filled.Check, null, tint = colors.onPrimary, modifier = Modifier.size(16.dp))
        }
    }
}

@Composable
private fun TableView(state: EditorState, table: TableEditorBlock) {
    val colors = MaterialTheme.colorScheme
    val markColors = markColors()
    val focused = table.rows.any { row -> row.cells.any { it.isFocused } }
    // The options menu is a popup that takes the focus from the cell; the toolbar (which holds
    // the menu) must stay while it is open.
    var menuOpen by remember { mutableStateOf(false) }
    val border = colors.outlineVariant
    Column(Modifier.padding(vertical = 8.dp)) {
        Box(
            Modifier
                .fillMaxWidth()
                .horizontalScroll(rememberScrollState()),
        ) {
            Column(
                Modifier
                    .width(IntrinsicSize.Max)
                    .clip(RoundedCornerShape(8.dp))
                    .border(1.dp, if (focused) colors.primary else border, RoundedCornerShape(8.dp)),
            ) {
                table.rows.forEachIndexed { r, row ->
                    key(row.id) {
                        if (r > 0) HorizontalDivider(color = border)
                        Row(Modifier.height(IntrinsicSize.Min)) {
                            row.cells.forEachIndexed { c, cell ->
                                if (c > 0) Box(
                                    Modifier
                                        .width(1.dp)
                                        .fillMaxHeight()
                                        .background(border),
                                )
                                TableCell(state, table, cell, header = table.headerRow && r == 0, markColors = markColors)
                            }
                        }
                    }
                }
            }
        }
        if (focused || menuOpen) {
            TableToolbar(
                onAction = { state.tableAction(table, it) },
                headerRow = table.headerRow,
                menuOpen = menuOpen,
                onMenuOpen = { menuOpen = it },
            )
        }
    }
}

@Composable
private fun TableCell(
    state: EditorState,
    table: TableEditorBlock,
    cell: RichFieldState,
    header: Boolean,
    markColors: MarkColors,
) {
    val colors = MaterialTheme.colorScheme
    FocusEffect(state, cell)
    val reveal = remember { BringIntoViewRequester() }
    val style = MaterialTheme.typography.bodyLarge.copy(
        color = colors.onSurface,
        fontWeight = if (header) FontWeight.SemiBold else null,
    )
    val formulas = rememberFormulaSlots(cell.rich, style)
    var layout by remember { mutableStateOf<TextLayoutResult?>(null) }
    RevealEffect(state, cell, reveal, sentinel = 0) { layout }
    BasicTextField(
        value = TextFieldValue(cell.rich.text, cell.selection, cell.safeComposition),
        onValueChange = { state.onCellValueChange(table, cell, it) },
        textStyle = style,
        cursorBrush = SolidColor(colors.primary),
        visualTransformation = RichTextTransformation(
            cell.rich, markColors, sentinel = false,
            matches = state.matchesIn(cell),
            current = state.currentMatch?.takeIf { it.field === cell }?.range,
            formulas = formulas,
        ),
        onTextLayout = { layout = it },
        keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences),
        modifier = Modifier
            .width(140.dp)
            .fillMaxHeight()
            .background(if (header) colors.surfaceContainerHigh else colors.surface)
            .padding(horizontal = 10.dp, vertical = 8.dp)
            .bringIntoViewRequester(reveal)
            .focusRequester(cell.focusRequester)
            .onFocusChanged {
                if (it.isFocused) table.lastFocused = cell
                state.onFocusChanged(cell, it.isFocused)
            }
            .formulas(formulas, offset = 0, layout = { layout }, onTap = { slot -> state.editFormula(cell, slot.start, slot.end) }),
    )
}

@Composable
private fun TableToolbar(
    onAction: (TableAction) -> Unit,
    headerRow: Boolean,
    menuOpen: Boolean,
    onMenuOpen: (Boolean) -> Unit,
) {
    Row(
        Modifier
            .fillMaxWidth()
            .padding(top = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        FilterChip(
            selected = headerRow,
            onClick = { onAction(TableAction.ToggleHeader) },
            label = { Text("Header") },
            leadingIcon = if (headerRow) {
                { Icon(Icons.Filled.Check, null, Modifier.size(FilterChipDefaults.IconSize)) }
            } else null,
        )
        TextButton(onClick = { onAction(TableAction.AddRowBelow) }) { Text("+ Row") }
        TextButton(onClick = { onAction(TableAction.AddColumnRight) }) { Text("+ Column") }
        Spacer(Modifier.weight(1f))
        Box {
            IconButton(onClick = { onMenuOpen(true) }) { Icon(Icons.Outlined.MoreHoriz, "Table options") }
            DropdownMenu(expanded = menuOpen, onDismissRequest = { onMenuOpen(false) }) {
                listOf(
                    TableAction.AddRowAbove to "Add row above",
                    TableAction.AddRowBelow to "Add row below",
                    TableAction.AddColumnLeft to "Add column left",
                    TableAction.AddColumnRight to "Add column right",
                    TableAction.DeleteRow to "Delete row",
                    TableAction.DeleteColumn to "Delete column",
                    TableAction.ToggleHeader to if (headerRow) "Remove header row" else "Use first row as header",
                    TableAction.DeleteTable to "Delete table",
                ).forEach { (action, label) ->
                    DropdownMenuItem(text = { Text(label) }, onClick = {
                        onMenuOpen(false)
                        onAction(action)
                    })
                }
            }
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun AttachmentView(
    block: AttachmentEditorBlock,
    resolver: AttachmentResolver,
    onOpen: () -> Unit,
    onSize: (Int?) -> Unit,
    onCrop: () -> Unit,
    onDraw: () -> Unit,
    onShare: () -> Unit,
    onDelete: () -> Unit,
) {
    var meta by remember(block.attachmentId) { mutableStateOf<AttachmentEntity?>(null) }
    var model by remember(block.attachmentId) { mutableStateOf<Any?>(null) }
    LaunchedEffect(block.attachmentId) {
        meta = resolver.metadata(block.attachmentId)
        resolver.imageModels(block.attachmentId).collect { model = it }
    }
    var menu by remember { mutableStateOf(false) }
    val colors = MaterialTheme.colorScheme
    Box(Modifier.padding(vertical = 8.dp)) {
        val m = meta
        val clickModifier = Modifier.combinedClickable(onClick = onOpen, onLongClick = { menu = true })
        val isImage = m == null || m.mimeType.startsWith("image/")
        val width = block.width?.coerceIn(AttachmentBlock.MIN_IMAGE_WIDTH, 100)
        if (isImage) {
            AsyncImage(
                model = model,
                contentDescription = block.caption.ifEmpty { "Image" },
                contentScale = ContentScale.Fit,
                modifier = Modifier
                    .then(
                        if (width != null) {
                            // The chosen share of the text width (FORMAT.md, attachment "width").
                            Modifier.fillMaxWidth(width / 100f)
                        } else {
                            // Never upscale small images (e.g. cropped drawings) beyond their natural size.
                            Modifier
                                .then(if (m?.width != null) Modifier.widthIn(max = with(LocalDensity.current) { m.width.toDp() }) else Modifier)
                                .fillMaxWidth()
                                .heightIn(min = 48.dp, max = 420.dp)
                        },
                    )
                    .then(
                        // Reserve the final size up front so the layout does not jump while loading.
                        if (m?.width != null && m.height != null && m.height > 0) {
                            Modifier.aspectRatio(m.width.toFloat() / m.height, matchHeightConstraintsFirst = true)
                        } else {
                            Modifier
                        },
                    )
                    .clip(RoundedCornerShape(12.dp))
                    .then(clickModifier),
            )
        } else {
            Surface(
                shape = RoundedCornerShape(12.dp),
                color = colors.surfaceContainerHigh,
                modifier = Modifier
                    .fillMaxWidth()
                    .then(clickModifier),
            ) {
                Row(Modifier.padding(16.dp), verticalAlignment = Alignment.CenterVertically) {
                    Icon(com.example.opennotes.ui.common.fileIcon(m.mimeType), null, tint = colors.primary)
                    Column(Modifier.padding(start = 12.dp).weight(1f)) {
                        Text(m.fileName, style = MaterialTheme.typography.bodyLarge, maxLines = 2, overflow = TextOverflow.Ellipsis)
                        Text(
                            com.example.opennotes.ui.common.fileDetails(LocalContext.current, m.fileName, m.mimeType, m.byteSize),
                            style = MaterialTheme.typography.bodySmall,
                            color = colors.onSurfaceVariant,
                        )
                    }
                    // Only on the server until downloaded from the preview (decision 0018).
                    if (!resolver.isOnDevice(block.attachmentId)) {
                        Icon(Icons.Outlined.CloudDownload, "Not downloaded yet", tint = colors.onSurfaceVariant)
                    }
                }
            }
        }
        DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
            if (isImage) {
                listOf(25 to "Small", 50 to "Medium", 75 to "Large", 100 to "Full width", null to "Original size").forEach { (value, label) ->
                    DropdownMenuItem(
                        text = { Text(label) },
                        leadingIcon = {
                            if (width == value) Icon(Icons.Filled.Check, null) else Spacer(Modifier.size(24.dp))
                        },
                        onClick = { menu = false; onSize(value) },
                    )
                }
                HorizontalDivider()
                DropdownMenuItem(
                    text = { Text("Crop") },
                    leadingIcon = { Icon(Icons.Outlined.Crop, null) },
                    onClick = { menu = false; onCrop() },
                )
                DropdownMenuItem(
                    text = { Text("Draw on image") },
                    leadingIcon = { Icon(Icons.Outlined.Draw, null) },
                    onClick = { menu = false; onDraw() },
                )
            }
            DropdownMenuItem(
                text = { Text("Share") },
                leadingIcon = { Icon(Icons.Outlined.Share, null) },
                onClick = { menu = false; onShare() },
            )
            DropdownMenuItem(
                text = { Text("Delete") },
                leadingIcon = { Icon(Icons.Outlined.Delete, null) },
                onClick = { menu = false; onDelete() },
            )
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun DividerView(onDelete: () -> Unit) {
    var menu by remember { mutableStateOf(false) }
    Box(
        Modifier
            .fillMaxWidth()
            .combinedClickable(onClick = {}, onLongClick = { menu = true })
            .padding(vertical = 14.dp),
    ) {
        HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
        DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
            DropdownMenuItem(text = { Text("Delete line") }, onClick = { menu = false; onDelete() })
        }
    }
}

@Composable
private fun UnknownBlockView(block: UnknownEditorBlock) {
    Surface(
        shape = RoundedCornerShape(8.dp),
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        modifier = Modifier
            .fillMaxWidth()
            .padding(vertical = 6.dp),
    ) {
        Text(
            "Content of type “${block.block.type}” needs a newer version of the app.",
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(12.dp),
        )
    }
}

/**
 * The slash menu (core `slash`) below the paragraph: typing on filters it, a tap applies. It
 * doesn't take the focus, so the keyboard stays and keeps typing into the line.
 */
@Composable
private fun SlashMenu(state: EditorState, query: String, onInsert: (String) -> Unit) {
    val commands = remember(query) { slashCommands(query) }
    DropdownMenu(
        expanded = commands.isNotEmpty(),
        onDismissRequest = state::dismissSlash,
        properties = PopupProperties(focusable = false),
        modifier = Modifier.heightIn(max = 320.dp),
    ) {
        for (command in commands) {
            DropdownMenuItem(
                text = {
                    Column {
                        Text(command.label)
                        Text(
                            command.description,
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                },
                leadingIcon = { Icon(slashIcon(command.id), contentDescription = null) },
                onClick = { state.applySlash(command)?.let(onInsert) },
            )
        }
    }
}

private fun slashIcon(id: String): ImageVector = when (id) {
    "text" -> Icons.Outlined.TextFields
    "title", "heading", "subheading" -> Icons.Filled.Title
    "checklist" -> Icons.Filled.Checklist
    "bullet" -> Icons.AutoMirrored.Filled.FormatListBulleted
    "dashed" -> Icons.Filled.Remove
    "numbered" -> Icons.Filled.FormatListNumbered
    "quote" -> Icons.Filled.FormatQuote
    "code" -> Icons.Filled.Code
    "divider" -> Icons.Filled.HorizontalRule
    "table" -> Icons.Outlined.TableChart
    "image" -> Icons.Outlined.Image
    "file" -> Icons.Outlined.AttachFile
    "drawing" -> Icons.Outlined.Draw
    "formula" -> Icons.Filled.Functions
    "link" -> Icons.Filled.Link
    else -> Icons.Filled.MoreHoriz
}
