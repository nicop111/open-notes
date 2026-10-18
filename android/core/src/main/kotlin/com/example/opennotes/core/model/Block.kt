package com.example.opennotes.core.model

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonObject

/** Paragraph level style of a [TextBlock]. Mirrors the paragraph styles of Apple Notes. */
@Serializable(with = BlockStyleSerializer::class)
enum class BlockStyle(val wireName: String) {
    Title("title"),
    Heading("heading"),
    Subheading("subheading"),
    Body("body"),
    Monospaced("monospaced"),
    BulletList("bullet"),
    DashedList("dashed"),
    NumberedList("numbered"),
    Checklist("checklist"),
    Quote("quote");

    val isList: Boolean get() = this == BulletList || this == DashedList || this == NumberedList || this == Checklist

    /** Heading level for collapsible sections (0 = title), or null for non-headings. */
    val headingLevel: Int?
        get() = when (this) {
            Title -> 0
            Heading -> 1
            Subheading -> 2
            else -> null
        }

    /** Styles that are kept when pressing enter, i.e. the new line continues the list. */
    val continuesOnEnter: Boolean get() = isList || this == Quote || this == Monospaced
}

/**
 * One element of a note. Every block has a stable [id] so that a future sync engine can
 * merge concurrent edits on a per-block basis.
 */
@Serializable(with = BlockSerializer::class)
sealed interface Block {
    val id: String
}

@Serializable
@SerialName("text")
data class TextBlock(
    override val id: String = newId(),
    val style: BlockStyle = BlockStyle.Body,
    val content: RichText = RichText.Empty,
    /** Nesting depth for lists and quotes, 0..[MAX_INDENT]. */
    val indent: Int = 0,
    /** Only meaningful for [BlockStyle.Checklist]. */
    val checked: Boolean = false,
    /** Only meaningful for headings: the section below the heading is collapsed. */
    val collapsed: Boolean = false,
) : Block {
    companion object {
        const val MAX_INDENT = 6
    }
}

@Serializable
data class TableRow(
    val id: String = newId(),
    val cells: List<RichText>,
)

@Serializable
@SerialName("table")
data class TableBlock(
    override val id: String = newId(),
    val rows: List<TableRow>,
    /** Whether the first row is rendered as a header row. */
    val headerRow: Boolean = false,
) : Block {
    val columnCount: Int get() = rows.maxOfOrNull { it.cells.size } ?: 0

    companion object {
        fun empty(rows: Int = 2, columns: Int = 2) = TableBlock(
            rows = List(rows) { TableRow(cells = List(columns) { RichText.Empty }) },
        )
    }
}

/** An embedded file (image, scan, drawing …). The bytes live in the attachment store, keyed by [attachmentId]. */
@Serializable
@SerialName("attachment")
data class AttachmentBlock(
    override val id: String = newId(),
    val attachmentId: String,
    val caption: String = "",
) : Block

@Serializable
@SerialName("divider")
data class DividerBlock(
    override val id: String = newId(),
) : Block

/**
 * A block type this client does not understand (written by a newer version or another platform).
 * The raw JSON is kept so the block survives being opened and saved again.
 */
data class UnknownBlock(
    override val id: String,
    val type: String,
    val raw: JsonObject,
) : Block
