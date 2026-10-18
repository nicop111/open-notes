package com.example.opennotes.core.model

import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/**
 * The content of a note. This is the canonical, platform independent representation that
 * is stored locally and – later – encrypted and synced. See `docs/FORMAT.md`.
 */
@Serializable
data class NoteDocument(
    val version: Int = CURRENT_VERSION,
    val blocks: List<Block> = emptyList(),
) {
    /** The first line of the note, as shown in the note list. */
    val title: String
        get() = lines().firstOrNull { it.isNotBlank() }?.trim().orEmpty()

    /** All text without the title line, for previews. */
    fun previewText(maxLength: Int = 200): String {
        val all = lines().filter { it.isNotBlank() }
        return all.drop(1).joinToString(" ") { it.trim() }.take(maxLength)
    }

    /** One entry per visual line of text, including table cells. */
    fun lines(): List<String> = blocks.flatMap { block ->
        when (block) {
            is TextBlock -> block.content.text.split('\n')
            is TableBlock -> block.rows.map { row -> row.cells.joinToString(" ") { it.text } }
            is AttachmentBlock -> listOf(block.caption)
            is DividerBlock, is UnknownBlock -> emptyList()
        }
    }

    /** Plain text used for full text search. */
    fun plainText(): String = lines().joinToString("\n")

    fun isEmpty(): Boolean = blocks.all {
        when (it) {
            is TextBlock -> it.content.isBlank()
            is TableBlock -> it.rows.all { row -> row.cells.all(RichText::isBlank) }
            else -> false
        }
    }

    /** `#tags` used in the note, lower-cased and without the leading `#`. */
    fun tags(): Set<String> = TAG_REGEX.findAll(plainText()).map { it.groupValues[1].lowercase() }.toSet()

    /** Names of people mentioned with @mentions. */
    fun mentions(): Set<String> = blocks.flatMap { block ->
        when (block) {
            is TextBlock -> listOf(block.content)
            is TableBlock -> block.rows.flatMap { it.cells }
            else -> emptyList()
        }
    }.flatMap { rich -> rich.spans.filter { it.mark == Mark.Mention }.mapNotNull { it.value } }.toSet()

    fun checklistProgress(): Pair<Int, Int> {
        val items = blocks.filterIsInstance<TextBlock>().filter { it.style == BlockStyle.Checklist }
        return items.count { it.checked } to items.size
    }

    /** Copy with attachment references rewritten, e.g. after importing attachments under new ids. */
    fun mapAttachmentIds(transform: (String) -> String): NoteDocument = copy(
        blocks = blocks.map { if (it is AttachmentBlock) it.copy(attachmentId = transform(it.attachmentId)) else it },
    )

    companion object {
        const val CURRENT_VERSION = 1

        private val TAG_REGEX = Regex("""(?<![\w#])#([\p{L}\p{N}_\-/]{1,64})""")

        /** A new empty note: a single title line, like Apple Notes. */
        fun new(): NoteDocument = NoteDocument(blocks = listOf(TextBlock(style = BlockStyle.Title)))

        fun fromPlainText(text: String): NoteDocument {
            val lines = text.split('\n')
            return NoteDocument(
                blocks = lines.mapIndexed { i, line ->
                    TextBlock(style = if (i == 0) BlockStyle.Title else BlockStyle.Body, content = RichText(line))
                },
            )
        }
    }
}

/** JSON configuration shared by everything that reads or writes notes. */
val NoteJson: Json = Json {
    ignoreUnknownKeys = true
    encodeDefaults = true
    explicitNulls = false
}

object NoteCodec {
    fun encode(document: NoteDocument): String = NoteJson.encodeToString(NoteDocument.serializer(), document)

    fun decode(json: String): NoteDocument =
        if (json.isBlank()) NoteDocument.new()
        else NoteJson.decodeFromString(NoteDocument.serializer(), json)
}
