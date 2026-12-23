package terminal.emulator.remote

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.withTimeout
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
import java.net.SocketTimeoutException

/** 连接的切帧与请求循环：半包、粘包、坏帧、超限与 no_response。 */
class KittyConnectionHandlerTest {
    private val host = FakeKittyHost()
    private val handler = KittyConnectionHandler(KittyCommandDispatcher(host))

    /** 响应上限在写出处统一执行：任何命令的超大响应都换成明确错误。 */
    @Test
    fun `an oversized response is replaced by an explicit error`() {
        val oversized =
            JsonObject(
                mapOf(
                    "ok" to kotlinx.serialization.json.JsonPrimitive(true),
                    "data" to
                        kotlinx.serialization.json.JsonPrimitive(
                            "x".repeat(KittyProtocol.MAX_FRAME_BYTES),
                        ),
                ),
            )

        val capped = cappedResponse(oversized)

        assertFalse(capped.getValue("ok").jsonPrimitive.boolean)
        assertTrue(capped.getValue("error").jsonPrimitive.content.contains("大小上限"))
    }

    @Test
    fun `an oversized async response keeps its async id`() {
        val oversizedAsync =
            JsonObject(
                mapOf(
                    "ok" to kotlinx.serialization.json.JsonPrimitive(true),
                    "async" to kotlinx.serialization.json.JsonPrimitive("request-7"),
                    "data" to
                        kotlinx.serialization.json.JsonPrimitive(
                            "x".repeat(KittyProtocol.MAX_FRAME_BYTES),
                        ),
                ),
            )

        val capped = cappedResponse(oversizedAsync)

        assertFalse(capped.getValue("ok").jsonPrimitive.boolean)
        assertEquals("request-7", capped.getValue("async").jsonPrimitive.content)
    }

    /** 协议拒绝同样是异步客户端的应答：丢了 async id，kitten 会一直等下去。 */
    @Test
    fun `a protocol rejection keeps the async id`() = runTest {
        val responses =
            run(
                frame("""{"cmd":"ls","version":[99,0,0],"async":"wait-1","payload":{}}"""),
            )

        assertEquals(1, responses.size)
        assertFalse(responses.single().ok())
        assertEquals("wait-1", responses.single().getValue("async").jsonPrimitive.content)
    }

    @Test
    fun `a malformed request with a valid async id still answers that async id`() = runTest {
        val responses =
            run(
                frame("""{"cmd":"ls","async":"wait-2","version":[0,26],"payload":{},"bogus":1}"""),
            )

        assertEquals(1, responses.size)
        assertFalse(responses.single().ok())
        assertEquals("wait-2", responses.single().getValue("async").jsonPrimitive.content)
    }

