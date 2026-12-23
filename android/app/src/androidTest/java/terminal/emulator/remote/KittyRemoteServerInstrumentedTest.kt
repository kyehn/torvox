package terminal.emulator.remote

import android.net.LocalSocket
import android.net.LocalSocketAddress
import androidx.test.ext.junit.runners.AndroidJUnit4
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.IOException
import java.net.SocketTimeoutException

/** abstract socket 监听端的设备级验证：真实 LocalSocket 上的半包、多请求与停止。 */
@RunWith(AndroidJUnit4::class)
class KittyRemoteServerInstrumentedTest {
    private val scope = CoroutineScope(Dispatchers.IO + SupervisorJob())
    private val socketName = "kitty-test-${System.nanoTime()}"

    @After
    fun tearDown() {
        scope.cancel()
    }

    @Test
    fun `abstract socket serves two requests on one connection`() {
        val server = KittyRemoteServer(socketName, KittyCommandDispatcher(FakeHost()))
        server.start(scope)
        try {
            assertTrue(server.isRunning)
            LocalSocket().use { client ->
                client.connect(LocalSocketAddress(socketName, LocalSocketAddress.Namespace.ABSTRACT))
                client.soTimeout = TIMEOUT_MS
                val output = client.outputStream
                output.write(KittyProtocol.encodeFrame("""{"cmd":"ls"}"""))
                output.write(
                    KittyProtocol.encodeFrame("""{"cmd":"get-text","payload":{"extent":"screen"}}"""),
                )
                output.flush()

                val responses = readResponses(client, expected = 2)
                assertEquals(2, responses.size)
                assertTrue(responses[0].getValue("ok").jsonPrimitive.boolean)
                assertEquals(
                    "screen text",
                    responses[1].getValue("data").jsonPrimitive.content,
                )
            }
        } finally {
            server.stop()
        }
        assertFalse(server.isRunning)
    }

    @Test
    fun `no_response request is executed even when the client closes immediately`() {
        val host = FakeHost()
        val server = KittyRemoteServer(socketName, KittyCommandDispatcher(host))
        server.start(scope)
        try {
            LocalSocket().use { client ->
                client.connect(LocalSocketAddress(socketName, LocalSocketAddress.Namespace.ABSTRACT))
                val output = client.outputStream
                output.write(
                    KittyProtocol.encodeFrame(
                        """{"cmd":"focus-window","no_response":true,"payload":{"match":"id:1"}}""",
                    ),
                )
                output.flush()
                // 官方客户端对 no_response 请求写完即关闭，不等响应。
                client.shutdownOutput()
            }
            val deadline = System.currentTimeMillis() + TIMEOUT_MS
            while (host.focusCount.get() == 0 && System.currentTimeMillis() < deadline) {
                Thread.sleep(20)
            }
            assertEquals(1, host.focusCount.get())
        } finally {
            server.stop()
        }
    }

    @Test
    fun `stop closes an active connection and releases its reader`() {
        val server = KittyRemoteServer(socketName, KittyCommandDispatcher(FakeHost()))
        server.start(scope)
        LocalSocket().use { client ->
            client.connect(LocalSocketAddress(socketName, LocalSocketAddress.Namespace.ABSTRACT))
            client.soTimeout = TIMEOUT_MS
            client.outputStream.write(KittyProtocol.encodeFrame("""{"cmd":"ls"}"""))
            client.outputStream.flush()
            assertEquals(1, readResponses(client, expected = 1).size)

            server.stop()
            assertFalse(server.isRunning)
            // 对端关闭后读取应返回 EOF；关闭竞态下 LocalSocket 可能先报
            // EAGAIN / 超时（消息 "Try again"），按总期限重试而不是一次读取定胜负。
            val deadline = System.currentTimeMillis() + TIMEOUT_MS
            var eof = false
            while (!eof && System.currentTimeMillis() < deadline) {
                try {
                    eof = client.inputStream.read() == -1
                } catch (timeout: SocketTimeoutException) {
                    // 尚未关闭：继续等到总期限。
                } catch (error: IOException) {
                    if (!error.message.orEmpty().contains("Try again")) throw error
                }
            }
            assertTrue("停止后连接必须被关闭", eof)
        }
    }

