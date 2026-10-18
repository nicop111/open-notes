package com.example.opennotes.core.model

/** Links between notes are ordinary [Mark.Link] spans with this URL scheme. */
const val NOTE_LINK_PREFIX = "opennotes://note/"

fun noteLinkUrl(noteId: String): String = NOTE_LINK_PREFIX + noteId

/** The linked note id, or null if [url] is not a note link. */
fun noteIdFromLink(url: String): String? = url.takeIf { it.startsWith(NOTE_LINK_PREFIX) }?.removePrefix(NOTE_LINK_PREFIX)