    @Test
    fun `a malformed async field itself is rejected without inventing an id`() = runTest {
        val responses =
            run(
                frame("""{"cmd":"ls","async":"","payload":{}}"""),
            )

        assertEquals(1, responses.size)
        assertFalse(responses.single().ok())
        assertFalse(responses.single().containsKey("async"))
    }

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
    fun `stop cancels an in-flight dispatch and closes the connection`() = runTest {
        val entered = CompletableDeferred<Unit>()
        val never = CompletableDeferred<Boolean>()
        val blockingHost =
            object : KittyRemoteHost by host {
                override suspend fun focus(ids: List<Long>): Boolean {
                    entered.complete(Unit)
                    return never.await()
                }
            }
        val output = ByteArrayOutputStream()
        val serveJob =
            launch {
                KittyConnectionHandler(KittyCommandDispatcher(blockingHost)).serve(
                    ByteArrayInputStream(frame("""{"cmd":"focus-window"}""")),
                    output,
                )
            }
        entered.await()
        serveJob.cancel()
        serveJob.join()

        assertTrue(serveJob.isCancelled)
        assertEquals("取消不得被写成业务错误响应", 0, decode(output).size)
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

    @Test
    fun `an async request does not block later requests on the same connection`() = runBlocking {
        val gate = CompletableDeferred<KittyLaunchOutcome>()
        val gatedHost =
            object : KittyRemoteHost by host {
                override suspend fun launch(
                    args: List<String>,
                    cwd: String?,
                    env: Map<String, String>,
                    windowTitle: String?,
                    tabTitle: String?,
                    keepFocus: Boolean,
                    waitForChildExit: Boolean,
                ): KittyLaunchOutcome = gate.await()
            }
        val output = ByteArrayOutputStream()
        val input =
            FrameThenBlockInputStream(
                frame("""{"cmd":"launch","async":"abc","payload":{"wait_for_child_to_exit":true}}""") +
                    frame("""{"cmd":"ls"}"""),
            )
        val serveJob =
            launch(Dispatchers.Default) {
                KittyConnectionHandler(KittyCommandDispatcher(gatedHost)).serve(input, output)
            }
        try {
            withTimeout(5_000) { input.waiting.await() }

            // 等待子进程的 launch 尚未响应，其后的 ls 已经回写。
            val beforeRelease = decode(output)
            assertEquals(1, beforeRelease.size)
            assertTrue(beforeRelease.single().ok())

            gate.complete(KittyLaunchOutcome.Exited(5))
            withTimeout(5_000) {
                while (decode(output).size < 2) delay(10)
            }
            input.release.complete(Unit)
            withTimeout(5_000) { serveJob.join() }
            val after = decode(output)
            assertEquals(2, after.size)
            assertEquals("5", after[1].getValue("data").jsonPrimitive.content)
            assertEquals("abc", after[1].getValue("async").jsonPrimitive.content)
        } finally {
            input.release.complete(Unit)
            serveJob.cancel()
        }
    }

    @Test
    fun `async requests beyond the in-flight cap are rejected without queuing`() = runBlocking {
        val gate = CompletableDeferred<KittyLaunchOutcome>()
        val gatedHost =
            object : KittyRemoteHost by host {
                override suspend fun launch(
                    args: List<String>,
                    cwd: String?,
                    env: Map<String, String>,
                    windowTitle: String?,
                    tabTitle: String?,
                    keepFocus: Boolean,
                    waitForChildExit: Boolean,
                ): KittyLaunchOutcome = gate.await()
            }
        val cap = 32
        val requests =
            ByteArrayOutputStream().apply {
                for (index in 1..(cap + 1)) {
                    write(frame("""{"cmd":"launch","async":"$index","payload":{"wait_for_child_to_exit":true}}"""))
                }
            }.toByteArray()
        val input = FrameThenBlockInputStream(requests)
        val output = ByteArrayOutputStream()
        val serveJob =
            launch(Dispatchers.Default) {
                KittyConnectionHandler(KittyCommandDispatcher(gatedHost)).serve(input, output)
            }
        try {
            withTimeout(5_000) { input.waiting.await() }
            val beforeRelease = decode(output)
            assertEquals(1, beforeRelease.size)
            assertFalse(beforeRelease.single().ok())
            assertTrue(beforeRelease.single().getValue("error").jsonPrimitive.content.contains("上限"))
            assertEquals(
                "超限拒绝也必须回 async id，否则客户端永远等不到应答",
                "${cap + 1}",
                beforeRelease.single().getValue("async").jsonPrimitive.content,
            )

            gate.complete(KittyLaunchOutcome.Exited(0))
            withTimeout(5_000) {
                while (decode(output).size < cap + 1) delay(10)
            }
            input.release.complete(Unit)
            withTimeout(5_000) { serveJob.join() }
            val responses = decode(output)
            assertEquals(cap + 1, responses.size)
            assertEquals(cap, responses.count { it.ok() })
        } finally {
            input.release.complete(Unit)
            serveJob.cancel()
        }
    }

    @Test
    fun `client disconnect cancels outstanding async requests and closes the connection`() = runBlocking {
        val entered = CompletableDeferred<Unit>()
        val releaseRead = CompletableDeferred<Unit>()
        val cancelled = CompletableDeferred<Unit>()
        val hangingHost =
            object : KittyRemoteHost by host {
                override suspend fun launch(
                    args: List<String>,
                    cwd: String?,
                    env: Map<String, String>,
                    windowTitle: String?,
                    tabTitle: String?,
                    keepFocus: Boolean,
                    waitForChildExit: Boolean,
                ): KittyLaunchOutcome {
                    entered.complete(Unit)
                    try {
                        awaitCancellation()
                    } finally {
                        cancelled.complete(Unit)
                    }
                }
            }
        val request =
            frame("""{"cmd":"launch","async":"abc","payload":{"wait_for_child_to_exit":true}}""")
        val input =
            object : InputStream() {
                private var sent = false

                override fun read(): Int = error("unused")

                override fun read(buffer: ByteArray, offset: Int, length: Int): Int {
                    if (!sent) {
                        check(length >= request.size)
                        request.copyInto(buffer, offset)
                        sent = true
                        return request.size
                    }
                    runBlocking { releaseRead.await() }
                    return -1
                }
            }
        val output = ByteArrayOutputStream()
        val serveJob =
            launch(Dispatchers.Default) {
                KittyConnectionHandler(KittyCommandDispatcher(hangingHost)).serve(input, output)
            }
        try {
            withTimeout(5_000) { entered.await() }
            releaseRead.complete(Unit)
            withTimeout(5_000) { serveJob.join() }
            withTimeout(5_000) { cancelled.await() }
            assertEquals(0, decode(output).size)
        } finally {
            releaseRead.complete(Unit)
            serveJob.cancel()
        }
    }

    @Test
    fun `a newer protocol version is rejected while the supported one is accepted`() = runTest {
        val newer = run(frame("""{"cmd":"ls","version":[0,52,0]}"""))
        assertFalse(newer.single().ok())
        assertTrue(newer.single().getValue("error").jsonPrimitive.content.contains("版本"))

        // 已对齐的 kitty 版本（constants.py 的应用 version 0.51）必须被接受；
        // 官方 kitten 0.51.1 上报 [0, 51, 1]，第三项补丁号不参与比较。
        val supported = run(frame("""{"cmd":"ls","version":[0,51,1]}"""))
        assertTrue(supported.single().ok())
    }

    @Test
    fun `streaming requests are rejected instead of silently ignored`() = runTest {
        val responses = run(frame("""{"cmd":"ls","stream":true}"""))
        val streamId = run(frame("""{"cmd":"ls","stream_id":"s1"}"""))

        assertFalse(responses.single().ok())
        assertTrue(responses.single().getValue("error").jsonPrimitive.content.contains("流式"))
        assertFalse(streamId.single().ok())
    }

    @Test
    fun `an idle read timeout closes the connection`() = runBlocking {
        val input =
            object : InputStream() {
                override fun read(): Int = error("unused")

                override fun read(buffer: ByteArray, offset: Int, length: Int): Int =
                    throw SocketTimeoutException("idle")
            }
        val output = ByteArrayOutputStream()

        // 没有在途异步工作时，空闲超时必须让连接结束而不是无限重读。
        withTimeout(5_000) {
            KittyConnectionHandler(KittyCommandDispatcher(host)).serve(input, output)
        }

        assertEquals(0, decode(output).size)
    }

    @Test
    fun `a read timeout keeps waiting while an async request is in flight`() = runBlocking {
        val gate = CompletableDeferred<KittyLaunchOutcome>()
        val gatedHost =
            object : KittyRemoteHost by host {
                override suspend fun launch(
                    args: List<String>,
                    cwd: String?,
                    env: Map<String, String>,
                    windowTitle: String?,
                    tabTitle: String?,
                    keepFocus: Boolean,
                    waitForChildExit: Boolean,
                ): KittyLaunchOutcome = gate.await()
            }
        val input =
            TimeoutAfterFrameInputStream(
                frame("""{"cmd":"launch","async":"abc","payload":{"wait_for_child_to_exit":true}}"""),
            )
        val output = ByteArrayOutputStream()
        val serveJob =
            launch(Dispatchers.Default) {
                KittyConnectionHandler(KittyCommandDispatcher(gatedHost)).serve(input, output)
            }
        try {
            withTimeout(5_000) { input.timedOut.await() }
            // 超时先于异步应答：连接必须活着等它，否则长任务的应答无处可送。
            assertTrue(serveJob.isActive)
            gate.complete(KittyLaunchOutcome.Exited(7))
            withTimeout(5_000) { serveJob.join() }

            val responses = decode(output)
            assertEquals(1, responses.size)
            assertEquals("7", responses.single().getValue("data").jsonPrimitive.content)
        } finally {
            gate.complete(KittyLaunchOutcome.Exited(0))
            serveJob.cancel()
        }
    }

    private fun decode(output: ByteArrayOutputStream): List<JsonObject> = KittyProtocol.Decoder()
        .accept(output.toByteArray())
        .map { Json.parseToJsonElement(it.decodeToString()).jsonObject }

    /** 交付全部字节后保持连接打开（阻塞读）直到测试释放，模拟等待异步响应的客户端。 */
    private class FrameThenBlockInputStream(private val data: ByteArray) : InputStream() {
        private var position = 0
        val waiting = CompletableDeferred<Unit>()
        val release = CompletableDeferred<Unit>()

        override fun read(): Int = if (position >= data.size) -1 else data[position++].toInt() and 0xFF

        override fun read(buffer: ByteArray, offset: Int, length: Int): Int {
            if (position < data.size) {
                val count = minOf(length, data.size - position)
                data.copyInto(buffer, offset, position, position + count)
                position += count
                return count
            }
            waiting.complete(Unit)
            runBlocking { release.await() }
            return -1
        }
    }

    /** 先送出一帧，此后每次读都抛读超时（模拟空闲套接字），记录超时已发生。 */
    private class TimeoutAfterFrameInputStream(private val data: ByteArray) : InputStream() {
        private var position = 0
        val timedOut = CompletableDeferred<Unit>()

        override fun read(): Int = error("unused")

        override fun read(buffer: ByteArray, offset: Int, length: Int): Int {
            if (position < data.size) {
                val count = minOf(length, data.size - position)
                data.copyInto(buffer, offset, position, position + count)
                position += count
                return count
            }
            timedOut.complete(Unit)
            // 真实套接字先阻塞到超时期限；这里短暂让出，避免紧循环。
            Thread.sleep(5)
            throw SocketTimeoutException("idle")
        }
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
