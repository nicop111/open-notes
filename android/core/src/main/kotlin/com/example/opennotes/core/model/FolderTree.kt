package com.example.opennotes.core.model

import com.example.opennotes.ffi.FolderParent

private fun Map<String, String?>.parents() = map { (id, parent) -> FolderParent(id, parent) }

/**
 * Ids of [rootId] and every folder nested below it.
 * [parentOf] maps folder id to parent id; cycles (which should never exist) are tolerated.
 */
fun folderSubtree(rootId: String, parentOf: Map<String, String?>): Set<String> =
    com.example.opennotes.ffi.folderSubtree(rootId, parentOf.parents()).toCollection(LinkedHashSet())

/**
 * Folder ids from the top level down to [folderId] (inclusive). With [below] set, the path starts
 * just under that folder, e.g. the path of C relative to A in A / B / C is [B, C].
 */
fun folderPath(folderId: String, parentOf: Map<String, String?>, below: String? = null): List<String> =
    com.example.opennotes.ffi.folderPath(folderId, parentOf.parents(), below)

/**
 * New `sortOrder` values (folder id to value) after moving [movedId] to position [to] among its
 * [siblings] (id to current sortOrder, in display order). Only changed folders are returned.
 */
fun reorderFolders(siblings: List<Pair<String, Int>>, movedId: String, to: Int): Map<String, Int> =
    com.example.opennotes.ffi.reorderFolders(
        siblings.map { (id, order) -> com.example.opennotes.ffi.FolderOrder(id, order) },
        movedId,
        to.coerceAtLeast(0).toUInt(),
    ).associate { it.id to it.sortOrder }

/** Group of a note in a list sorted by title: its upper-cased first letter, or `#`. */
fun titleGroup(title: String): String = com.example.opennotes.ffi.titleGroup(title)
