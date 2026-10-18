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
