package com.example.opennotes.core.model

import com.example.opennotes.ffi.DocumentInfo
import com.example.opennotes.ffi.decodeDocument
import com.example.opennotes.ffi.documentInfo
import com.example.opennotes.ffi.encodeDocument

/**
 * The content of a note, as edited in the app. Reading/writing JSON and all derived values
 * (title, preview, search text, tags …) come from the shared Rust core so every platform gets
 * identical results. See `spec/FORMAT.md`.
 */
data class NoteDocument(
    val version: Int = CURRENT_VERSION,
    val blocks: List<Block> = emptyList(),
    /** The note's own "sort checked items" choice; `null` follows the setting. */
    val sortChecked: Boolean? = null,
) {
    /** Derived values, computed once per (immutable) document by the core. */
    private val info: DocumentInfo by lazy { documentInfo(toFfi(), PREVIEW_LENGTH.toUInt()) }

    /** The first non-blank line of the note, as shown in the note list. */
    val title: String get() = info.title

    /** All text after the title line, for previews. */
    fun previewText(maxLength: Int = PREVIEW_LENGTH): String =
        if (maxLength == PREVIEW_LENGTH) info.preview else documentInfo(toFfi(), maxLength.toUInt()).preview

    /** Plain text used for full text search. */
    fun plainText(): String = info.plainText

    /** Whether the note has no content worth keeping. */
    fun isEmpty(): Boolean = info.isEmpty

    /** `#tags` used in the note, lower-cased and without the leading `#`. */
    fun tags(): Set<String> = info.tags.toCollection(LinkedHashSet())

    /** Names of people mentioned with @mentions. */
    fun mentions(): Set<String> = info.mentions.toCollection(LinkedHashSet())

    /** Attachments the note refers to, in block order: the shown image, then the original of a cropped one. */
    fun attachmentIds(): List<String> = info.attachmentIds

    /** Ids of all notes this document links to. */
    fun linkedNoteIds(): Set<String> = info.linkedNoteIds.toCollection(LinkedHashSet())

    /** `checked to total` over checklist paragraphs. */
    fun checklistProgress(): Pair<Int, Int> = info.checklistDone.toInt() to info.checklistTotal.toInt()

    /** Copy with attachment references rewritten, e.g. after importing attachments under new ids. */
    fun mapAttachmentIds(transform: (String) -> String): NoteDocument = copy(
        blocks = blocks.map {
            if (it is AttachmentBlock) {
                it.copy(
                    attachmentId = transform(it.attachmentId),
                    crop = it.crop?.let { c -> c.copy(sourceId = transform(c.sourceId)) },
                )
            } else it
        },
    )

    companion object {
        const val CURRENT_VERSION = 1
        const val PREVIEW_LENGTH = 200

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

/** Reads and writes note documents in the JSON format of `spec/FORMAT.md` (via the Rust core). */
object NoteCodec {
    fun encode(document: NoteDocument): String = encodeDocument(document.toFfi())

    /** Blank input yields a new empty note. */
    fun decode(json: String): NoteDocument = decodeDocument(json).toModel()
}
