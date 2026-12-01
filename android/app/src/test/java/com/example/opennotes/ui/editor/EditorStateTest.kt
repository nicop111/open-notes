package com.example.opennotes.ui.editor

import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import com.example.opennotes.core.model.AttachmentBlock
import com.example.opennotes.core.model.BlockStyle
import com.example.opennotes.core.model.Mark
import com.example.opennotes.core.model.NoteDocument
import com.example.opennotes.core.model.RichText
import com.example.opennotes.core.model.TableBlock
import com.example.opennotes.core.model.TextBlock
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertIs
import kotlin.test.assertTrue

class EditorStateTest {
    private fun doc(vararg blocks: TextBlock) = NoteDocument(blocks = blocks.toList())

    private fun EditorState.text(i: Int) = (blocks[i] as TextEditorBlock).field.rich.text
    private fun EditorState.style(i: Int) = (blocks[i] as TextEditorBlock).style
    private fun EditorState.block(i: Int) = blocks[i] as TextEditorBlock

    /** Simulates the user typing [insert] at [cursor] in paragraph [i]. */
    private fun EditorState.type(i: Int, cursor: Int, insert: String) {
        val b = block(i)
        val t = b.field.rich.text
        val newText = t.substring(0, cursor) + insert + t.substring(cursor)
        val c = cursor + insert.length + 1
        onParagraphValueChange(b, TextFieldValue(SENTINEL + newText, TextRange(c)))
    }

    private fun EditorState.backspaceAtStart(i: Int) {
        val b = block(i)
        onParagraphValueChange(b, TextFieldValue(b.field.rich.text, TextRange(0)))
    }

    @Test
    fun enterSplitsParagraphAndTitleContinuesAsBody() {
        val s = EditorState(doc(TextBlock(style = BlockStyle.Title, content = RichText("Hello world"))))
        s.type(0, 5, "\n")
        assertEquals("Hello", s.text(0))
        assertEquals(" world", s.text(1))
        assertEquals(BlockStyle.Body, s.style(1))
    }

    @Test
    fun enterContinuesListAndExitsOnEmptyItem() {
        val s = EditorState(doc(TextBlock(style = BlockStyle.Checklist, content = RichText("Milk"))))
        s.type(0, 4, "\n")
        assertEquals(BlockStyle.Checklist, s.style(1))
        s.type(1, 0, "\n")
        assertEquals(BlockStyle.Body, s.style(1))
        assertEquals(2, s.blocks.size)
    }

    @Test
    fun backspaceRemovesListStyleThenMerges() {
        val s = EditorState(
            doc(
                TextBlock(content = RichText("Hello")),
                TextBlock(style = BlockStyle.BulletList, content = RichText(" world")),
            ),
        )
        s.backspaceAtStart(1)
        assertEquals(BlockStyle.Body, s.style(1))
        s.backspaceAtStart(1)
        assertEquals(1, s.blocks.size)
        assertEquals("Hello world", s.text(0))
    }

    @Test
    fun markdownShortcutConvertsParagraph() {
        val s = EditorState(doc(TextBlock(content = RichText("-"))))
        s.type(0, 1, " ")
        assertEquals(BlockStyle.DashedList, s.style(0))
        assertEquals("", s.text(0))
    }

    @Test
    fun pastingMultipleLinesCreatesBlocks() {
        val s = EditorState(doc(TextBlock(content = RichText("ab"))))
        s.type(0, 1, "1\n2\n3")
        assertEquals(listOf("a1", "2", "3b"), (0..2).map { s.text(it) })
    }

    @Test
    fun typingMarksApplyToNextCharacters() {
        val s = EditorState(doc(TextBlock(content = RichText("a"))))
        s.onFocusChanged(s.block(0).field, true)
        s.block(0).field.selection = TextRange(1)
        s.toggleMark(Mark.Bold)
        s.type(0, 1, "b")
        assertTrue(s.block(0).field.rich.hasMark(1, 2, Mark.Bold))
        assertTrue(!s.block(0).field.rich.hasMark(0, 1, Mark.Bold))
    }

    @Test
    fun insertTableSplitsAtCursorAndKeepsTrailingParagraph() {
        val s = EditorState(doc(TextBlock(content = RichText("abcd"))))
        s.onFocusChanged(s.block(0).field, true)
        s.block(0).field.selection = TextRange(2)
        s.insertTable(2, 2)
        val doc = s.toDocument()
        assertEquals("ab", (doc.blocks[0] as TextBlock).content.text)
        assertIs<TableBlock>(doc.blocks[1])
        assertEquals("cd", (doc.blocks[2] as TextBlock).content.text)
    }

    @Test
    fun undoRestoresPreviousDocument() {
        val s = EditorState(doc(TextBlock(content = RichText("a"))))
        s.type(0, 1, "b")
        s.recordHistory()
        s.type(0, 2, "c")
        s.undo()
        assertEquals("ab", s.text(0))
        s.undo()
        assertEquals("a", s.text(0))
        s.redo()
        assertEquals("ab", s.text(0))
    }

    @Test
    fun removedImageComesBackWithUndoAndCanPointAtItsCopy() {
        val s = EditorState(NoteDocument(blocks = listOf(TextBlock(content = RichText("a")), AttachmentBlock(attachmentId = "old"))))
        s.removeBlock(s.blocks.first { it is AttachmentEditorBlock })
        s.recordHistory()
        s.undo()
        assertEquals(listOf("old"), s.toDocument().blocks.filterIsInstance<AttachmentBlock>().map { it.attachmentId })
        // The deleted attachment was revived as a copy: the block follows, the history stays.
        s.remapAttachments(mapOf("old" to "copy"))
        assertEquals(listOf("copy"), s.toDocument().blocks.filterIsInstance<AttachmentBlock>().map { it.attachmentId })
        assertTrue(s.canRedo)
    }

