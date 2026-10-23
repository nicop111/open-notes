package com.example.opennotes.core.text

import com.example.opennotes.core.model.Block
import com.example.opennotes.core.model.BlockStyle
import com.example.opennotes.core.model.TextBlock

/** Markdown-like prefixes that turn a body paragraph into another style while typing. */
object MarkdownShortcuts {
    private val prefixes: List<Pair<String, BlockStyle>> = listOf(
        "[] " to BlockStyle.Checklist,
        "[ ] " to BlockStyle.Checklist,
        "- " to BlockStyle.DashedList,
        "* " to BlockStyle.BulletList,
        "• " to BlockStyle.BulletList,
        "1. " to BlockStyle.NumberedList,
        "1) " to BlockStyle.NumberedList,
        "> " to BlockStyle.Quote,
        "### " to BlockStyle.Subheading,
        "## " to BlockStyle.Heading,
        "# " to BlockStyle.Title,
        "``` " to BlockStyle.Monospaced,
    )

    /** If [text] starts with a shortcut, the matched prefix length and resulting style. */
    fun match(text: String): Pair<Int, BlockStyle>? =
        prefixes.firstOrNull { text.startsWith(it.first) }?.let { it.first.length to it.second }
}

/**
 * Number shown in front of each numbered-list block (null for other blocks).
 * Numbering restarts after any non-list block and is tracked per indentation level.
 */
fun listNumbers(blocks: List<Block>): List<Int?> {
    val counters = IntArray(TextBlock.MAX_INDENT + 1)
    return blocks.map { block ->
        if (block !is TextBlock || !block.style.isList) {
            counters.fill(0)
            return@map null
        }
        // Deeper levels restart whenever we return to a shallower level.
        for (i in block.indent + 1..TextBlock.MAX_INDENT) counters[i] = 0
        if (block.style == BlockStyle.NumberedList) {
            counters[block.indent] += 1
            counters[block.indent]
        } else {
            counters[block.indent] = 0
            null
        }
    }
}

/** Label of a numbered list item, alternating between numbers, letters and roman numerals by depth. */
fun numberLabel(number: Int, indent: Int): String = when (indent % 3) {
    0 -> "$number."
    1 -> "${alpha(number)}."
    else -> "${roman(number)}."
}

private fun alpha(n: Int): String {
    var x = n
    val sb = StringBuilder()
    while (x > 0) {
        x--
        sb.append('a' + x % 26)
        x /= 26
    }
    return sb.reverse().toString()
}

private fun roman(n: Int): String {
    val values = intArrayOf(1000, 900, 500, 400, 100, 90, 50, 40, 10, 9, 5, 4, 1)
    val symbols = arrayOf("m", "cm", "d", "cd", "c", "xc", "l", "xl", "x", "ix", "v", "iv", "i")
    var x = n
    val sb = StringBuilder()
    for (i in values.indices) while (x >= values[i]) {
        x -= values[i]
        sb.append(symbols[i])
    }
    return sb.toString()
}

/**
 * Which blocks are hidden because they belong to a collapsed heading's section.
 * A section ends at the next heading of the same or a higher level.
 */
fun hiddenByCollapse(blocks: List<Block>): BooleanArray {
    val hidden = BooleanArray(blocks.size)
    var collapsedLevel: Int? = null
    blocks.forEachIndexed { i, block ->
        val level = (block as? TextBlock)?.style?.headingLevel
        if (level != null && collapsedLevel != null && level <= collapsedLevel!!) collapsedLevel = null
        hidden[i] = collapsedLevel != null
        if (!hidden[i] && level != null && (block as TextBlock).collapsed) collapsedLevel = level
    }
    return hidden
}

/** Moving a list item: blocks [start] until [end] (the item and its children) move to begin at [to]. */
data class ListMove(val start: Int, val end: Int, val to: Int)

/**
 * The list item at [index] with its children swaps places with its previous ([up]) or next
 * sibling (spec/FORMAT.md, "Moving list items"; mirrors the core's `list_item_move`). [indents]
 * holds, per block, its indent if it is a list item and null otherwise. null if it can't move.
 */
fun listItemMoveByIndent(indents: List<Int?>, index: Int, up: Boolean): ListMove? {
    fun item(i: Int) = indents.getOrNull(i)?.coerceIn(0, TextBlock.MAX_INDENT)
    val indent = item(index) ?: return null
    fun subtreeEnd(i: Int): Int {
        var end = i + 1
        while ((item(end) ?: -1) > indent) end++
        return end
    }
    val end = subtreeEnd(index)
    if (up) {
        var i = index - 1
        while (i >= 0) {
            val d = item(i) ?: return null
            if (d == indent) return ListMove(index, end, i)
            if (d < indent) return null
            i--
        }
        return null
    }
    if (item(end) != indent) return null
    return ListMove(index, end, index + (subtreeEnd(end) - end))
}

/** [listItemMove] for document blocks. */
fun listItemMove(blocks: List<Block>, index: Int, up: Boolean): ListMove? =
    listItemMoveByIndent(blocks.map { b -> (b as? TextBlock)?.takeIf { it.style.isList }?.indent }, index, up)
