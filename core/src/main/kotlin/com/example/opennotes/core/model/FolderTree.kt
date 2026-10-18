package com.example.opennotes.core.model

/**
 * Ids of [rootId] and every folder nested below it.
 * [parentOf] maps folder id to parent id; cycles (which should never exist) are tolerated.
 */
fun folderSubtree(rootId: String, parentOf: Map<String, String?>): Set<String> {
    val children = parentOf.entries.groupBy({ it.value }, { it.key })
    val result = linkedSetOf(rootId)
    val queue = ArrayDeque(listOf(rootId))
    while (queue.isNotEmpty()) {
        for (child in children[queue.removeFirst()].orEmpty()) {
            if (result.add(child)) queue.addLast(child)
        }
    }
    return result
}

/**
 * Folder ids from the top level down to [folderId] (inclusive). With [below] set, the path starts
 * just under that folder, e.g. the path of C relative to A in A / B / C is [B, C].
 */
fun folderPath(folderId: String, parentOf: Map<String, String?>, below: String? = null): List<String> {
    val path = ArrayDeque<String>()
    var current: String? = folderId
    val seen = HashSet<String>()
    while (current != null && current != below && seen.add(current)) {
        path.addFirst(current)
        current = parentOf[current]
    }
    return path.toList()
}
