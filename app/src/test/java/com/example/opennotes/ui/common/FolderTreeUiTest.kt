package com.example.opennotes.ui.common

import com.example.opennotes.data.db.FolderWithCount
import kotlin.test.Test
import kotlin.test.assertEquals

class FolderTreeUiTest {
    private val folders = listOf(
        FolderWithCount("work", "Work", null, 0, noteCount = 1),
        FolderWithCount("projects", "Projects", "work", 0, noteCount = 2),
        FolderWithCount("alpha", "Alpha", "projects", 0, noteCount = 4),
        FolderWithCount("home", "Home", null, 1, noteCount = 8),
    )

    @Test
    fun collapsedFoldersHideTheirSubtreeButCountIt() {
        val collapsed = visibleFolderTree(folders, expandedIds = emptySet())
        assertEquals(listOf("work", "home"), collapsed.map { it.folder.id })
        assertEquals(7, collapsed.first { it.folder.id == "work" }.totalCount)
        assertEquals(true, collapsed.first().hasChildren)
        assertEquals(false, collapsed.last().hasChildren)
    }

    @Test
    fun expandingShowsChildrenWithDepth() {
        val tree = visibleFolderTree(folders, expandedIds = setOf("work"))
        assertEquals(listOf("work" to 0, "projects" to 1, "home" to 0), tree.map { it.folder.id to it.depth })
        assertEquals(6, tree[1].totalCount)
        val full = visibleFolderTree(folders, expandedIds = setOf("work", "projects"))
        assertEquals(listOf("work", "projects", "alpha", "home"), full.map { it.folder.id })
    }
}
