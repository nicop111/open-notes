package com.example.opennotes.core.text

import com.example.opennotes.core.model.BlockStyle
import com.example.opennotes.core.model.Mark
import com.example.opennotes.core.model.RichText

/** How a paragraph is laid out (spec/FORMAT.md, "Code lines and formula lines"). */
enum class LineDisplay {
    Normal,

    /** Part of a code block: consecutive code lines share one box across the text width. */
    Code,

    /** A formula on its own: centered, with some space above and below. */
    Formula,
}

/**
 * A body paragraph is a formula line if it holds one math span and nothing but whitespace around
 * it, and a code line if every non-whitespace character is inside a code span. Mirrors the core's
 * `line_display`.
 */
fun lineDisplay(style: BlockStyle, rich: RichText): LineDisplay {
    if (style != BlockStyle.Body) return LineDisplay.Normal
    // Every non-whitespace character as its UTF-16 range.
    val visible = buildList {
        var i = 0
        while (i < rich.text.length) {
            val next = i + Character.charCount(rich.text.codePointAt(i))
            if (!rich.text[i].isWhitespace()) add(i until next)
            i = next
        }
    }
    if (visible.isEmpty()) return LineDisplay.Normal
    fun covered(mark: Mark): Pair<Int, Boolean> {
        val spans = rich.spans.filter { it.mark == mark && !it.isEmpty }
        return spans.size to visible.all { r -> spans.any { it.start <= r.first && r.last + 1 <= it.end } }
    }
    val (formulas, inFormula) = covered(Mark.Math)
    return when {
        formulas == 1 && inFormula -> LineDisplay.Formula
        covered(Mark.Code).second -> LineDisplay.Code
        else -> LineDisplay.Normal
    }
}
