package terminal.emulator.bridge

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Test

class SearchQueryLimitTest {
    @Test
    fun `missing native returns zero without fetching`() {
        var fetched = false
        val limit = guardedSearchQueryMaxChars(isNativeLoaded = false) {
            fetched = true
            42
        }
        assertEquals(0, limit)
        assertFalse(fetched)
    }

    @Test
    fun `loaded native returns its limit`() {
        assertEquals(42, guardedSearchQueryMaxChars(isNativeLoaded = true) { 42 })
    }

    @Test
    fun `link failure returns zero instead of crashing the input path`() {
        assertEquals(
            0,
            guardedSearchQueryMaxChars(isNativeLoaded = true) {
                throw UnsatisfiedLinkError("native library not loaded")
            },
        )
    }
}
