package com.example.opennotes.ui.editor

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.text.TextRange
import com.example.opennotes.core.model.Mark
import com.example.opennotes.core.model.MarkSpec
import com.example.opennotes.core.model.RichText
import com.example.opennotes.core.text.Links

/**
 * Editing state of one rich text field (a paragraph or a table cell).
 * Selection offsets are in [rich] coordinates.
 */
class RichFieldState(initial: RichText) {
    var rich by mutableStateOf(initial)
    var selection by mutableStateOf(TextRange(initial.length))
    var composition by mutableStateOf<TextRange?>(null)

    /**
     * [composition] as handed to the text field: dropped when it is out of range or touches a
     * formula. A formula is one character on screen, and Compose's keyboard support crashes
     * (index out of bounds) when the composing region ends inside one.
     */
    val safeComposition: TextRange?
        get() = composition?.takeIf { c ->
            c.max <= rich.length && rich.spans.none { it.mark == Mark.Math && c.min < it.end && c.max > it.start }
        }

    /**
     * Marks to apply to the next typed characters, set when a mark is toggled with a collapsed
     * selection. null means "continue the formatting of the preceding character".
     */
    var typingMarks by mutableStateOf<Set<MarkSpec>?>(null)

    var isFocused by mutableStateOf(false)
    val focusRequester = FocusRequester()

    /** Marks that the formatting toolbar shows as active. */
    val activeMarks: Set<MarkSpec>
        get() = typingMarks ?: rich.marksIn(selection.min, selection.max)

    fun hasActiveMark(mark: Mark): Boolean = activeMarks.any { it.mark == mark }

    fun toggleMark(mark: Mark, value: String? = null) {
        if (selection.collapsed) {
            val current = activeMarks
            typingMarks = if (current.any { it.mark == mark }) {
                current.filterNot { it.mark == mark }.toSet()
            } else {
                current.filterNot { it.mark == mark }.toSet() + MarkSpec(mark, value)
            }
        } else {
            rich = rich.toggleMark(selection.min, selection.max, mark, value)
        }
    }

    fun setLink(url: String?) {
        val (start, end) = linkRange() ?: (selection.min to selection.max)
        if (start == end) return
        rich = if (url.isNullOrBlank()) rich.removeMark(start, end, Mark.Link)
        else rich.addMark(start, end, MarkSpec(Mark.Link, url))
    }

    /** URL of the link at the cursor, if any: a link mark or a web address typed as text. */
    fun linkAtCursor(): String? = rich.spans.firstOrNull {
        it.mark == Mark.Link && it.start <= selection.min && it.end >= selection.max
    }?.value ?: Links.find(rich.text).firstOrNull { it.start <= selection.min && it.end >= selection.max }?.url

    private fun linkRange(): Pair<Int, Int>? = rich.spans.firstOrNull {
        it.mark == Mark.Link && it.start <= selection.min && it.end >= selection.max
    }?.let { it.start to it.end }

    fun clearFormatting() {
        if (selection.collapsed) typingMarks = emptySet()
        else rich = rich.clearFormatting(selection.min, selection.max)
    }
}
