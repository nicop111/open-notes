package com.example.opennotes.core.export

import com.example.opennotes.core.model.AttachmentBlock
import com.example.opennotes.core.model.NoteDocument
import com.example.opennotes.core.model.toFfi
import com.example.opennotes.ffi.exportMarkdown

/** Converts a note to GitHub flavoured Markdown (implemented by the shared core). */
object MarkdownExporter {
    fun export(document: NoteDocument, attachmentName: (String) -> String? = { null }): String {
        val names = document.blocks.filterIsInstance<AttachmentBlock>()
            .mapNotNull { block -> attachmentName(block.attachmentId)?.let { block.attachmentId to it } }
            .toMap()
        return exportMarkdown(document.toFfi(), names)
    }
}
