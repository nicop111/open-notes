package com.example.opennotes.core.model

/**
 * Inline formatting that can be applied to a range of characters.
 *
 * [wireName] is the name in the JSON format; spans of unknown types are dropped when a note is
 * read, so older clients keep working instead of failing to open the note.
 */
enum class Mark(val wireName: String) {
    Bold("bold"),
    Italic("italic"),
    Underline("underline"),
    Strikethrough("strike"),
    Code("code"),
    Highlight("highlight"),
    Link("link"),
    /** A mention of a person; the value is the display name. */
    Mention("mention"),
    /** An inline formula; the covered text is its LaTeX source. Edited only as a whole. */
    Math("math");

    /** Marks that identify a whole thing (a link target, a person, a formula) rather than a text style. */
    val isAtomic: Boolean get() = this == Link || this == Mention || this == Math

}

/**
 * A formatted range `[start, end)` of a [RichText].
 *
 * Offsets are UTF-16 code units, which is the native string indexing of Kotlin/JVM,
 * JavaScript and Foundation (NSString), so they can be used unchanged on every platform.
 *
 * [value] carries mark specific data: the URL for [Mark.Link], an optional color name for
 * [Mark.Highlight].
 */
data class Span(
    val start: Int,
    val end: Int,
    val mark: Mark,
    val value: String? = null,
) {
    val isEmpty: Boolean get() = end <= start
    fun overlaps(from: Int, to: Int): Boolean = start < to && from < end
}

/** A mark together with its value, e.g. a link with its URL. */
data class MarkSpec(val mark: Mark, val value: String? = null) {
    override fun toString(): String = if (value == null) mark.wireName else "${mark.wireName}($value)"
}

