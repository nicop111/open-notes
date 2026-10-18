package com.example.opennotes.core.model

/** Links between notes are ordinary [Mark.Link] spans with this URL scheme. */
const val NOTE_LINK_PREFIX = "opennotes://note/"

fun noteLinkUrl(noteId: String): String = NOTE_LINK_PREFIX + noteId

/** The linked note id, or null if [url] is not a note link. */
fun noteIdFromLink(url: String): String? = url.takeIf { it.startsWith(NOTE_LINK_PREFIX) }?.removePrefix(NOTE_LINK_PREFIX)

/** Ids of all notes this document links to. */
fun NoteDocument.linkedNoteIds(): Set<String> = blocks.flatMap { block ->
    when (block) {
        is TextBlock -> listOf(block.content)
        is TableBlock -> block.rows.flatMap { it.cells }
        else -> emptyList()
    }
}.flatMap { rich -> rich.spans.filter { it.mark == Mark.Link }.mapNotNull { it.value?.let(::noteIdFromLink) } }.toSet()
