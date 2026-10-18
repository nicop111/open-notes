package com.example.opennotes.core

import com.example.opennotes.core.model.Mark
import com.example.opennotes.core.model.MarkSpec
import com.example.opennotes.core.model.RichText
import com.example.opennotes.core.model.Span
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class RichTextTest {
    private val bold = MarkSpec(Mark.Bold)
    private fun formula(text: String, vararg ranges: Pair<Int, Int>) =
        RichText(text, ranges.map { Span(it.first, it.second, Mark.Math) })

    @Test
    fun touchingFormulasStaySeparate() {
        val t = formula("x^2y_1", 0 to 3, 3 to 6).normalized()
        assertEquals(listOf(Span(0, 3, Mark.Math), Span(3, 6, Mark.Math)), t.spans)
        assertEquals(listOf(Span(0, 6, Mark.Math)), formula("x^2y_1", 0 to 4, 3 to 6).normalized().spans)
    }

    @Test
    fun backspaceAfterFormulaRemovesIt() {
        // "a x^{2} b" with the formula at 2..7; backspace at 7 deletes "}".
        val t = formula("a x^{2} b", 2 to 7)
        val r = t.withText("a x^{2 b", cursor = 6)
        assertEquals("a  b", r.text)
        assertEquals(emptyList(), r.spans)
    }

    @Test
    fun ambiguousDeletionUsesTheCursor() {
        // Deleting the space after "}}" must not eat the formula's last "}".
        val t = formula("a}} b", 1 to 3)
        assertEquals(formula("a}}b", 1 to 3), t.withText("a}}b", cursor = 3))
    }

    @Test
    fun typingNextToFormulaDoesNotExtendIt() {
        val t = formula("x^2", 0 to 3)
        assertEquals(formula("x^2 ", 0 to 3), t.withText("x^2 ", cursor = 4))
        assertEquals(formula("ax^2", 1 to 4), t.withText("ax^2", cursor = 1))
    }

    @Test
    fun textInsertedInsideFormulaGoesAfterIt() {
        val t = formula("x^2", 0 to 3)
        assertEquals(formula("x^2!", 0 to 3), t.withText("x^!2", cursor = 3))
    }

    @Test
    fun formulasSurviveClearFormattingAndSnapping() {
        val t = formula("ab x^2", 3 to 6).addMark(0, 6, bold)
        assertEquals(formula("ab x^2", 3 to 6), t.clearFormatting(0, 6))
        assertEquals(6, t.snapOutOfFormula(4, forward = true))
        assertEquals(3, t.snapOutOfFormula(5, forward = false))
        assertEquals(2, t.snapOutOfFormula(2, forward = true))
        assertEquals(formula("a \\pi b", 2 to 5), RichText("a  b").withFormula(2, 2, "\\pi"))
    }

    @Test
    fun typingInsideBoldExtendsIt() {
        val t = RichText("hello world").addMark(0, 5, bold)
        val r = t.withText("helXlo world")
        assertEquals(listOf(Span(0, 6, Mark.Bold)), r.spans)
    }

    @Test
    fun typingDirectlyAfterBoldContinuesBold() {
        val t = RichText("hello world").addMark(0, 5, bold)
        assertEquals(listOf(Span(0, 6, Mark.Bold)), t.withText("helloX world").spans)
    }

    @Test
    fun typingBeforeBoldDoesNotBold() {
        val t = RichText("hello world").addMark(6, 11, bold)
        assertEquals(listOf(Span(7, 12, Mark.Bold)), t.withText("hello Xworld").spans)
    }

    @Test
    fun explicitTypingMarksOverrideInheritance() {
        val t = RichText("hello").addMark(0, 5, bold)
        val r = t.withText("hello!", typingMarks = emptySet())
        assertEquals(listOf(Span(0, 5, Mark.Bold)), r.spans)
        val r2 = RichText("ab").withText("aXb", typingMarks = setOf(MarkSpec(Mark.Italic)))
        assertEquals(listOf(Span(1, 2, Mark.Italic)), r2.spans)
    }

    @Test
    fun deletingShrinksAndRemovesSpans() {
        val t = RichText("hello world").addMark(3, 8, bold)
        assertEquals(listOf(Span(3, 4, Mark.Bold)), t.replace(4, 8, "").spans)
        assertEquals(listOf(Span(2, 3, Mark.Bold)), t.replace(2, 7, "").spans)
        assertTrue(t.replace(2, 9, "").spans.isEmpty())
    }

    @Test
    fun replacingSelectionInsideSpanKeepsSpanAroundIt() {
        val t = RichText("abcdef").addMark(0, 6, bold)
        val r = t.replace(2, 4, "XYZ")
        assertEquals(listOf(Span(0, 7, Mark.Bold)), r.spans)
        assertEquals("abXYZef", r.text)
    }

    @Test
    fun toggleMark() {
        val t = RichText("hello world")
        val b = t.toggleMark(0, 5, Mark.Bold)
        assertTrue(b.hasMark(0, 5, Mark.Bold))
        assertFalse(b.hasMark(0, 6, Mark.Bold))
        val partial = b.toggleMark(0, 11, Mark.Bold)
        assertEquals(listOf(Span(0, 11, Mark.Bold)), partial.spans)
        assertTrue(partial.toggleMark(0, 11, Mark.Bold).spans.isEmpty())
        val middle = partial.toggleMark(3, 5, Mark.Bold)
        assertEquals(listOf(Span(0, 3, Mark.Bold), Span(5, 11, Mark.Bold)), middle.spans)
    }

    @Test
    fun splitAndJoin() {
        val t = RichText("hello world").addMark(3, 8, bold)
        val (a, b) = t.splitAt(5)
        assertEquals(RichText("hello", listOf(Span(3, 5, Mark.Bold))), a)
        assertEquals(RichText(" world", listOf(Span(0, 3, Mark.Bold))), b)
        assertEquals(t, a + b)
    }

    @Test
    fun linksDoNotExtendWhenTypingAfterThem() {
        val t = RichText("see docs").addMark(4, 8, MarkSpec(Mark.Link, "https://example.com"))
        assertEquals(listOf(Span(4, 8, Mark.Link, "https://example.com")), t.withText("see docs!").spans)
    }

    @Test
    fun linkValueReplacesPreviousLink() {
        val t = RichText("abc").addMark(0, 3, MarkSpec(Mark.Link, "a")).addMark(1, 2, MarkSpec(Mark.Link, "b"))
        assertEquals(
            listOf(Span(0, 1, Mark.Link, "a"), Span(1, 2, Mark.Link, "b"), Span(2, 3, Mark.Link, "a")),
            t.spans,
        )
    }
}