/** Plain text plus a list of formatted ranges. Immutable; every operation returns a copy. */
data class RichText(
    val text: String = "",
    val spans: List<Span> = emptyList(),
) {
    val length: Int get() = text.length

    fun isBlank(): Boolean = text.isBlank()

    /** Marks that cover every character of `[start, end)`. For an empty range, the marks of the preceding character. */
    fun marksIn(start: Int, end: Int): Set<MarkSpec> {
        if (start >= end) return marksAt(start)
        return spans.filter { it.start <= start && it.end >= end }
            .map { MarkSpec(it.mark, it.value) }
            .toSet()
    }

    /** The marks that continue when typing at [offset]: those of the character before it. */
    fun marksAt(offset: Int): Set<MarkSpec> {
        if (offset <= 0) return spans.filter { it.start == 0 && it.end > 0 && !it.mark.isAtomic }
            .map { MarkSpec(it.mark, it.value) }.toSet()
        return spans.filter { it.start < offset && it.end >= offset }
            // Links and mentions do not grow when typing directly after them.
            .filterNot { it.mark.isAtomic && it.end == offset }
            .map { MarkSpec(it.mark, it.value) }
            .toSet()
    }

    fun hasMark(start: Int, end: Int, mark: Mark): Boolean = marksIn(start, end).any { it.mark == mark }

    fun addMark(start: Int, end: Int, spec: MarkSpec): RichText {
        if (start >= end) return this
        // Only one value per mark type for a given character (e.g. one link URL).
        val cleared = removeMark(start, end, spec.mark)
        return cleared.copy(spans = cleared.spans + Span(start, end, spec.mark, spec.value)).normalized()
    }

    fun removeMark(start: Int, end: Int, mark: Mark): RichText {
        if (start >= end) return this
        val result = ArrayList<Span>(spans.size + 1)
        for (span in spans) {
            if (span.mark != mark || !span.overlaps(start, end)) {
                result += span
                continue
            }
            if (span.start < start) result += span.copy(end = start)
            if (span.end > end) result += span.copy(start = end)
        }
        return copy(spans = result).normalized()
    }

    /** Adds [mark] to the range unless the whole range already has it, in which case it is removed. */
    fun toggleMark(start: Int, end: Int, mark: Mark, value: String? = null): RichText =
        if (hasMark(start, end, mark)) removeMark(start, end, mark) else addMark(start, end, MarkSpec(mark, value))

    /** Removes all formatting; formulas are content and stay. */
    fun clearFormatting(start: Int, end: Int): RichText =
        Mark.entries.filter { it != Mark.Math }.fold(this) { acc, mark -> acc.removeMark(start, end, mark) }

    /**
     * Replaces the text with [newText], keeping spans attached to the characters they formatted.
     *
     * The change is detected as the region between the common prefix and suffix of the old and
     * new text; [cursor] (the cursor after the edit, if known) resolves ambiguous cases like
     * deleting one of two equal characters. Inserted characters receive [typingMarks], or – when
     * null – the marks of the character preceding the insertion point.
     *
     * Formulas ([Mark.Math]) are edited as a whole: a change that touches part of one removes
     * all of it (e.g. backspace after a formula), and text inserted inside one goes after it.
     */
    fun withText(newText: String, typingMarks: Set<MarkSpec>? = null, cursor: Int? = null): RichText {
        if (newText == text) return this
        val oldText = text
        val maxPrefix = minOf(oldText.length, newText.length)
        var prefix = 0
        while (prefix < maxPrefix && oldText[prefix] == newText[prefix]) prefix++
        if (cursor != null) prefix = minOf(prefix, cursor.coerceAtLeast(0))
        var suffix = 0
        while (suffix < maxPrefix - prefix &&
            oldText[oldText.length - 1 - suffix] == newText[newText.length - 1 - suffix]
        ) suffix++

        var start = prefix
        var removedEnd = oldText.length - suffix
        val inserted = newText.substring(prefix, newText.length - suffix)
        for (formula in spans.filter { it.mark == Mark.Math }) {
            if (start == removedEnd) {
                if (start > formula.start && start < formula.end) {
                    start = formula.end
                    removedEnd = formula.end
                }
            } else if (start < formula.end && removedEnd > formula.start) {
                start = minOf(start, formula.start)
                removedEnd = maxOf(removedEnd, formula.end)
            }
        }
        return replace(start, removedEnd, inserted, typingMarks)
    }

    /** The formula span strictly containing [offset] (not at its edges), if any. */
    fun formulaAround(offset: Int): Span? =
        spans.firstOrNull { it.mark == Mark.Math && offset > it.start && offset < it.end }

    /** Moves [offset] out of a formula: to its end when [forward], else to its start. */
    fun snapOutOfFormula(offset: Int, forward: Boolean): Int =
        formulaAround(offset)?.let { if (forward) it.end else it.start } ?: offset

    /** Replaces `[start, end)` with a formula of [source]. */
    fun withFormula(start: Int, end: Int, source: String): RichText =
        replace(start, end, source, typingMarks = emptySet())
            .addMark(start, start + source.length, MarkSpec(Mark.Math))

    /** Replaces `[start, end)` with [insert]. See [withText] for how marks are assigned. */
    fun replace(start: Int, end: Int, insert: String, typingMarks: Set<MarkSpec>? = null): RichText {
        val delta = insert.length - (end - start)
        val marks = typingMarks ?: marksAt(start)

        fun map(x: Int): Int = when {
            x <= start -> x
            x >= end -> x + delta
            else -> start
        }

        val shifted = ArrayList<Span>(spans.size + marks.size)
        for (span in spans) {
            val a = map(span.start)
            val b = map(span.end)
            if (insert.isEmpty() || b <= start || a >= start + insert.length) {
                shifted += span.copy(start = a, end = b)
            } else {
                // The span would cover the inserted characters; keep only the parts outside them.
                if (a < start) shifted += span.copy(start = a, end = start)
                if (b > start + insert.length) shifted += span.copy(start = start + insert.length, end = b)
            }
        }
        if (insert.isNotEmpty()) {
            for (spec in marks) shifted += Span(start, start + insert.length, spec.mark, spec.value)
        }
        val newText = text.substring(0, start) + insert + text.substring(end)
        return RichText(newText, shifted).normalized()
    }

    fun subText(start: Int, end: Int = length): RichText {
        val s = start.coerceIn(0, length)
        val e = end.coerceIn(s, length)
        val clipped = spans.mapNotNull { span ->
            val a = maxOf(span.start, s)
            val b = minOf(span.end, e)
            if (b > a) span.copy(start = a - s, end = b - s) else null
        }
        return RichText(text.substring(s, e), clipped).normalized()
    }

    fun splitAt(offset: Int): Pair<RichText, RichText> = subText(0, offset) to subText(offset)

    operator fun plus(other: RichText): RichText {
        val shift = length
        return RichText(
            text + other.text,
            spans + other.spans.map { it.copy(start = it.start + shift, end = it.end + shift) },
        ).normalized()
    }

    /** Sorted, clamped, without empty spans and with touching spans of the same mark merged. */
    fun normalized(): RichText {
        if (spans.isEmpty()) return this
        val len = text.length
        val merged = spans
            .asSequence()
            .map { it.copy(start = it.start.coerceIn(0, len), end = it.end.coerceIn(0, len)) }
            .filterNot { it.isEmpty }
            .groupBy { MarkSpec(it.mark, it.value) }
            .flatMap { (_, group) ->
                val sorted = group.sortedBy { it.start }
                val out = ArrayList<Span>()
                for (span in sorted) {
                    val last = out.lastOrNull()
                    // Each formula is its own span: touching math spans stay separate.
                    val joins = last != null && (span.start < last.end || (span.start == last.end && span.mark != Mark.Math))
                    if (last != null && joins) {
                        out[out.lastIndex] = last.copy(end = maxOf(last.end, span.end))
                    } else {
                        out += span
                    }
                }
                out
            }
            .sortedWith(compareBy({ it.start }, { it.end }, { it.mark.ordinal }))
        return if (merged == spans) this else copy(spans = merged)
    }

    companion object {
        val Empty = RichText()
        fun plain(text: String) = RichText(text)
    }
}
