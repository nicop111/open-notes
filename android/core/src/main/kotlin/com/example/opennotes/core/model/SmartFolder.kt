package com.example.opennotes.core.model

import com.example.opennotes.ffi.decodeSmartFilter
import com.example.opennotes.ffi.encodeSmartFilter
import com.example.opennotes.ffi.smartFilterMatches

/** Relative date ranges for smart folder filters. */
enum class DateFilter(val days: Int) {
    Today(1),
    Last7Days(7),
    Last30Days(30),
    LastYear(365),
}

enum class TagMatch {
    Any,
    All,
}

/**
 * Criteria of a smart folder. Every criterion that is set must match (logical AND);
 * unset criteria are ignored. An empty filter matches all notes.
 */
data class SmartFilter(
    val tags: List<String> = emptyList(),
    val tagMatch: TagMatch = TagMatch.Any,
    val edited: DateFilter? = null,
    val created: DateFilter? = null,
    val hasChecklist: Boolean? = null,
    val hasAttachments: Boolean? = null,
    val pinned: Boolean? = null,
    /** Notes with @mentions. */
    val hasMentions: Boolean? = null,
    /** Restrict to these folders; `""` stands for the default "Notes" folder. */
    val folderIds: List<String> = emptyList(),
) {
    /** Facts about a note needed to evaluate the filter. */
    data class Candidate(
        val folderId: String?,
        val tags: Set<String>,
        val createdAt: Long,
        val updatedAt: Long,
        val hasChecklist: Boolean,
        val hasAttachments: Boolean,
        val pinned: Boolean,
        val hasMentions: Boolean = false,
    )

    /** Evaluated by the shared core, so smart folders match the same notes on every platform. */
    fun matches(note: Candidate, now: Long): Boolean = smartFilterMatches(toFfi(), note.toFfi(), now)

    /** The JSON form stored in the database and in backups. */
    fun toJson(): String = encodeSmartFilter(toFfi())

    /** Short human readable description, e.g. "#work · edited in the last 7 days". */
    fun describe(): String = buildList {
        if (tags.isNotEmpty()) add(tags.joinToString(if (tagMatch == TagMatch.All) " and " else " or ") { "#$it" })
        edited?.let { add("edited ${it.label()}") }
        created?.let { add("created ${it.label()}") }
        hasChecklist?.let { add(if (it) "with checklists" else "without checklists") }
        hasAttachments?.let { add(if (it) "with attachments" else "without attachments") }
        pinned?.let { add(if (it) "pinned" else "not pinned") }
        hasMentions?.let { add(if (it) "with mentions" else "without mentions") }
        if (folderIds.isNotEmpty()) add("in ${folderIds.size} folder${if (folderIds.size > 1) "s" else ""}")
    }.joinToString(" · ").ifEmpty { "All notes" }

    private fun DateFilter.label() = when (this) {
        DateFilter.Today -> "today"
        DateFilter.Last7Days -> "in the last 7 days"
        DateFilter.Last30Days -> "in the last 30 days"
        DateFilter.LastYear -> "in the last year"
    }

    companion object {
        fun fromJson(json: String): SmartFilter = decodeSmartFilter(json).toModel()
    }
}

data class SmartFolder(
    val id: String = newId(),
    val name: String,
    val filter: SmartFilter,
    val createdAt: Long,
    val updatedAt: Long,
    val deletedAt: Long? = null,
    val revision: Long = 0,
)