    @Test
    fun `restart after stop rebinds the same abstract socket name`() {
        val first = KittyRemoteServer(socketName, KittyCommandDispatcher(FakeHost()))
        first.start(scope)
        first.stop()
        // stop() 必须真正释放 abstract 名：阻塞中的 accept 若不唤醒，close 只是丢掉
        // Java 引用，名字仍被底层 fd 占着，第二次 bind 会失败。
        val second = KittyRemoteServer(socketName, KittyCommandDispatcher(FakeHost()))
        second.start(scope)
        try {
            assertTrue(second.isRunning)
        } finally {
            second.stop()
        }
    }

    @Test
    fun `connections over the limit are rejected`() {
        val server = KittyRemoteServer(socketName, KittyCommandDispatcher(FakeHost()))
        server.start(scope)
        val clients = mutableListOf<LocalSocket>()
        try {
            repeat(KittyRemoteServer.MAX_CONNECTIONS) {
                val client = LocalSocket()
                client.connect(LocalSocketAddress(socketName, LocalSocketAddress.Namespace.ABSTRACT))
                client.soTimeout = TIMEOUT_MS
                client.outputStream.write(KittyProtocol.encodeFrame("""{"cmd":"ls"}"""))
                client.outputStream.flush()
                // 读到响应说明该连接已被接受且仍保持打开，连接集合由此确定已满。
                readResponses(client, expected = 1)
                clients += client
            }
            LocalSocket().use { extra ->
                extra.connect(LocalSocketAddress(socketName, LocalSocketAddress.Namespace.ABSTRACT))
                extra.soTimeout = TIMEOUT_MS
                // 服务器直接关闭未受理的连接：写入可能当场失败（Broken pipe），
                // 写得出去时读端也必须拿到 EOF 或被重置，两种情况都拿不到响应。
                val outcome =
                    try {
                        extra.outputStream.write(KittyProtocol.encodeFrame("""{"cmd":"ls"}"""))
                        extra.outputStream.flush()
                        extra.inputStream.read()
                    } catch (error: java.io.IOException) {
                        -1
                    }
                assertEquals("超限连接必须被服务器关闭", -1, outcome)
            }
        } finally {
            clients.forEach { it.close() }
            server.stop()
        }
    }

    private fun readResponses(client: LocalSocket, expected: Int): List<JsonObject> {
        val decoder = KittyProtocol.Decoder()
        val responses = mutableListOf<JsonObject>()
        val buffer = ByteArray(READ_BUFFER_SIZE)
        while (responses.size < expected) {
            val read = client.inputStream.read(buffer)
            check(read >= 0) { "连接在收到 $expected 条响应前结束" }
            decoder.accept(buffer.copyOf(read)).forEach { frame ->
                responses += Json.parseToJsonElement(frame.decodeToString()).jsonObject
            }
        }
        return responses
    }

    /** 只覆盖被测命令用到的能力。 */
    private class FakeHost : KittyRemoteHost {
        val focusCount = java.util.concurrent.atomic.AtomicInteger()
        override fun sessions(): List<KittySession> = listOf(
            KittySession(
                id = 1L,
                title = "shell",
                cmdline = listOf("sh"),
                cwd = "/",
                pid = 1L,
                isFocused = true,
                rows = 24,
                cols = 80,
            ),
        )

        override fun activeSessionId(): Long? = 1L

        override suspend fun focus(ids: List<Long>): Boolean {
            focusCount.incrementAndGet()
            return true
        }

        override suspend fun close(ids: List<Long>): Int = ids.size

        override suspend fun launch(
            args: List<String>,
            cwd: String?,
            env: Map<String, String>,
            windowTitle: String?,
            tabTitle: String?,
            keepFocus: Boolean,
            waitForChildExit: Boolean,
        ): KittyLaunchOutcome = KittyLaunchOutcome.Window(2L)

        override fun writeBytes(sessionId: Long, bytes: ByteArray, bracketedPaste: KittyBracketedPaste): Boolean = true

        override fun sendKeys(sessionId: Long, keys: List<String>): Boolean = true

        override fun scrollLines(sessionId: Long, lines: Int): Boolean = true

        override fun scrollToStart(sessionId: Long): Boolean = true

        override fun scrollToEnd(sessionId: Long): Boolean = true

        override fun signal(sessionId: Long, signalNames: List<String>): Boolean = true

        override fun text(sessionId: Long, extent: String): String = "screen text"

        override fun colors(sessionId: Long?, configured: Boolean): String = "background #000000"
    }

    private companion object {
        const val TIMEOUT_MS = 5_000
        const val READ_BUFFER_SIZE = 4096
    }
}
