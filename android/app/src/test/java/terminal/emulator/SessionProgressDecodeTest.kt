package terminal.emulator

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class SessionProgressDecodeTest {
    @Test
    fun `decodes every wire state`() {
        assertNull(decodeSessionProgress("remove", null))
        assertEquals(SessionProgress.Determinate(0), decodeSessionProgress("set", 0))
        assertEquals(SessionProgress.Determinate(100), decodeSessionProgress("set", 100))
        assertEquals(SessionProgress.Indeterminate, decodeSessionProgress("indeterminate", null))
        assertEquals(SessionProgress.Error(), decodeSessionProgress("error", null))
        assertEquals(SessionProgress.Error(37), decodeSessionProgress("error", 37))
        assertEquals(SessionProgress.Paused(), decodeSessionProgress("pause", null))
        assertEquals(SessionProgress.Paused(80), decodeSessionProgress("pause", 80))
    }

    @Test(expected = IllegalArgumentException::class)
    fun `rejects unknown state`() {
        decodeSessionProgress("busy", 50)
    }

    @Test(expected = IllegalArgumentException::class)
    fun `rejects set without percent`() {
        decodeSessionProgress("set", null)
    }

    @Test(expected = IllegalArgumentException::class)
    fun `rejects out of range percent`() {
        decodeSessionProgress("set", 101)
    }

    @Test(expected = IllegalArgumentException::class)
    fun `rejects negative percent`() {
        decodeSessionProgress("error", -1)
    }

    @Test(expected = IllegalArgumentException::class)
    fun `rejects remove with percent`() {
        decodeSessionProgress("remove", 0)
    }

    @Test(expected = IllegalArgumentException::class)
    fun `rejects indeterminate with percent`() {
        decodeSessionProgress("indeterminate", 50)
    }
}
