package com.example.opennotes.ui.editor

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshots.SnapshotStateList
import com.example.opennotes.core.model.AttachmentBlock
import com.example.opennotes.core.model.Block
import com.example.opennotes.core.model.BlockStyle
import com.example.opennotes.core.model.DividerBlock
import com.example.opennotes.core.model.ImageCrop
import com.example.opennotes.core.model.RichText
import com.example.opennotes.core.model.TableBlock
import com.example.opennotes.core.model.TableRow
import com.example.opennotes.core.model.TextBlock
import com.example.opennotes.core.model.UnknownBlock
import com.example.opennotes.core.model.newId

/** Mutable, observable counterparts of the immutable document [Block]s. */
sealed class EditorBlock {
    abstract val id: String
    abstract fun toBlock(): Block

    companion object {
        fun from(block: Block): EditorBlock = when (block) {
            is TextBlock -> TextEditorBlock(block.id, block.style, block.indent, block.checked, RichFieldState(block.content), block.collapsed)
            is TableBlock -> TableEditorBlock(
                block.id,
                block.rows.map { row -> TableRowState(row.id, row.cells.map(::RichFieldState)) },
                block.headerRow,
            )
            is AttachmentBlock -> AttachmentEditorBlock(block.id, block.attachmentId, block.caption, block.width, block.crop)
            is DividerBlock -> DividerEditorBlock(block.id)
            is UnknownBlock -> UnknownEditorBlock(block)
        }
    }
}

class TextEditorBlock(
    override val id: String = newId(),
    style: BlockStyle = BlockStyle.Body,
    indent: Int = 0,
    checked: Boolean = false,
    val field: RichFieldState = RichFieldState(RichText.Empty),
    collapsed: Boolean = false,
) : EditorBlock() {
    var style by mutableStateOf(style)
    var collapsed by mutableStateOf(collapsed)
    var indent by mutableStateOf(indent)
    var checked by mutableStateOf(checked)

    override fun toBlock(): Block =
        TextBlock(id, style, field.rich, indent, checked && style == BlockStyle.Checklist, collapsed && style.headingLevel != null)
}

class TableRowState(val id: String = newId(), cells: List<RichFieldState>) {
    val cells: SnapshotStateList<RichFieldState> = mutableStateListOf(*cells.toTypedArray())
}

class TableEditorBlock(
    override val id: String = newId(),
    rows: List<TableRowState>,
    headerRow: Boolean = false,
) : EditorBlock() {
    val rows: SnapshotStateList<TableRowState> = mutableStateListOf(*rows.toTypedArray())
    var headerRow by mutableStateOf(headerRow)

    /** The cell that had the focus last; table actions apply to it while a menu holds the focus. */
    var lastFocused: RichFieldState? = null

    val columnCount: Int get() = rows.maxOfOrNull { it.cells.size } ?: 0

    fun position(field: RichFieldState): Pair<Int, Int>? {
        rows.forEachIndexed { r, row ->
            val c = row.cells.indexOf(field)
            if (c >= 0) return r to c
        }
        return null
    }

    fun cell(row: Int, column: Int): RichFieldState? = rows.getOrNull(row)?.cells?.getOrNull(column)

    fun insertRow(at: Int) {
        rows.add(at.coerceIn(0, rows.size), TableRowState(cells = List(columnCount.coerceAtLeast(1)) { RichFieldState(RichText.Empty) }))
    }

    fun insertColumn(at: Int) {
        for (row in rows) row.cells.add(at.coerceIn(0, row.cells.size), RichFieldState(RichText.Empty))
    }

    fun removeRow(at: Int) {
        if (at in rows.indices) rows.removeAt(at)
    }

    fun removeColumn(at: Int) {
        for (row in rows) if (at in row.cells.indices) row.cells.removeAt(at)
    }

    override fun toBlock(): Block = TableBlock(
        id = id,
        rows = rows.map { row -> TableRow(row.id, row.cells.map { it.rich }) },
        headerRow = headerRow,
    )
}

class AttachmentEditorBlock(
    override val id: String = newId(),
    attachmentId: String,
    caption: String = "",
    width: Int? = null,
    crop: ImageCrop? = null,
) : EditorBlock() {
    var attachmentId by mutableStateOf(attachmentId)
    var caption by mutableStateOf(caption)
    /** Display width in percent of the text column; `null` = natural size. */
    var width by mutableStateOf(width)
    var crop by mutableStateOf(crop)

    /** The image the crop is edited on. */
    val originalId: String get() = crop?.sourceId ?: attachmentId

    override fun toBlock(): Block = AttachmentBlock(id, attachmentId, caption, width, crop)
}

class DividerEditorBlock(override val id: String = newId()) : EditorBlock() {
    override fun toBlock(): Block = DividerBlock(id)
}

class UnknownEditorBlock(val block: UnknownBlock) : EditorBlock() {
    override val id: String get() = block.id
    override fun toBlock(): Block = block
}
