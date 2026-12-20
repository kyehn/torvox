package terminal.emulator.remote

import kotlinx.coroutines.test.runTest
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.long
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

/** kitty rc 请求的解析与命令分发：每个命令必须落到宿主的具体方法，错误必须明确。 */
class KittyRemoteCommandsTest {
    private val host = FakeKittyHost()
    private val dispatcher = KittyCommandDispatcher(host)

    private suspend fun dispatch(cmd: String, payload: String = "{}", windowId: Long? = null): JsonObject {
        val request =
            parseKittyRequest(
                (
                    """{"cmd":"$cmd","version":[0,26,0],"no_response":false,""" +
                        """"kitty_window_id":${windowId ?: "null"},"payload":$payload}"""
                    ).toByteArray(),
            )
        return dispatcher.dispatch(request)
    }

    private fun JsonObject.ok(): Boolean = getValue("ok").jsonPrimitive.boolean

    private fun JsonObject.error(): String = getValue("error").jsonPrimitive.content

    @Test
    fun `ls reports one tab per session and marks the active one focused`() = runTest {
        val response = dispatch("ls")

        assertTrue(response.ok())
        val osWindow = response.getValue("data").jsonArray.single().jsonObject
        assertEquals(1L, osWindow.getValue("id").jsonPrimitive.long)
        val tabs = osWindow.getValue("tabs").jsonArray.map { it.jsonObject }
        assertEquals(listOf(5L, 9L), tabs.map { it.getValue("id").jsonPrimitive.long })
        assertEquals(listOf(true, false), tabs.map { it.getValue("is_focused").jsonPrimitive.boolean })
        val window = tabs.first().getValue("windows").jsonArray.single().jsonObject
        assertEquals("shell", window.getValue("title").jsonPrimitive.content)
        assertEquals(42L, window.getValue("pid").jsonPrimitive.long)
    }

    @Test
    fun `match selects sessions by id`() = runTest {
        val response = dispatch("send-text", payload = """{"match":"id:9","text":"hello"}""")

        assertTrue(response.ok())
        assertEquals(listOf(Triple(9L, "hello", false)), host.written)
    }

    @Test
    fun `self uses the calling window id and falls back to the active session`() = runTest {
        dispatch("focus-window", windowId = 9L)
        dispatch("focus-window")

        assertEquals(listOf(listOf(9L), listOf(5L)), host.focused)
    }

    @Test
    fun `unknown match field returns an explicit error`() = runTest {
        val response = dispatch("focus-window", payload = """{"match":"env:FOO"}""")

        assertFalse(response.ok())
        assertTrue(response.error().contains("env"))
        assertTrue(host.focused.isEmpty())
    }

    @Test
    fun `unsupported command returns an explicit error`() = runTest {
        val response = dispatch("resize-window")

        assertFalse(response.ok())
        assertTrue(response.error().contains("resize-window"))
    }

    @Test
    fun `set-window-title is rejected because titles come from OSC 0 or 2`() = runTest {
        val response = dispatch("set-window-title", payload = """{"title":"x"}""")

        assertFalse(response.ok())
        assertTrue(response.error().contains("OSC 0/2"))
    }

    @Test
    fun `send-text writes raw bytes to every matched session`() = runTest {
        val response =
            dispatch("send-text", payload = """{"all":true,"text":"echo hi","bracketed_paste":true}""")

        assertTrue(response.ok())
        assertEquals(
            listOf(Triple(5L, "echo hi", true), Triple(9L, "echo hi", true)),
            host.written,
        )
    }

    @Test
    fun `send-key forwards the key expressions to the host`() = runTest {
        val response = dispatch("send-key", payload = """{"match":"id:5","keys":["ctrl+a","f1"]}""")

        assertTrue(response.ok())
        assertEquals(listOf(5L to listOf("ctrl+a", "f1")), host.sentKeys)
    }

    @Test
    fun `scroll-window maps start end and line counts`() = runTest {
        dispatch("scroll-window", payload = """{"match":"id:5","amount":"start"}""")
        dispatch("scroll-window", payload = """{"match":"id:5","amount":"end"}""")
        dispatch("scroll-window", payload = """{"match":"id:5","amount":-3}""")

        assertEquals(listOf("start", "end", -3), host.scrolled)
    }

    @Test
    fun `signal-child defaults to SIGINT and forwards each name`() = runTest {
        val response = dispatch("signal-child", payload = """{"match":"id:5","signals":["SIGTERM","SIGCONT"]}""")
        assertTrue(response.ok())
        assertEquals(listOf(5L to "SIGTERM", 5L to "SIGCONT"), host.signals)

        dispatch("signal-child", payload = """{"match":"id:5"}""")
        assertEquals(5L to "SIGINT", host.signals.last())
    }

    @Test
    fun `get-text rejects an unknown extent`() = runTest {
        val response = dispatch("get-text", payload = """{"extent":"everything"}""")

        assertFalse(response.ok())
        assertTrue(response.error().contains("everything"))
    }

    @Test
    fun `get-text returns the host text for the target`() = runTest {
        val response = dispatch("get-text", payload = """{"match":"id:5","extent":"all"}""")

        assertTrue(response.ok())
        assertEquals("text:5:all", response.getValue("data").jsonPrimitive.content)
    }

    @Test
    fun `get-text rejects a response over the size limit`() = runTest {
        host.textOverride = "x".repeat(KittyProtocol.MAX_FRAME_BYTES + 1)

        val response = dispatch("get-text", payload = """{"match":"id:5","extent":"all"}""")

        assertFalse(response.ok())
        assertTrue(response.error().contains("大小上限"))
    }

