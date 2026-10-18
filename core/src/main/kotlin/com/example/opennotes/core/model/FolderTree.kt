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
