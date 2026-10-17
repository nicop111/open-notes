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
