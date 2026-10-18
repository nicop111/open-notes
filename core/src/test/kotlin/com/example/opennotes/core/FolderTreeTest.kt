package com.example.opennotes.core

import com.example.opennotes.core.model.folderSubtree
import kotlin.test.Test
import kotlin.test.assertEquals

class FolderTreeTest {
    private val parents = mapOf(
        "work" to null,
        "projects" to "work",
        "alpha" to "projects",
        "meetings" to "work",
        "home" to null,
    )

    @Test
    fun subtreeContainsAllDescendants() {
        assertEquals(setOf("work", "projects", "alpha", "meetings"), folderSubtree("work", parents))
        assertEquals(setOf("projects", "alpha"), folderSubtree("projects", parents))
        assertEquals(setOf("home"), folderSubtree("home", parents))
    }

    @Test
    fun cyclesDoNotLoopForever() {
        assertEquals(setOf("a", "b"), folderSubtree("a", mapOf("a" to "b", "b" to "a")))
    }
}