    @Test
    fun `get-colors turns host lines into a colors object`() = runTest {
        host.colorLines = "background #101010\nforeground #f0f0f0"

        val response = dispatch("get-colors", payload = """{"configured":true}""")

        val colors = response.getValue("colors").jsonObject
        assertEquals("#101010", colors.getValue("background").jsonPrimitive.content)
        assertEquals("#f0f0f0", colors.getValue("foreground").jsonPrimitive.content)
        assertEquals(listOf(true), host.colorRequests)
    }

    @Test
    fun `launch forwards its fields and returns the created window id`() = runTest {
        val accepted =
            dispatch(
                "launch",
                payload =
                """{"args":["bash","-l"],"cwd":"/tmp","env":{"A":"1"},"window_title":"w","keep_focus":true}""",
            )
        assertTrue(accepted.ok())
        assertEquals(77L, accepted.getValue("created_window_id").jsonPrimitive.long)
        assertEquals(listOf("bash", "-l"), host.launchedArgs)
        assertEquals("/tmp", host.launchedCwd)
        assertEquals(mapOf("A" to "1"), host.launchedEnv)
        assertTrue(host.launchedKeepFocus)
    }

    @Test
    fun `launch with wait_for_child_to_exit returns the exit code instead of the window id`() = runTest {
        val response = dispatch("launch", payload = """{"wait_for_child_to_exit":true}""")

        assertTrue(response.ok())
        assertEquals(3, response.getValue("exit_code").jsonPrimitive.int)
        assertFalse(response.containsKey("created_window_id"))
        assertEquals(listOf(77L), host.awaitedWindowIds)

        host.exitCode = null
        val unknown = dispatch("launch", payload = """{"wait_for_child_to_exit":true}""")
        assertFalse(unknown.ok())
        assertTrue(unknown.error().contains("退出状态"))
    }

    @Test
    fun `launch accepts the kitty list form of env`() = runTest {
        val accepted = dispatch("launch", payload = """{"env":["A=1","B=x=y"]}""")
        assertTrue(accepted.ok())
        assertEquals(mapOf("A" to "1", "B" to "x=y"), host.launchedEnv)

        val missingEquals = dispatch("launch", payload = """{"env":["NOVALUE"]}""")
        assertFalse(missingEquals.ok())
        assertTrue(missingEquals.error().contains("NAME=VALUE"))
    }

    @Test
    fun `request without cmd or with invalid json is rejected`() = runTest {
        assertThrows(KittyRemoteException::class.java) { parseKittyRequest("""{"payload":{}}""".toByteArray()) }
        assertThrows(KittyRemoteException::class.java) { parseKittyRequest("not json".toByteArray()) }
        assertThrows(KittyRemoteException::class.java) { parseKittyRequest("[]".toByteArray()) }
    }
}

/** 记录调用并返回固定结果的宿主假件。 */
internal class FakeKittyHost : KittyRemoteHost {
    private val sessions =
        listOf(
            KittySession(
                id = 5L,
                title = "shell",
                cmdline = listOf("/system/bin/sh"),
                cwd = "/",
                pid = 42L,
                isFocused = true,
            ),
            KittySession(id = 9L, title = "", cmdline = listOf("bash"), cwd = "/home", pid = 43L, isFocused = false),
        )
    private val active: Long? = 5L
    val focused = mutableListOf<List<Long>>()
    val closed = mutableListOf<List<Long>>()
    val written = mutableListOf<Triple<Long, String, Boolean>>()
    val sentKeys = mutableListOf<Pair<Long, List<String>>>()
    val scrolled = mutableListOf<Any>()
    val colorRequests = mutableListOf<Boolean>()
    var colorLines = ""
    var launchedArgs: List<String> = emptyList()
    var launchedCwd: String? = null
    var launchedEnv: Map<String, String> = emptyMap()
    var launchedKeepFocus = false
    var exitCode: Int? = 3
    val awaitedWindowIds = mutableListOf<Long>()
    var textOverride: String? = null

    override fun sessions(): List<KittySession> = sessions

    override fun activeSessionId(): Long? = active

    override suspend fun focus(ids: List<Long>): Boolean {
        focused += ids
        return true
    }

    override suspend fun close(ids: List<Long>): Int {
        closed += ids
        return ids.size
    }

    override suspend fun launch(
        args: List<String>,
        cwd: String?,
        env: Map<String, String>,
        windowTitle: String?,
        tabTitle: String?,
        keepFocus: Boolean,
    ): Long {
        launchedArgs = args
        launchedCwd = cwd
        launchedEnv = env
        launchedKeepFocus = keepFocus
        return 77L
    }

    override suspend fun awaitChildExit(windowId: Long): Int? {
        awaitedWindowIds += windowId
        return exitCode
    }

    override fun writeBytes(sessionId: Long, bytes: ByteArray, bracketedPaste: Boolean): Boolean {
        written += Triple(sessionId, bytes.decodeToString(), bracketedPaste)
        return true
    }

    override fun sendKeys(sessionId: Long, keys: List<String>): Boolean {
        sentKeys += sessionId to keys
        return true
    }

    override fun scrollLines(sessionId: Long, lines: Int): Boolean {
        scrolled += lines
        return true
    }

    override fun scrollToStart(sessionId: Long): Boolean {
        scrolled += "start"
        return true
    }

    override fun scrollToEnd(sessionId: Long): Boolean {
        scrolled += "end"
        return true
    }

    val signals = mutableListOf<Pair<Long, String>>()

    override fun signal(sessionId: Long, signalName: String): Boolean {
        signals += sessionId to signalName
        return true
    }

    override fun text(sessionId: Long, extent: String): String = textOverride ?: "text:$sessionId:$extent"

    override fun colors(configured: Boolean): String {
        colorRequests += configured
        return colorLines
    }
}
