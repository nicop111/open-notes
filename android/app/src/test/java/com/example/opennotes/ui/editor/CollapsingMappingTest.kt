package com.example.opennotes.ui.editor

import kotlin.test.Test
import kotlin.test.assertEquals

class CollapsingMappingTest {
    // "ab[cde]f[gh]i": formulas at 2..5 and 6..8 are shown as one character each: "abXfYi".
    private val mapping = CollapsingMapping(listOf(2 to 5, 6 to 8))

    @Test
    fun textToDisplayed() {
        assertEquals(listOf(0, 1, 2, 2, 2, 3, 4, 4, 5, 6), (0..9).map(mapping::originalToTransformed))
    }

    @Test
    fun rangesCoveringFormulasStayWithinTheirPlaceholders() {
        // What Compose's keyboard support relies on: every offset of [start, end) maps into
        // [map(start), map(end)) or onto map(start) when that range is empty.
        for ((start, end) in listOf(2 to 5, 1 to 6, 2 to 8, 0 to 9)) {
            val a = mapping.originalToTransformed(start)
            val b = mapping.originalToTransformed(end)
            for (offset in start until end) {
                val t = mapping.originalToTransformed(offset)
                assert(t >= a && (t < b || t == a)) { "offset $offset of $start..$end → $t outside $a..$b" }
            }
        }
    }

    @Test
    fun displayedToText() {
        // Before a placeholder → formula start, after it → formula end.
        assertEquals(listOf(0, 1, 2, 5, 6, 8, 9), (0..6).map(mapping::transformedToOriginal))
    }
}
