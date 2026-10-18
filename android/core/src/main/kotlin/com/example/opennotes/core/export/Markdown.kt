package com.example.opennotes.core.export

import com.example.opennotes.core.model.AttachmentBlock
import com.example.opennotes.core.model.BlockStyle
import com.example.opennotes.core.model.DividerBlock
import com.example.opennotes.core.model.Mark
import com.example.opennotes.core.model.NoteDocument
import com.example.opennotes.core.model.RichText
import com.example.opennotes.core.model.TableBlock
import com.example.opennotes.core.model.TextBlock
import com.example.opennotes.core.model.UnknownBlock
import com.example.opennotes.core.text.listNumbers

/** Converts a note to GitHub flavoured Markdown. */
object MarkdownExporter {

    fun export(document: NoteDocument, attachmentName: (String) -> String? = { null }): String {
        val numbers = listNumbers(document.blocks)
        val out = StringBuilder()
        var previousWasList = false
        document.blocks.forEachIndexed { index, block ->
            val isList = block is TextBlock && block.style.isList
            if (out.isNotEmpty()) out.append(if (isList && previousWasList) "\n" else "\n\n")
            previousWasList = isList
            when (block) {
                is TextBlock -> out.append(textBlock(block, numbers[index]))
                is TableBlock -> out.append(table(block))
                is AttachmentBlock -> {
                    val name = attachmentName(block.attachmentId) ?: block.attachmentId
                    out.append("![").append(escape(block.caption)).append("](").append(name).append(')')
                }
                is DividerBlock -> out.append("---")
                is UnknownBlock -> {}
            }
        }
        return out.toString().trimEnd() + "\n"
    }

    private fun textBlock(block: TextBlock, number: Int?): String {
        val text = inline(block.content)
        val indent = "    ".repeat(block.indent)
        return when (block.style) {
            BlockStyle.Title -> "# $text"
            BlockStyle.Heading -> "## $text"
            BlockStyle.Subheading -> "### $text"
            BlockStyle.Body -> text
            BlockStyle.Monospaced -> "```\n${block.content.text}\n```"
            BlockStyle.BulletList -> "$indent* $text"
            BlockStyle.DashedList -> "$indent- $text"
            BlockStyle.NumberedList -> "$indent${number ?: 1}. $text"
            BlockStyle.Checklist -> "$indent- [${if (block.checked) "x" else " "}] $text"
            BlockStyle.Quote -> "> ".repeat(block.indent + 1) + text
        }
    }

    private fun table(block: TableBlock): String {
        val columns = block.columnCount
        if (columns == 0) return ""
        fun row(cells: List<RichText>) =
            "| " + (0 until columns).joinToString(" | ") { c ->
                cells.getOrNull(c)?.let { inline(it).replace("|", "\\|") }.orEmpty()
            } + " |"
        val lines = mutableListOf<String>()
        val rows = block.rows
        // Markdown tables always need a header row; use an empty one if the table has none.
        if (block.headerRow && rows.isNotEmpty()) {
            lines += row(rows.first().cells)
            lines += "|" + " --- |".repeat(columns)
            rows.drop(1).forEach { lines += row(it.cells) }
        } else {
            lines += row(emptyList())
            lines += "|" + " --- |".repeat(columns)
            rows.forEach { lines += row(it.cells) }
        }
        return lines.joinToString("\n")
    }

    /** Renders inline marks. Boundaries are emitted as a stack so overlapping marks stay valid. */
    fun inline(text: RichText): String {
        val rich = text.normalized()
        if (rich.spans.isEmpty()) return escape(rich.text)
        val boundaries = (rich.spans.flatMap { listOf(it.start, it.end) } + 0 + rich.length).map { it.coerceIn(0, rich.length) }.toSortedSet()
        val sb = StringBuilder()
        val points = boundaries.toList()
        for (i in 0 until points.size - 1) {
            val a = points[i]
            val b = points[i + 1]
            if (a >= b) continue
            val segment = rich.text.substring(a, b)
            val marks = rich.spans.filter { it.start <= a && it.end >= b }
            var piece = if (marks.any { it.mark == Mark.Code }) "`$segment`" else escape(segment)
            // Markdown emphasis cannot start or end with whitespace, so keep it outside.
            val leading = piece.takeWhile { it == ' ' }
            val trailing = piece.drop(leading.length).takeLastWhile { it == ' ' }
            var core = piece.substring(leading.length, piece.length - trailing.length)
            if (core.isNotEmpty()) {
                for (span in marks.sortedBy { it.mark.ordinal }) {
                    core = when (span.mark) {
                        Mark.Bold -> "**$core**"
                        Mark.Italic -> "_${core}_"
                        Mark.Strikethrough -> "~~$core~~"
                        Mark.Highlight -> "==$core=="
                        Mark.Underline -> "<u>$core</u>"
                        Mark.Link -> "[$core](${span.value.orEmpty()})"
                        Mark.Mention -> core
                        Mark.Code, Mark.Unknown -> core
                    }
                }
            }
            piece = leading + core + trailing
            sb.append(piece)
        }
        return sb.toString()
    }

    private val SPECIAL = Regex("""([\\`*_\[\]~])""")

    private fun escape(text: String): String = text.replace(SPECIAL, """\\$1""")
}
