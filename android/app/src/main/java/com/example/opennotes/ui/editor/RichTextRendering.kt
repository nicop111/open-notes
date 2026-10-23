package com.example.opennotes.ui.editor

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.style.TextGeometricTransform
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.OffsetMapping
import androidx.compose.ui.text.input.TransformedText
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.sp
import com.example.opennotes.core.model.BlockStyle
import com.example.opennotes.core.model.Mark
import com.example.opennotes.core.model.RichText
import com.example.opennotes.core.text.Links

/** Colors used to render inline marks. */
@Immutable
data class MarkColors(val highlight: Color, val link: Color, val codeBackground: Color, val search: Color)

@Composable
@ReadOnlyComposable
fun markColors(): MarkColors {
    val scheme = MaterialTheme.colorScheme
    return MarkColors(
        highlight = scheme.tertiaryContainer,
        link = scheme.primary,
        codeBackground = scheme.surfaceContainerHighest,
        search = scheme.primaryContainer,
    )
}

/** Builds the styled string for [rich]; [offset] shifts all spans (used for the sentinel). */
fun RichText.toAnnotatedString(colors: MarkColors, offset: Int = 0, prefix: String = ""): AnnotatedString =
    buildAnnotatedString {
        append(prefix)
        append(text)
        if (spans.isEmpty()) return@buildAnnotatedString
        // Combine overlapping marks per segment so that e.g. underline + strikethrough both show.
        val points = (spans.flatMap { listOf(it.start, it.end) } + 0 + length).distinct().sorted()
        for (i in 0 until points.size - 1) {
            val a = points[i]
            val b = points[i + 1]
            if (a >= b) continue
            val marks = spans.filter { it.start <= a && it.end >= b }.map { it.mark }.toSet()
            if (marks.isEmpty()) continue
            addStyle(spanStyleFor(marks, colors), a + offset, b + offset)
        }
    }

fun spanStyleFor(marks: Set<Mark>, colors: MarkColors): SpanStyle {
    val decorations = buildList {
        if (Mark.Underline in marks || Mark.Link in marks) add(TextDecoration.Underline)
        if (Mark.Strikethrough in marks) add(TextDecoration.LineThrough)
    }
    return SpanStyle(
        fontWeight = if (Mark.Bold in marks || Mark.Mention in marks) FontWeight.Bold else null,
        fontStyle = if (Mark.Italic in marks) FontStyle.Italic else null,
        textDecoration = if (decorations.isEmpty()) null else TextDecoration.combine(decorations),
        // Formulas that can't be rendered show their source like code.
        fontFamily = if (Mark.Code in marks || Mark.Math in marks) FontFamily.Monospace else null,
        background = when {
            Mark.Highlight in marks -> colors.highlight
            Mark.Code in marks -> colors.codeBackground
            else -> Color.Unspecified
        },
        color = if (Mark.Link in marks || Mark.Mention in marks) colors.link else Color.Unspecified,
    )
}

/** Renders rich text inside a text field whose text starts with [SENTINEL]. */
class RichTextTransformation(
    private val rich: RichText,
    private val colors: MarkColors,
    private val sentinel: Boolean,
    /** Find-in-note matches as `[start, end)` ranges; [current] is emphasized. */
    private val matches: List<IntRange> = emptyList(),
    private val current: IntRange? = null,
    /** Characters selected by a cross-paragraph selection. */
    private val selection: IntRange? = null,
    /** Rendered formulas; each one's source is shown as one placeholder (see Formulas.kt). */
    private val formulas: List<FormulaSlot> = emptyList(),
) : VisualTransformation {
    private val autoLinks by lazy { Links.find(rich.text) }

    override fun filter(text: AnnotatedString): TransformedText {
        val offset = if (sentinel) 1 else 0
        // The IME may briefly hold text that differs from our model; render it unstyled then.
        if (text.text.length != rich.length + offset) return TransformedText(text, OffsetMapping.Identity)
        var styled = rich.toAnnotatedString(colors, offset, if (sentinel) SENTINEL.toString() else "")
        if (matches.isNotEmpty() || selection != null || autoLinks.isNotEmpty()) {
            styled = buildAnnotatedString {
                append(styled)
                // Web addresses typed as plain text look like links (spec/FORMAT.md, "Links in text").
                for (link in autoLinks) {
                    addStyle(SpanStyle(color = colors.link, textDecoration = TextDecoration.Underline), link.start + offset, link.end + offset)
                }
                selection?.let { addStyle(SpanStyle(background = colors.link.copy(alpha = 0.3f)), it.first + offset, it.last + 1 + offset) }
                for (m in matches) {
                    val background = if (m == current) colors.link.copy(alpha = 0.45f) else colors.search
                    addStyle(SpanStyle(background = background), m.first + offset, m.last + 1 + offset)
                }
            }
        }
        if (formulas.isEmpty()) return TransformedText(styled, OffsetMapping.Identity)
        val collapsed = buildAnnotatedString {
            var previous = 0
            for (slot in formulas) {
                append(styled.subSequence(previous, slot.start + offset))
                withStyle(SpanStyle(textGeometricTransform = TextGeometricTransform(scaleX = slot.scaleX), color = Color.Transparent)) {
                    append(FORMULA_PLACEHOLDER)
                }
                previous = slot.end + offset
            }
            append(styled.subSequence(previous, styled.length))
        }
        return TransformedText(collapsed, formulaMapping(formulas, offset))
    }

    override fun equals(other: Any?): Boolean =
        other is RichTextTransformation && other.rich == rich && other.colors == colors &&
            other.sentinel == sentinel && other.matches == matches && other.current == current &&
            other.selection == selection && other.formulas == formulas

    override fun hashCode(): Int =
        (((rich.hashCode() * 31 + sentinel.hashCode()) * 31 + matches.hashCode()) * 31 + current.hashCode()) * 31 + formulas.hashCode()
}

fun Typography.forBlock(style: BlockStyle): TextStyle = when (style) {
    BlockStyle.Title -> headlineMedium.copy(fontWeight = FontWeight.Bold)
    BlockStyle.Heading -> titleLarge.copy(fontWeight = FontWeight.Bold)
    BlockStyle.Subheading -> titleMedium.copy(fontWeight = FontWeight.SemiBold, fontSize = 17.sp)
    BlockStyle.Monospaced -> bodyLarge.copy(fontFamily = FontFamily.Monospace, fontSize = 15.sp)
    else -> bodyLarge.copy(fontSize = 17.sp, lineHeight = 24.sp)
}
