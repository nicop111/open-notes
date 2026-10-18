package com.example.opennotes.ui.editor

import android.graphics.BitmapFactory
import android.util.LruCache
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.OffsetMapping
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.isSpecified
import androidx.compose.ui.unit.sp
import com.example.opennotes.core.model.Mark
import com.example.opennotes.core.model.RichText
import com.example.opennotes.ffi.formulaError
import com.example.opennotes.ffi.renderFormula

/*
 * Inline formulas (math spans): the core renders the LaTeX source to a PNG (RaTeX). In a text
 * field the source collapses into one placeholder character stretched to the formula's width
 * (scaleX; letter spacing is measured and drawn differently by Android), and the image is
 * drawn over it on the line's baseline. Tapping it opens the dialog.
 */

/** Formulas are drawn a bit larger than the text around them, like KaTeX does (1.21 em). */
const val MATH_SCALE = 1.2f

/** Stands in for a formula in the displayed text. A no-break space, so lines never break inside. */
internal const val FORMULA_PLACEHOLDER = ' '

/** A formula rendered by the core; sizes in pixels. */
@Immutable
class FormulaImage(val bitmap: ImageBitmap, val width: Int, val height: Int, val baseline: Int)

/** Rendered formulas per source, size and color (invalid sources are remembered as such). */
object FormulaImages {
    private class Entry(val image: FormulaImage?)

    private val cache = LruCache<String, Entry>(300)

    /** null if [source] is not valid LaTeX. */
    fun get(source: String, fontPx: Float, color: Int): FormulaImage? {
        val key = "$fontPx|$color|$source"
        cache.get(key)?.let { return it.image }
        val image = runCatching {
            val f = renderFormula(source, fontPx, color.toUInt())
            BitmapFactory.decodeByteArray(f.png, 0, f.png.size)?.let {
                FormulaImage(it.asImageBitmap(), f.width.toInt(), f.height.toInt(), f.baseline.toInt())
            }
        }.getOrNull()
        cache.put(key, Entry(image))
        return image
    }
}

/** A displayed formula: `[start, end)` in the field's rich text, its image and the placeholder's horizontal scale. */
@Immutable
data class FormulaSlot(val start: Int, val end: Int, val source: String, val image: FormulaImage, val scaleX: Float)

/** The formulas of [rich] that can be rendered, sorted and non-overlapping (others show as source). */
@Composable
fun rememberFormulaSlots(rich: RichText, style: TextStyle): List<FormulaSlot> {
    if (rich.spans.none { it.mark == Mark.Math }) return emptyList()
    val density = LocalDensity.current
    val fontSize = if (style.fontSize.isSpecified) style.fontSize else 16.sp
    val fontPx = with(density) { fontSize.toPx() } * MATH_SCALE
    val color = style.color.toArgb()
    val measurer = rememberTextMeasurer()
    val spaceWidth = remember(style, density) {
        val with = measurer.measure("x${FORMULA_PLACEHOLDER}x", style).multiParagraph.width
        val without = measurer.measure("xx", style).multiParagraph.width
        (with - without).coerceAtLeast(1f)
    }
    // A little room on both sides of the formula.
    val padding = with(density) { 3.dp.toPx() }
    return remember(rich, fontPx, color, density, spaceWidth) {
        var previousEnd = 0
        rich.spans.filter { it.mark == Mark.Math && it.end <= rich.length }.sortedBy { it.start }.mapNotNull { span ->
            if (span.start < previousEnd) return@mapNotNull null
            val source = rich.text.substring(span.start, span.end)
            val image = FormulaImages.get(source, fontPx, color) ?: return@mapNotNull null
            previousEnd = span.end
            FormulaSlot(span.start, span.end, source, image, (image.width + 2 * padding) / spaceWidth)
        }
    }
}

/**
 * Offsets between the text and the displayed text in which each range `[start, end)` of
 * [ranges] (sorted, non-overlapping) is one character. Offsets inside a range map before it,
 * so a range that covers a whole formula maps to exactly its placeholder.
 */
class CollapsingMapping(private val ranges: List<Pair<Int, Int>>) : OffsetMapping {
    override fun originalToTransformed(offset: Int): Int {
        var shift = 0
        for ((start, end) in ranges) {
            if (offset <= start) break
            if (offset < end) return start - shift
            shift += end - start - 1
        }
        return offset - shift
    }

    override fun transformedToOriginal(offset: Int): Int {
        var shift = 0
        for ((start, end) in ranges) {
            val displayed = start - shift
            if (offset <= displayed) break
            if (offset == displayed + 1) return end
            shift += end - start - 1
        }
        return offset + shift
    }
}

/** Mapping for a field's formulas; [offset] is the length of a prefix (the sentinel). */
fun formulaMapping(slots: List<FormulaSlot>, offset: Int): OffsetMapping =
    if (slots.isEmpty()) OffsetMapping.Identity else CollapsingMapping(slots.map { (it.start + offset) to (it.end + offset) })