    @Test
    fun atSignAtWordStartRequestsMentionAndInsertsIt() {
        val s = EditorState(doc(TextBlock(content = RichText("Ask"))))
        s.type(0, 3, " ")
        s.type(0, 4, "@")
        val request = s.mentionRequest!!
        s.insertMention(request, "Ada Lovelace")
        assertEquals("Ask @Ada Lovelace ", s.text(0))
        assertTrue(s.block(0).field.rich.hasMark(4, 17, Mark.Mention))
        assertEquals(setOf("Ada Lovelace"), s.toDocument().mentions())
        // An e-mail address does not trigger a mention.
        val t = EditorState(doc(TextBlock(content = RichText("me"))))
        t.type(0, 2, "@")
        assertEquals(null, t.mentionRequest)
    }

    @Test
    fun textSelectionAcrossParagraphs() {
        fun state() = EditorState(
            doc(
                TextBlock(id = "a", content = RichText("Hello world")),
                TextBlock(id = "b", content = RichText("middle")),
                TextBlock(id = "c", content = RichText("the end")),
            ),
        )
        val s = state()
        s.startSelection()
        // From "world" in the first paragraph to "the" in the last, selected backwards.
        s.selectText(EditorState.TextPosition("c", 3), EditorState.TextPosition("a", 6))
        assertEquals("world\nmiddle\nthe", s.selectedPlainText())
        s.toggleMark(Mark.Bold)
        assertTrue(s.block(0).field.rich.hasMark(6, 11, Mark.Bold))
        assertTrue(!s.block(0).field.rich.hasMark(0, 6, Mark.Bold))
        assertTrue(s.block(1).field.rich.hasMark(0, 6, Mark.Bold))
        assertTrue(s.block(2).field.rich.hasMark(0, 3, Mark.Bold))
        assertTrue(!s.block(2).field.rich.hasMark(3, 7, Mark.Bold))

        val d = state()
        d.startSelection()
        d.selectText(EditorState.TextPosition("a", 6), EditorState.TextPosition("c", 4))
        d.deleteSelected()
        assertEquals("Hello end", d.text(0))
        assertEquals(1, d.blocks.size)
    }

    @Test
    fun selectionAcrossChecklistAndBulletItems() {
        fun state() = EditorState(
            doc(
                TextBlock(id = "a", style = BlockStyle.Checklist, content = RichText("milk")),
                TextBlock(id = "b", style = BlockStyle.Checklist, content = RichText("eggs")),
                TextBlock(id = "c", style = BlockStyle.Checklist, content = RichText("bread")),
                TextBlock(id = "d", style = BlockStyle.BulletList, content = RichText("call Ada")),
            ),
        )
        // Several whole items at once: copy them …
        val s = state()
        s.startSelection()
        s.selectText(EditorState.TextPosition("a", 0), EditorState.TextPosition("d", 4))
        assertEquals("milk\neggs\nbread\ncall", s.selectedPlainText())
        // … or delete them; the rest of the last item stays.
        s.deleteSelected()
        assertEquals(1, s.blocks.size)
        assertEquals(" Ada", s.text(0))

        // From the middle of one item to the middle of another: one item remains.
        val m = state()
        m.startSelection()
        m.selectText(EditorState.TextPosition("a", 2), EditorState.TextPosition("c", 2))
        m.deleteSelected()
        assertEquals(listOf("miead", "call Ada"), m.blocks.indices.map { m.text(it) })
        assertEquals(BlockStyle.Checklist, m.style(0))
    }

    @Test
    fun slashMenuOnAnEmptyLine() {
        val s = EditorState(doc(TextBlock(id = "a", content = RichText("Notes")), TextBlock(id = "b", content = RichText(""))))
        s.type(1, 0, "/")
        assertEquals("", s.slashRequest?.query)
        s.type(1, 1, "che")
        assertEquals("che", s.slashRequest?.query)
        val commands = com.example.opennotes.ffi.slashCommands("che")
        assertEquals(listOf("checklist"), commands.map { it.id })
        assertEquals(null, s.applySlash(commands.single()))
        assertEquals(BlockStyle.Checklist, s.style(1))
        assertEquals("", s.text(1))
        assertEquals(null, s.slashRequest)

        // Inserts the screen starts come back by id; the typed text is gone.
        s.type(1, 0, "/ima")
        val image = com.example.opennotes.ffi.slashCommands("ima").single()
        assertEquals("image", s.applySlash(image))
        assertEquals("", s.text(1))

        // Closed with the back gesture: stays closed for this text, opens again after typing.
        s.type(1, 0, "/")
        s.dismissSlash()
        assertEquals(null, s.slashRequest)
        s.type(1, 1, "q")
        assertEquals("q", s.slashRequest?.query)

        // Not in the middle of text.
        s.type(0, 5, " /")
        assertEquals(null, s.slashRequest)
    }

    @Test
    fun paragraphLookupConvertsRootBoundsToColumnCoordinates() {
        val s = EditorState(doc(TextBlock(id = "a", content = RichText("One")), TextBlock(id = "b", content = RichText("Two"))))
        // The fields report root coordinates; the column starts below the top bar.
        s.columnOrigin = androidx.compose.ui.geometry.Offset(0f, 200f)
        s.paragraphBounds["a"] = 200f..260f
        s.paragraphBounds["b"] = 260f..320f
        assertEquals("a", s.textParagraphAt(10f))
        assertEquals("b", s.textParagraphAt(90f))
        assertEquals(null, s.textParagraphAt(150f))
        assertEquals("b", s.paragraphAt(150f))
    }
}
