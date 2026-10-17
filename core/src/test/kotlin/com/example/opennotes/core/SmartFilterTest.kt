package com.example.opennotes.core

import com.example.opennotes.core.model.DateFilter
import com.example.opennotes.core.model.SmartFilter
import com.example.opennotes.core.model.TagMatch
import kotlin.test.Test
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class SmartFilterTest {
    private val day = 24L * 60 * 60 * 1000
    private val now = 100 * day
    private val note = SmartFilter.Candidate(
        folderId = null, tags = setOf("work", "urgent"), createdAt = now - 40 * day, updatedAt = now - 2 * day,
        hasChecklist = true, hasAttachments = false, pinned = false,
    )

    @Test
    fun matching() {
        assertTrue(SmartFilter().matches(note, now))
        assertTrue(SmartFilter(tags = listOf("work", "home")).matches(note, now))
        assertFalse(SmartFilter(tags = listOf("work", "home"), tagMatch = TagMatch.All).matches(note, now))
        assertTrue(SmartFilter(edited = DateFilter.Last7Days).matches(note, now))
        assertFalse(SmartFilter(created = DateFilter.Last30Days).matches(note, now))
        assertTrue(SmartFilter(hasChecklist = true, folderIds = listOf("")).matches(note, now))
        assertFalse(SmartFilter(hasAttachments = true).matches(note, now))
    }
}
