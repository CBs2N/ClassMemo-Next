package com.cbs2n.classmemo.android.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class FileSelectionTest {
    @Test
    fun `multi selection keeps URI order and skips text items`() {
        assertEquals(listOf("a", "b"), selectedFiles(listOf("a", null, "b"), "a"))
    }

    @Test
    fun `empty clip falls back to single item or cancellation`() {
        assertEquals(listOf("a"), selectedFiles(listOf(null), "a"))
        assertNull(selectedFiles<String>(emptyList(), null))
    }
}
