package terminal.emulator.remote

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** DCS 帧的增量解码：半包、粘包、垃圾字节与超限。 */
class KittyProtocolTest {
    private fun frame(body: String): ByteArray = KittyProtocol.encodeFrame(body)

    @Test
    fun `many frames in one chunk all decode`() {
        val bodies = (1..20).map { "frame-$it" }
        val input = bodies.fold(ByteArray(0)) { acc, body -> acc + frame(body) }

        val decoded = KittyProtocol.Decoder().accept(input)

        assertEquals(bodies, decoded.map { it.decodeToString() })
    }

    @Test
    fun `a frame split at every byte boundary still decodes`() {
        val input = frame("hello") + frame("world")
        val decoder = KittyProtocol.Decoder()
        val decoded = mutableListOf<String>()
        for (byte in input) {
            decoded += decoder.accept(byteArrayOf(byte)).map { it.decodeToString() }
        }

        assertEquals(listOf("hello", "world"), decoded)
    }

    @Test
    fun `junk between frames is discarded`() {
        val input = "junk".toByteArray() + frame("a") + "tail".toByteArray() + frame("b")

        val decoded = KittyProtocol.Decoder().accept(input)

        assertEquals(listOf("a", "b"), decoded.map { it.decodeToString() })
    }

    @Test
    fun `an oversized frame marks the decoder as overflowed`() {
        val decoder = KittyProtocol.Decoder()
        decoder.accept(frame("x".repeat(KittyProtocol.MAX_FRAME_BYTES + 1)))

        assertTrue(decoder.overflow)
        assertTrue(decoder.accept(frame("later")).isEmpty())
    }

    @Test
    fun `a partial frame prefix is retained across reads`() {
        val input = frame("kept")
        val decoder = KittyProtocol.Decoder()
        val head = decoder.accept(input.copyOfRange(0, 3))
        val tail = decoder.accept(input.copyOfRange(3, input.size))

        assertTrue(head.isEmpty())
        assertArrayEquals("kept".toByteArray(), tail.single())
    }

    /** 大帧按小分片喂入：跨多次 accept 的续扫不得漏掉帧尾，也不得因重叠边界丢字节。 */
    @Test
    fun `a large frame split into many chunks decodes exactly once`() {
        val body = "y".repeat(KittyProtocol.MAX_FRAME_BYTES - 1)
        val input = frame(body)
        val decoder = KittyProtocol.Decoder()
        val decoded = mutableListOf<ByteArray>()
        var position = 0
        while (position < input.size) {
            val end = minOf(position + 8192, input.size)
            decoded += decoder.accept(input.copyOfRange(position, end))
            position = end
        }

        assertEquals(1, decoded.size)
        assertEquals(body, decoded.single().decodeToString())
        assertFalse(decoder.overflow)
    }
}
