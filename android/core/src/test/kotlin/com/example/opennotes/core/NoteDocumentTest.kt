package com.example.opennotes.core

import com.example.opennotes.core.export.MarkdownExporter
import com.example.opennotes.core.model.BlockStyle
import com.example.opennotes.core.model.DividerBlock
import com.example.opennotes.core.model.Mark
import com.example.opennotes.core.model.MarkSpec
import com.example.opennotes.core.model.NoteCodec
import com.example.opennotes.core.model.NoteDocument
import com.example.opennotes.core.model.RichText
import com.example.opennotes.core.model.TableBlock
import com.example.opennotes.core.model.TableRow
import com.example.opennotes.core.model.TextBlock
import com.example.opennotes.core.model.UnknownBlock
import com.example.opennotes.core.text.MarkdownShortcuts
import com.example.opennotes.core.text.listNumbers
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertIs

class NoteDocumentTest {
    private val doc = NoteDocument(
        blocks = listOf(
            TextBlock(id = "1", style = BlockStyle.Title, content = RichText("Groceries")),
            TextBlock(id = "2", content = RichText("Buy for the #weekend").addMark(0, 3, MarkSpec(Mark.Bold))),
            TextBlock(id = "3", style = BlockStyle.Checklist, content = RichText("Milk"), checked = true),
            TextBlock(id = "4", style = BlockStyle.Checklist, content = RichText("Eggs")),
            TableBlock(
                id = "5",
                headerRow = true,
                rows = listOf(
                    TableRow("r1", listOf(RichText("Item"), RichText("Price"))),
                    TableRow("r2", listOf(RichText("Bread"), RichText("2"))),
                ),
            ),
            DividerBlock(id = "6"),
        ),
    )

    @Test
    fun roundTrip() {
        val json = NoteCodec.encode(doc)
        assertEquals(doc, NoteCodec.decode(json))
    }

    @Test
    fun unknownBlocksAndFieldsArePreserved() {
        val json = """
            {"version":2,"blocks":[
              {"type":"text","id":"a","style":"fancy","content":{"text":"hi","spans":[{"start":0,"end":2,"type":"sparkle"}]},"future":1},
              {"type":"sketch","id":"b","strokes":[1,2,3]}
            ]}
        """.trimIndent()
        val decoded = NoteCodec.decode(json)
        val text = assertIs<TextBlock>(decoded.blocks[0])
        assertEquals(BlockStyle.Body, text.style)
        assertEquals(RichText("hi"), text.content.normalized())
        val unknown = assertIs<UnknownBlock>(decoded.blocks[1])
        assertEquals("sketch", unknown.type)
        val again = NoteCodec.decode(NoteCodec.encode(decoded))
        assertEquals(unknown, again.blocks[1])
    }

    @Test
    fun derivedText() {
        assertEquals("Groceries", doc.title)
        assertEquals(setOf("weekend"), doc.tags())
        assertEquals(1 to 2, doc.checklistProgress())
        assertEquals("Buy for the #weekend Milk Eggs Item Price Bread 2", doc.previewText())
    }

    @Test
    fun numbering() {
        val blocks = listOf(
            TextBlock(style = BlockStyle.NumberedList),
            TextBlock(style = BlockStyle.NumberedList, indent = 1),
            TextBlock(style = BlockStyle.NumberedList, indent = 1),
            TextBlock(style = BlockStyle.NumberedList),
            TextBlock(style = BlockStyle.Body),
            TextBlock(style = BlockStyle.NumberedList),
        )
        assertEquals(listOf(1, 1, 2, 2, null, 1), listNumbers(blocks))
    }

    @Test
    fun shortcuts() {
        assertEquals(2 to BlockStyle.DashedList, MarkdownShortcuts.match("- "))
        assertEquals(3 to BlockStyle.Checklist, MarkdownShortcuts.match("[] buy"))
        assertEquals(null, MarkdownShortcuts.match("-x"))
    }

    @Test
    fun markdown() {
        val md = MarkdownExporter.export(doc)
        assertEquals(
            """
            # Groceries

            **Buy** for the #weekend

            - [x] Milk
            - [ ] Eggs

            | Item | Price |
            | --- | --- |
            | Bread | 2 |

            ---
            
            """.trimIndent(),
            md,
        )
    }

    @Test
    fun collapsedSections() {
        val blocks = listOf(
            TextBlock(style = BlockStyle.Heading, collapsed = true),
            TextBlock(),
            TextBlock(style = BlockStyle.Subheading),
            TextBlock(),
            TextBlock(style = BlockStyle.Heading),
            TextBlock(),
        )
        assertEquals(listOf(false, true, true, true, false, false), com.example.opennotes.core.text.hiddenByCollapse(blocks).toList())
    }
}
