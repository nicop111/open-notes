package com.example.opennotes.ui.editor

import kotlin.test.Test
import kotlin.test.assertEquals

class CollapsingMappingTest {
    // "ab[cde]f[gh]i": formulas at 2..5 and 6..8 are shown as one character each: "abXfYi".
    private val mapping = CollapsingMapping(listOf(2 to 5, 6 to 8))

    @Test
    fun textToDisplayed() {
        assertEquals(listOf(0, 1, 2, 3, 3, 3, 4, 5, 5, 6), (0..9).map(mapping::originalToTransformed))
    }

    @Test
    fun displayedToText() {
        // Before a placeholder → formula start, after it → formula end.
        assertEquals(listOf(0, 1, 2, 5, 6, 8, 9), (0..6).map(mapping::transformedToOriginal))
    }
}