/** Where the image of `slots[index]` goes in [layout] (displayed text coordinates). */
private fun slotRect(layout: TextLayoutResult, slots: List<FormulaSlot>, index: Int, offset: Int): Rect? {
    val slot = slots[index]
    val displayed = slot.start + offset - slots.take(index).sumOf { it.end - it.start - 1 }
    val text = layout.layoutInput.text
    // The layout may still be the one from before the latest change.
    if (displayed !in text.indices || text[displayed] != FORMULA_PLACEHOLDER) return null
    // The space between the neighbouring characters.
    val line = layout.getLineForOffset(displayed)
    val start = if (displayed > layout.getLineStart(line)) layout.getBoundingBox(displayed - 1).right else layout.getLineLeft(line)
    val end = if (displayed + 1 < layout.getLineEnd(line)) layout.getBoundingBox(displayed + 1).left else layout.getLineRight(line)
    val baseline = layout.getLineBaseline(line)
    val left = start + (end - start - slot.image.width) / 2
    val top = baseline - slot.image.baseline
    return Rect(left, top, left + slot.image.width, top + slot.image.height)
}

/**
 * Draws the formulas of a text field over their placeholders and reports taps on them.
 * Apply it where the text layout's origin is (after the field's padding).
 */
fun Modifier.formulas(
    slots: List<FormulaSlot>,
    offset: Int,
    layout: () -> TextLayoutResult?,
    onTap: ((FormulaSlot) -> Unit)?,
): Modifier {
    if (slots.isEmpty()) return this
    val drawn = drawWithContent {
        drawContent()
        val l = layout() ?: return@drawWithContent
        for (i in slots.indices) {
            val rect = slotRect(l, slots, i, offset) ?: continue
            drawImage(slots[i].image.bitmap, topLeft = Offset(rect.left, rect.top))
        }
    }
    if (onTap == null) return drawn
    return drawn.pointerInput(slots, offset) {
        val slop = 6.dp.toPx()
        awaitEachGesture {
            // Initial pass: the text field must not move its cursor for a tap on a formula.
            val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
            val l = layout() ?: return@awaitEachGesture
            val hit = slots.indices.firstOrNull { i ->
                slotRect(l, slots, i, offset)?.inflate(slop)?.contains(down.position) == true
            } ?: return@awaitEachGesture
            down.consume()
            val up = waitForUpOrCancellation(PointerEventPass.Initial) ?: return@awaitEachGesture
            up.consume()
            onTap(slots[hit])
        }
    }
}

/** Writes a new formula ([existing] false) or changes one: LaTeX source with a live preview. */
@Composable
fun FormulaDialog(
    initial: String,
    existing: Boolean,
    onDismiss: () -> Unit,
    onApply: (String) -> Unit,
    onRemove: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val density = LocalDensity.current
    var value by remember { mutableStateOf(TextFieldValue(initial, TextRange(initial.length))) }
    val source = value.text.trim()
    val error = remember(source) { if (source.isEmpty()) null else runCatching { formulaError(source) }.getOrNull() }
    val color = colors.onSurface.toArgb()
    val previewPx = with(density) { 24.sp.toPx() }
    val preview = remember(source, error, color, previewPx) {
        if (source.isEmpty() || error != null) null else FormulaImages.get(source, previewPx, color)
    }
    val focus = remember { FocusRequester() }
    val apply by rememberUpdatedState { if (source.isNotEmpty() && error == null) onApply(source) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(if (existing) "Edit formula" else "Formula") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                OutlinedTextField(
                    value = value,
                    onValueChange = { value = it },
                    label = { Text("LaTeX") },
                    placeholder = { Text("e^{i\\pi} + 1 = 0") },
                    textStyle = LocalTextStyle.current.copy(fontFamily = FontFamily.Monospace),
                    keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, keyboardType = KeyboardType.Ascii),
                    modifier = Modifier
                        .fillMaxWidth()
                        .focusRequester(focus),
                )
                Box(
                    Modifier
                        .fillMaxWidth()
                        .heightIn(min = 80.dp)
                        .clip(RoundedCornerShape(12.dp))
                        .background(colors.surfaceContainerHighest)
                        .padding(12.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    when {
                        preview != null -> Row(Modifier.horizontalScroll(rememberScrollState())) {
                            Image(
                                preview.bitmap,
                                contentDescription = "Preview",
                                modifier = Modifier.size(
                                    with(density) { preview.width.toDp() },
                                    with(density) { preview.height.toDp() },
                                ),
                            )
                        }
                        error != null -> Text(error, color = colors.error, style = MaterialTheme.typography.bodySmall)
                        else -> Text("Preview", color = colors.onSurfaceVariant, style = MaterialTheme.typography.bodySmall)
                    }
                }
                Text(
                    "e.g. \\frac{a}{b}, x^2, \\sqrt{x}, \\alpha, \\sum_{i=1}^n",
                    color = colors.onSurfaceVariant,
                    style = MaterialTheme.typography.bodySmall,
                )
            }
        },
        confirmButton = {
            TextButton(onClick = apply, enabled = source.isNotEmpty() && error == null) {
                Text(if (existing) "Save" else "Insert")
            }
        },
        dismissButton = {
            Row {
                if (existing) TextButton(onClick = onRemove) { Text("Remove") }
                TextButton(onClick = onDismiss) { Text("Cancel") }
            }
        },
    )
    LaunchedEffect(Unit) { focus.requestFocus() }
}
