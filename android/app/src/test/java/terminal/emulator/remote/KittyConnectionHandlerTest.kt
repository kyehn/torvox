package terminal.emulator.remote

import kotlinx.coroutines.test.runTest
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.InputStream

/** 连接的切帧与请求循环：半包、粘包、坏帧、超限与 no_response。 */
class KittyConnectionHandlerTest {
    private val host = FakeKittyHost()
    private val handler = KittyConnectionHandler(KittyCommandDispatcher(host))

    private fun frame(json: String): ByteArray = KittyProtocol.encodeFrame(json)

    private suspend fun run(input: ByteArray, chunk: Int = Int.MAX_VALUE): List<JsonObject> {
        val output = ByteArrayOutputStream()
        handler.serve(ChunkedInputStream(input, chunk), output)
        return KittyProtocol.Decoder()
            .accept(output.toByteArray())
            .map { Json.parseToJsonElement(it.decodeToString()).jsonObject }
    }

    private fun JsonObject.ok(): Boolean = getValue("ok").jsonPrimitive.boolean

    @Test
    fun `two frames in one chunk produce two ordered responses`() = runTest {
        val responses =
            run(
                frame("""{"cmd":"focus-window","payload":{"match":"id:9"}}""") +
                    frame("""{"cmd":"ls"}"""),
            )

        assertEquals(2, responses.size)
        assertTrue(responses[0].ok())
        assertTrue(responses[1].ok())
        assertEquals(listOf(listOf(9L)), host.focused)
    }

    @Test
    fun `a frame split across reads is reassembled`() = runTest {
        val responses = run(frame("""{"cmd":"ls"}"""), chunk = 3)

        assertEquals(1, responses.size)
        assertTrue(responses[0].ok())
    }

    @Test
    fun `bytes outside frames are ignored`() = runTest {
        val responses = run("junk".toByteArray() + frame("""{"cmd":"ls"}""") + "tail".toByteArray())

        assertEquals(1, responses.size)
        assertTrue(responses[0].ok())
    }

    @Test
    fun `invalid json gets an error response and the next frame still runs`() = runTest {
        val responses = run(frame("{not json") + frame("""{"cmd":"ls"}"""))

        assertEquals(2, responses.size)
        assertFalse(responses[0].ok())
        assertTrue(responses[1].ok())
    }

    @Test
    fun `oversized request closes the connection after an error response`() = runTest {
        val oversized = "x".repeat(KittyProtocol.MAX_FRAME_BYTES + 1)
        val responses = run(frame(oversized) + frame("""{"cmd":"ls"}"""))

        assertEquals("超限后不得继续处理后续帧", 1, responses.size)
        assertFalse(responses[0].ok())
        assertTrue(responses[0].getValue("error").jsonPrimitive.content.contains("大小上限"))
    }

    @Test
    fun `no_response suppresses the reply but still dispatches`() = runTest {
        val responses =
            run(frame("""{"cmd":"focus-window","payload":{"match":"id:9"},"no_response":true}"""))

        assertEquals(0, responses.size)
        assertEquals(listOf(listOf(9L)), host.focused)
    }

    @Test
    fun `an escaping host exception becomes an error response`() = runTest {
        val failingHost =
            object : KittyRemoteHost by host {
                override suspend fun focus(ids: List<Long>): Boolean = throw IllegalStateException("host exploded")
            }
        val output = ByteArrayOutputStream()
        KittyConnectionHandler(KittyCommandDispatcher(failingHost))
            .serve(ByteArrayInputStream(frame("""{"cmd":"focus-window"}""")), output)

        val response = Json.parseToJsonElement(
            output.toByteArray().let {
                KittyProtocol.Decoder().accept(it).single().decodeToString()
            },
        ).jsonObject
        assertFalse(response.getValue("ok").jsonPrimitive.boolean)
        assertTrue(response.getValue("error").jsonPrimitive.content.contains("IllegalStateException"))
    }

    /** 每次 read 最多返回 [chunk] 字节，用来精确复现半包边界。 */
    private class ChunkedInputStream(private val data: ByteArray, private val chunk: Int) : InputStream() {
        private var position = 0

        override fun read(): Int = if (position >= data.size) -1 else data[position++].toInt() and 0xFF

        override fun read(buffer: ByteArray, offset: Int, length: Int): Int {
            if (position >= data.size) return -1
            val count = minOf(chunk, length, data.size - position)
            data.copyInto(buffer, offset, position, position + count)
            position += count
            return count
        }
    }
}
