package com.example.opennotes.core.model

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

/** Relative date ranges for smart folder filters. */
@Serializable
enum class DateFilter(val days: Int) {
    @SerialName("today") Today(1),
    @SerialName("7d") Last7Days(7),
    @SerialName("30d") Last30Days(30),
    @SerialName("365d") LastYear(365),
}

@Serializable
enum class TagMatch {
    @SerialName("any") Any,
    @SerialName("all") All,
}

/**
 * Criteria of a smart folder. Every criterion that is set must match (logical AND);
 * unset criteria are ignored. An empty filter matches all notes.
 */
@Serializable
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

    fun matches(note: Candidate, now: Long): Boolean {
        if (tags.isNotEmpty()) {
            val wanted = tags.map { it.lowercase() }
            val ok = if (tagMatch == TagMatch.All) wanted.all { it in note.tags } else wanted.any { it in note.tags }
            if (!ok) return false
        }
        if (edited != null && note.updatedAt < now - edited.days * DAY_MS) return false
        if (created != null && note.createdAt < now - created.days * DAY_MS) return false
        if (hasChecklist != null && note.hasChecklist != hasChecklist) return false
        if (hasAttachments != null && note.hasAttachments != hasAttachments) return false
        if (pinned != null && note.pinned != pinned) return false
        if (hasMentions != null && note.hasMentions != hasMentions) return false
        if (folderIds.isNotEmpty() && (note.folderId ?: "") !in folderIds) return false
        return true
    }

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
        private const val DAY_MS = 24L * 60 * 60 * 1000
    }
}

@Serializable
data class SmartFolder(
    val id: String = newId(),
    val name: String,
    val filter: SmartFilter,
    val createdAt: Long,
    val updatedAt: Long,
    val deletedAt: Long? = null,
    val revision: Long = 0,
)
