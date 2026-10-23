package com.example.opennotes.core.text

import com.example.opennotes.ffi.cleanLinksInText
import com.example.opennotes.ffi.cleanUrl
import com.example.opennotes.ffi.detectLinks

/** A web address in text: [start]..[end] in UTF-16 offsets, [url] to open. */
data class TextLink(val start: Int, val end: Int, val url: String)

/** Links in plain text (spec/FORMAT.md, "Links in text"), via the Rust core. */
object Links {
    /** Every web address in [text]; `www.` addresses open with `https://`. */
    fun find(text: String): List<TextLink> =
        if (!mayContainLink(text)) emptyList()
        else detectLinks(text).map { TextLink(it.start.toInt(), it.end.toInt(), it.url) }

    /** The address without its tracking parameters ("Cleanup links"). */
    fun clean(url: String): String = cleanUrl(url)

    /** [text] with every address in it cleaned, for pasting. */
    fun cleanText(text: String): String = if (!mayContainLink(text)) text else cleanLinksInText(text)

    /** Cheap check that spares a call into the core for text without any address. */
    private fun mayContainLink(text: String) =
        text.contains("http", ignoreCase = true) || text.contains("www.", ignoreCase = true)
}
