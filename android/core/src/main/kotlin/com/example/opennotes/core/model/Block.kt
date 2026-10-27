package com.example.opennotes.core.model

/** Paragraph level style of a [TextBlock]. Mirrors the paragraph styles of Apple Notes. */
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
sealed interface Block {
    val id: String
}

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

data class TableRow(
    val id: String = newId(),
    val cells: List<RichText>,
)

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
data class AttachmentBlock(
    override val id: String = newId(),
    val attachmentId: String,
    val caption: String = "",
    /** Display width of an image in percent of the text column; `null` = natural size. */
    val width: Int? = null,
    /** Set when [attachmentId] is a cropped copy of another image. */
    val crop: ImageCrop? = null,
) : Block {
    /** [width] clamped to the valid range (FORMAT.md). */
    val displayWidth: Int? get() = width?.coerceIn(MIN_IMAGE_WIDTH, 100)

    /** The image to edit the crop on: the original if this block shows a cropped copy. */
    val originalId: String get() = crop?.sourceId ?: attachmentId

    companion object {
        const val MIN_IMAGE_WIDTH = 10
    }
}

/**
 * How an image was cut out of its original (FORMAT.md, "Cropped images"): [corners] are the
 * x, y pixel positions of top left, top right, bottom right and bottom left in the upright original.
 */
data class ImageCrop(
    val sourceId: String,
    val corners: List<Long>,
) {
    init {
        require(corners.size == 8) { "a crop needs 8 corner coordinates" }
    }
}

data class DividerBlock(
    override val id: String = newId(),
) : Block

/**
 * A block type this client does not understand (written by a newer version or another platform).
 * The complete JSON object is kept so the block survives being opened and saved again.
 */
data class UnknownBlock(
    override val id: String,
    val type: String,
    val rawJson: String,
) : Block
