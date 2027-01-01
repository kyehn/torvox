package terminal.emulator.remote

import kotlinx.coroutines.test.runTest
import kotlinx.serialization.json.Json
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

    /**
     * 窗口条目带视口几何与来源标记：`lines`/`columns` 是会话当前网格，`is_self`
     * 只在请求来源窗口等于该窗口时为真（无来源窗口时全为假，不猜成活动会话）。
     */
    @Test
    fun `ls reports window geometry and whether it is the request source`() = runTest {
        val response = dispatch("ls", windowId = 9L)

        val windows =
            Json
                .parseToJsonElement(response.getValue("data").jsonPrimitive.content)
                .jsonArray
                .single()
                .jsonObject
                .getValue("tabs")
                .jsonArray
                .flatMap { it.jsonObject.getValue("windows").jsonArray }
                .map { it.jsonObject }
        assertEquals(listOf(5L, 9L), windows.map { it.getValue("id").jsonPrimitive.long })
        assertEquals(listOf(24, 24), windows.map { it.getValue("lines").jsonPrimitive.int })
        assertEquals(listOf(80, 80), windows.map { it.getValue("columns").jsonPrimitive.int })
        val foreground =
            windows.map { window ->
                window.getValue("foreground_processes").jsonArray.map { process ->
                    process.jsonObject.getValue("pid").jsonPrimitive.long to
                        process.jsonObject.getValue("cmdline").jsonArray.map { it.jsonPrimitive.content }
                }
            }
        assertEquals(
            "前台进程组按窗口上报，取不到时为空",
            listOf(listOf(100L to listOf("vim", "a.txt")), emptyList()),
            foreground,
        )
        assertEquals(
            "只有来源窗口是 self",
            listOf(false, true),
            windows.map { it.getValue("is_self").jsonPrimitive.boolean },
        )

        val noSource = dispatch("ls")
        val anySelf =
            Json
                .parseToJsonElement(noSource.getValue("data").jsonPrimitive.content)
                .jsonArray
                .single()
                .jsonObject
                .getValue("tabs")
                .jsonArray
                .flatMap { it.jsonObject.getValue("windows").jsonArray }
                .any { it.jsonObject.getValue("is_self").jsonPrimitive.boolean }
        assertFalse("没有来源窗口时不得猜测 self", anySelf)
    }

    @Test
    fun `ls reports one tab per session and marks the active one focused`() = runTest {
        val response = dispatch("ls")

        assertTrue(response.ok())
        // 与 kitty 一致：data 是 JSON 字符串，客户端自行解析。
        val osWindow =
            Json
                .parseToJsonElement(response.getValue("data").jsonPrimitive.content)
                .jsonArray
                .single()
                .jsonObject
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
        assertEquals(listOf(Triple(9L, "hello", KittyBracketedPaste.Disable)), host.written)
    }

    @Test
    fun `an empty match expression is ignored instead of selecting every session`() = runTest {
        // kitty 按真值判断选择器：空串等于缺省，目标回到来源/活动会话，绝不是全部会话。
        assertTrue(dispatch("close-window", payload = """{"match":""}""", windowId = 9L).ok())
        assertEquals(listOf(listOf(9L)), host.closed)

        assertTrue(dispatch("send-text", payload = """{"match":"","text":"x"}""").ok())
        assertEquals(listOf(Triple(5L, "x", KittyBracketedPaste.Disable)), host.written)

        assertTrue(dispatch("signal-child", payload = """{"match":"","signals":["SIGINT"]}""").ok())
        assertEquals(listOf(5L to "SIGINT"), host.signals)
    }

    @Test
    fun `self uses the calling window id and falls back to the active session`() = runTest {
        dispatch("focus-window", windowId = 9L)
        dispatch("focus-window")

        assertEquals(listOf(listOf(9L), listOf(5L)), host.focused)
    }

    @Test
    fun `ls supports match match-tab self and rejects formats it cannot produce`() = runTest {
        fun lsIds(response: JsonObject): List<Long> = Json
            .parseToJsonElement(response.getValue("data").jsonPrimitive.content)
            .jsonArray
            .single()
            .jsonObject
            .getValue("tabs")
            .jsonArray
            .map { it.jsonObject.getValue("id").jsonPrimitive.long }

        assertTrue(dispatch("ls", payload = """{"match":"cwd:/home"}""").let { lsIds(it) } == listOf(9L))
        assertTrue(dispatch("ls", payload = """{"match_tab":"title:^shell$"}""").let { lsIds(it) } == listOf(5L))
        assertTrue(dispatch("ls", payload = """{"self":true}""", windowId = 9L).let { lsIds(it) } == listOf(9L))
        assertTrue(
            "self 缺省来源窗口时结果为空，不得顶替活动会话",
            dispatch("ls", payload = """{"self":true}""").let { lsIds(it) }.isEmpty(),
        )
        assertTrue(
            "match_tab 覆盖 match 的窗口结果（kitty windows_for_payload 语义）",
            dispatch("ls", payload = """{"match":"cwd:/home","match_tab":"title:^shell$"}""")
                .let { lsIds(it) } == listOf(5L),
        )
        assertFalse(
            "match 无匹配时即使有 match_tab 也必须报错",
            dispatch("ls", payload = """{"match":"id:999","match_tab":"title:^shell$"}""").ok(),
        )
        assertFalse("all 不是 ls 的协议字段", dispatch("ls", payload = """{"all":true}""").ok())
        // 负数 id 与 kitty 一致：相对最大 id + 1 倒数（-1 是最大 id）。
        assertTrue(dispatch("ls", payload = """{"match":"id:-1"}""").let { lsIds(it) } == listOf(9L))
        assertFalse(
            "ignore_no_match 不是 ls 的协议字段",
            dispatch("ls", payload = """{"match":"id:999","ignore_no_match":true}""").ok(),
        )
        assertTrue(
            "显式空串 match 按真值忽略，回到来源/活动窗口而不是全部会话",
            dispatch("ls", payload = """{"match":""}""", windowId = 9L).let { lsIds(it) } == listOf(9L),
        )

        val sessionFormat = dispatch("ls", payload = """{"output_format":"session"}""")
        assertFalse(sessionFormat.ok())
        assertTrue(sessionFormat.error().contains("session"))
        assertFalse(dispatch("ls", payload = """{"all_env_vars":true}""").ok())
        val noMatch = dispatch("ls", payload = """{"match":"id:999"}""")
        assertFalse(noMatch.ok())
    }

    @Test
    fun `focus uses only match and focuses the first matched target`() = runTest {
        assertTrue(dispatch("focus-window", payload = """{"match":"title:.*"}""").ok())
        assertTrue(dispatch("focus-tab", payload = """{"match":"title:.*"}""").ok())
        assertTrue(dispatch("focus-tab", windowId = 9L).ok())
        assertEquals(listOf(listOf(5L), listOf(5L), listOf(9L)), host.focused)

        assertFalse("focus 不接受 match_tab", dispatch("focus-window", payload = """{"match_tab":"x"}""").ok())
        assertFalse("focus 不接受 all", dispatch("focus-window", payload = """{"all":true}""").ok())
    }

    @Test
    fun `get-colors rejects unmatched selectors and non-protocol selector fields`() = runTest {
        val unmatched = dispatch("get-colors", payload = """{"match":"id:999"}""")
        assertFalse(unmatched.ok())
        assertTrue(unmatched.error().contains("没有匹配"))
        assertTrue(host.colorRequests.isEmpty())

        assertFalse(
            "get-colors 不接受 ignore_no_match",
            dispatch("get-colors", payload = """{"match":"id:999","ignore_no_match":true}""").ok(),
        )
        assertFalse(
            "get-colors 不接受 exclude_active",
            dispatch("get-colors", payload = """{"match":"id:5","exclude_active":true}""").ok(),
        )
        assertTrue(host.colorRequests.isEmpty())
    }

    @Test
    fun `get-colors targets the request source when no selector is given`() = runTest {
        val response = dispatch("get-colors", windowId = 9L)

        assertTrue(response.ok())
        assertEquals(listOf(9L), host.colorTargets)
    }

    @Test
    fun `get-colors defaults to the active session`() = runTest {
        host.colorLines = "background #101010"

        val response = dispatch("get-colors")

        assertEquals(host.colorLines, response.getValue("data").jsonPrimitive.content)
        assertEquals(listOf(5L), host.colorTargets)
        assertEquals(listOf(false), host.colorRequests)
    }

    @Test
    fun `new-window honours title and new-tab while rejecting new-tab false`() = runTest {
        val accepted =
            dispatch(
                "new-window",
                payload = """{"args":["sh"],"title":"Hi","window_type":"kitty","new_tab":true}""",
            )

        assertTrue(accepted.ok())
        assertEquals("Hi", host.launchedWindowTitle)
        assertEquals(listOf("sh"), host.launchedArgs)
        val rejected = dispatch("new-window", payload = """{"new_tab":false}""")
        assertFalse(rejected.ok())
        assertTrue(rejected.error().contains("new_tab"))
    }

    @Test
    fun `unsupported fields and wrong field types are rejected explicitly`() = runTest {
        val unknownField = dispatch("focus-window", payload = """{"bogus":1}""")
        assertFalse(unknownField.ok())
        assertTrue(unknownField.error().contains("bogus"))

        val badSelector = dispatch("focus-window", payload = """{"all":"yes"}""")
        assertFalse(badSelector.ok())
        assertTrue(badSelector.error().contains("all"))

        val badText = dispatch("send-text", payload = """{"text":5}""")
        assertFalse(badText.ok())
        assertTrue(badText.error().contains("text"))

        val badPaste = dispatch("send-text", payload = """{"text":"x","bracketed_paste":"sometimes"}""")
        assertFalse(badPaste.ok())
        assertTrue(badPaste.error().contains("bracketed_paste"))

        val badExtent = dispatch("get-text", payload = """{"extent":5}""")
        assertFalse(badExtent.ok())
        assertTrue(badExtent.error().contains("extent"))

        val badAmount = dispatch("scroll-window", payload = """{"amount":{"n":1}}""")
        assertFalse(badAmount.ok())
        assertTrue(badAmount.error().contains("amount"))
    }

    @Test
    fun `unknown top-level fields and malformed envelope types are rejected`() {
        val invalid =
            listOf(
                """{"cmd":"ls","cancel_async":true}""",
                """{"cmd":"ls","stream":"yes"}""",
                """{"cmd":"ls","stream_id":""}""",
                """{"cmd":"ls","payload":[]}""",
                """{"cmd":"ls","version":"0.26"}""",
                """{"cmd":"ls","version":[]}""",
                """{"cmd":"ls","version":[0,"26"]}""",
                """{"cmd":"ls","version":[0,-1]}""",
                """{"cmd":"ls","no_response":"yes"}""",
                """{"cmd":"ls","kitty_window_id":"5"}""",
                """{"cmd":"ls","async":""}""",
                """{"cmd":""}""",
            )
        for (body in invalid) {
            assertThrows(KittyRemoteException::class.java) { parseKittyRequest(body.toByteArray()) }
        }
        // 非法 UTF-8 不得被替换字符静默改写后解析成功。
        assertThrows(KittyRemoteException::class.java) {
            parseKittyRequest(byteArrayOf(0x7B, 0x22, 0x63, 0x6D, 0x64, 0x22, 0x3A, 0x22, 0xFF.toByte(), 0x22, 0x7D))
        }
        // stream:false 不是流式请求。
        assertFalse(parseKittyRequest("""{"cmd":"ls","stream":false}""".toByteArray()).streams)
        assertTrue(
            parseKittyRequest(
                """{"cmd":"ls","payload":null,"kitty_window_id":null,"version":null}""".toByteArray(),
            ).cmd ==
                "ls",
        )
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
    fun `a failing target does not stop the remaining targets and is reported`() = runTest {
        host.failingSessions = setOf(5L)

        val response = dispatch("send-text", payload = """{"all":true,"text":"x"}""")

        assertFalse(response.ok())
        assertTrue("错误必须指明失败的会话", response.error().contains("5"))
        assertEquals(
            "失败目标之后的目标仍必须收到文本",
            listOf(5L, 9L),
            host.written.map { it.first },
        )
    }

    @Test
    fun `all targets are attempted before reporting a signal failure`() = runTest {
        host.failingSessions = setOf(5L)

        val response = dispatch("signal-child", payload = """{"match":"title:.*","signals":["SIGINT"]}""")

        assertFalse(response.ok())
        assertEquals(listOf(5L to "SIGINT", 9L to "SIGINT"), host.signals)
    }

    @Test
    fun `an unknown signal name is rejected before any signal is delivered`() = runTest {
        val response =
            dispatch("signal-child", payload = """{"match":"title:.*","signals":["SIGTERM","SIGBOGUS"]}""")

        assertFalse(response.ok())
        assertTrue(response.error().contains("SIGBOGUS"))
        assertTrue("未知名称不能留下部分送达", host.signals.isEmpty())
    }

    @Test
    fun `send-text rejects data and text together`() = runTest {
        val response = dispatch("send-text", payload = """{"match":"id:5","data":"text:x","text":"y"}""")

        assertFalse(response.ok())
        assertTrue(response.error().contains("只能给一个"))
        assertTrue(host.written.isEmpty())
    }

    @Test
    fun `configured get-colors still rejects a malformed match expression`() = runTest {
        val response = dispatch("get-colors", payload = """{"configured":true,"match":"bogus:1"}""")

        assertFalse(response.ok())
        assertTrue(response.error().contains("bogus"))
        assertTrue(host.colorRequests.isEmpty())
    }

    @Test
    fun `send-text writes raw bytes to every matched session`() = runTest {
        val response =
            dispatch("send-text", payload = """{"all":true,"text":"echo hi","bracketed_paste":"enable"}""")

        assertTrue(response.ok())
        assertEquals(
            listOf(
                Triple(5L, "echo hi", KittyBracketedPaste.Enable),
                Triple(9L, "echo hi", KittyBracketedPaste.Enable),
            ),
            host.written,
        )
    }

    @Test
    fun `send-text accepts the official data encodings`() = runTest {
        dispatch("send-text", payload = """{"match":"id:5","data":"text:hi","bracketed_paste":"auto"}""")
        dispatch("send-text", payload = """{"match":"id:5","data":"base64:aGk="}""")

        assertEquals(
            listOf(Triple(5L, "hi", KittyBracketedPaste.Auto), Triple(5L, "hi", KittyBracketedPaste.Disable)),
            host.written,
        )
    }

    @Test
    fun `send-text legacy text field is literal even with encoding prefixes`() = runTest {
        dispatch("send-text", payload = """{"match":"id:5","text":"base64:!!"}""")
        dispatch("send-text", payload = """{"match":"id:5","text":"text:hi"}""")

        assertEquals(
            listOf(
                Triple(5L, "base64:!!", KittyBracketedPaste.Disable),
                Triple(5L, "text:hi", KittyBracketedPaste.Disable),
            ),
            host.written,
        )
    }

    @Test
    fun `send-text rejects invalid base64 instead of sending garbage`() = runTest {
        val response = dispatch("send-text", payload = """{"match":"id:5","data":"base64:!!"}""")

        assertFalse(response.ok())
        assertTrue(response.error().contains("base64"))
        assertTrue(host.written.isEmpty())
    }

    @Test
    fun `send-text rejects unknown data encodings instead of typing them`() = runTest {
        val response = dispatch("send-text", payload = """{"match":"id:5","data":"session:start"}""")

        assertFalse(response.ok())
        assertTrue(response.error().contains("session"))
        assertTrue(host.written.isEmpty())
    }

    @Test
    fun `send-key forwards the key expressions to the host`() = runTest {
        val response = dispatch("send-key", payload = """{"match":"id:5","keys":["ctrl+a","f1"]}""")

        assertTrue(response.ok())
        assertEquals(listOf(5L to listOf("ctrl+a", "f1")), host.sentKeys)
    }

    @Test
    fun `scroll-window maps start end and the official amount lists`() = runTest {
        dispatch("scroll-window", payload = """{"match":"id:5","amount":"start"}""")
        dispatch("scroll-window", payload = """{"match":"id:5","amount":"end"}""")
        dispatch("scroll-window", payload = """{"match":"id:5","amount":-3}""")
        dispatch("scroll-window", payload = """{"match":"id:5","amount":[2,"l"]}""")
        dispatch("scroll-window", payload = """{"match":"id:5","amount":[-1,"p"]}""")
        dispatch("scroll-window", payload = """{"match":"id:5","amount":[3,"u"]}""")
        dispatch("scroll-window", payload = """{"match":"id:5","amount":["start",null]}""")
        dispatch("scroll-window", payload = """{"match":"id:5","amount":["end",null]}""")

        // 宿主 scrollLines 沿 kitty 方向：正数向下/向新内容，负数向上/向历史。
        // 2l = +2；-1p = -24；3u 是反向滚动（向历史拉回 3 行）= -3。
        assertEquals(listOf("start", "end", -3, 2, -24, -3, "start", "end"), host.scrolled)
    }

    @Test
    fun `scroll-window rounds fractional lines and pages and rejects fractional u`() = runTest {
        assertTrue(dispatch("scroll-window", payload = """{"match":"id:5","amount":[0.4,"l"]}""").ok())
        assertTrue(dispatch("scroll-window", payload = """{"match":"id:5","amount":[0.5,"l"]}""").ok())
        assertTrue(dispatch("scroll-window", payload = """{"match":"id:5","amount":[0.5,"p"]}""").ok())
        assertTrue(dispatch("scroll-window", payload = """{"match":"id:5","amount":[-3,"u"]}""").ok())
        // 0 行不触发滚动，其余按宿主沿用的 kitty 方向直达。
        assertEquals(listOf(1, 12, -3), host.scrolled)

        val fractional = dispatch("scroll-window", payload = """{"match":"id:5","amount":[1.5,"u"]}""")
        assertFalse(fractional.ok())
        assertTrue(fractional.error().contains("整数"))
        assertEquals(3, host.scrolled.size)
    }

    @Test
    fun `scroll-window rejects amounts outside the supported integer range`() = runTest {
        val response = dispatch("scroll-window", payload = """{"match":"id:5","amount":[1e30,"l"]}""")

        assertFalse(response.ok())
        assertTrue(response.error().contains("超出范围"))
        assertTrue(host.scrolled.isEmpty())
    }

    @Test
    fun `scroll-window rejects the prompt unit it cannot honour`() = runTest {
        val response = dispatch("scroll-window", payload = """{"match":"id:5","amount":[1,"r"]}""")

        assertFalse(response.ok())
        assertTrue(response.error().contains("r"))
        val badStart = dispatch("scroll-window", payload = """{"match":"id:5","amount":["start","l"]}""")
        assertFalse(badStart.ok())
        assertTrue(badStart.error().contains("null"))
        assertTrue(host.scrolled.isEmpty())
    }

    @Test
    fun `scroll-window validates the amount before resolving targets`() = runTest {
        // amount 的合法性不取决于有几个目标，畸形请求必须报错。
        val response = dispatch("scroll-window", payload = """{"amount":[1,"r"]}""")

        assertFalse(response.ok())
        assertTrue(response.error().contains("r"))
        assertTrue(host.scrolled.isEmpty())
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
    fun `get-text rejects formatting options instead of returning plain text`() = runTest {
        for (option in listOf("ansi", "cursor", "wrap_markers", "clear_selection")) {
            val response = dispatch("get-text", payload = """{"match":"id:5","$option":true}""")
            assertFalse("应拒绝 $option", response.ok())
            assertTrue(response.error().contains(option))
        }
    }

    @Test
    fun `ignore_no_match is only accepted by close commands`() = runTest {
        assertTrue(dispatch("close-window", payload = """{"match":"id:999","ignore_no_match":true}""").ok())
        assertTrue(host.closed.isEmpty())
        assertFalse(dispatch("close-window", payload = """{"match":"id:999"}""").ok())
        assertFalse(dispatch("focus-window", payload = """{"match":"id:999","ignore_no_match":true}""").ok())
        assertFalse(dispatch("get-text", payload = """{"match":"id:999","ignore_no_match":true}""").ok())
        assertTrue(host.focused.flatten().isEmpty())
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
    fun `get-text returns only the first matched session like kitty`() = runTest {
        val response = dispatch("get-text", payload = """{"match":"title:.*","extent":"screen"}""")

        assertTrue(response.ok())
        assertEquals("text:5:screen", response.getValue("data").jsonPrimitive.content)
        assertFalse("get-text 不接受 all", dispatch("get-text", payload = """{"all":true}""").ok())
    }

    @Test
    fun `all takes precedence over match like kitty`() = runTest {
        dispatch("send-text", payload = """{"all":true,"match":"id:9","text":"x"}""")

        assertEquals(
            listOf(
                Triple(5L, "x", KittyBracketedPaste.Disable),
                Triple(9L, "x", KittyBracketedPaste.Disable),
            ),
            host.written,
        )
    }

    @Test
    fun `get-text rejects a response over the size limit`() = runTest {
        host.textOverride = "x".repeat(KittyProtocol.MAX_FRAME_BYTES + 1)

        val response = dispatch("get-text", payload = """{"match":"id:5","extent":"all"}""")

        assertFalse(response.ok())
        assertTrue(response.error().contains("大小上限"))
    }

    @Test
    fun `get-colors returns the host lines as response data`() = runTest {
        host.colorLines = "background #101010\nforeground #f0f0f0"

        val response = dispatch("get-colors", payload = """{"configured":true}""")

        assertEquals(host.colorLines, response.getValue("data").jsonPrimitive.content)
        assertEquals(listOf(true), host.colorRequests)
        assertEquals("configured 忽略窗口选择", listOf<Long?>(null), host.colorTargets)
    }

    @Test
    fun `get-colors reads the first matched window like kitty`() = runTest {
        dispatch("get-colors", payload = """{"match":"id:9"}""")

        assertEquals(listOf(false), host.colorRequests)
        assertEquals("必须按第一个匹配窗口取色", listOf<Long?>(9L), host.colorTargets)
    }

    @Test
    fun `launch forwards its fields and returns the created window id as data`() = runTest {
        val accepted =
            dispatch(
                "launch",
                payload =
                """{"args":["bash","-l"],"cwd":"/tmp","env":{"A":"1"},"window_title":"w","tab_title":"t","keep_focus":true}""",
            )
        assertTrue(accepted.ok())
        assertEquals("77", accepted.getValue("data").jsonPrimitive.content)
        assertEquals(listOf("bash", "-l"), host.launchedArgs)
        assertEquals("/tmp", host.launchedCwd)
        assertEquals(mapOf("A" to "1"), host.launchedEnv)
        assertEquals("w", host.launchedWindowTitle)
        assertEquals("t", host.launchedTabTitle)
        assertTrue(host.launchedKeepFocus)
    }

    @Test
    fun `launch with wait_for_child_to_exit returns the exit code as data`() = runTest {
        host.launchOutcome = KittyLaunchOutcome.Exited(3)
        val response = dispatch("launch", payload = """{"wait_for_child_to_exit":true}""")

        assertTrue(response.ok())
        assertEquals("3", response.getValue("data").jsonPrimitive.content)
        assertTrue(host.launchedWaitForChildExit)

        host.launchOutcome = KittyLaunchOutcome.Exited(null)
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
    fun `launch rejects fields it cannot honour instead of ignoring them`() = runTest {
        val unhonoured =
            listOf(
                """{"hold":true}""",
                """{"stdin_source":"@screen"}""",
                """{"type":"tab"}""",
                """{"location":"vsplit"}""",
                """{"copy_colors":true}""",
                """{"os_window_title":"x"}""",
            )
        for (payload in unhonoured) {
            val response = dispatch("launch", payload = payload)
            assertFalse("应拒绝 $payload", response.ok())
            assertTrue(response.error().contains("字段不受支持"))
        }
        assertTrue(host.launchedArgs.isEmpty())
    }

    /**
     * 官方客户端（kitten 0.51.1）实际发出的默认载荷：
     *
     * `launch` 为 `{"dock_edge":"bottom","dock_size":"1","location":"default",
     * "logo_alpha":-1,"os_window_state":"normal","stdin_source":"none","type":"window"}`
     * （顶层恒带 `async`）；`new-window` 只带 `{"window_type":"kitty"}`。
     * 载荷由 `kitten @ …` 连到假 RC socket 实测抓取。`capture-output` 是同一放行集里
     * 的另一个默认字段（老版本客户端会带上），一并覆盖。
     */
    @Test
    fun `launch accepts the fields the official client always sends at their defaults`() = runTest {
        val response =
            dispatch(
                "launch",
                payload =
                """{"type":"window","dock_edge":"bottom","dock_size":"1","location":"default",""" +
                    """"stdin_source":"none","logo_alpha":-1,"os_window_state":"normal",""" +
                    """"capture_output":"none"}""",
            )

        assertTrue(response.ok())
        val captured = dispatch("launch", payload = """{"capture_output":"ansi"}""")
        assertFalse("无法兑现的输出捕获必须明确拒绝", captured.ok())
        assertTrue(captured.error().contains("capture_output"))
    }

    /**
     * 官方客户端（kitten 0.51.1）各命令的默认载荷实测抓取：
     *
     * - `ls` → `{"output_format":"json"}`
     * - `get-text` → `{"extent":"screen"}`
     * - `get-colors` → `{}`
     * - `send-text hello` → `{"bracketed_paste":"disable","data":"base64:aGVsbG8="}`
     * - `send-key ctrl+a` → `{"keys":["ctrl+a"]}`
     * - `scroll-window 3` → `{"amount":[3,"l"]}`
     * - `focus-window` → `{}`
     * - `signal-child` → `{"signals":["SIGINT"]}`
     *
     * 任何一条被拒都意味着官方客户端的那条命令直接不可用。
     */
    @Test
    fun `every command accepts the payload a real kitten sends by default`() = runTest {
        val defaults =
            mapOf(
                "ls" to """{"output_format":"json"}""",
                "get-text" to """{"extent":"screen"}""",
                "get-colors" to "{}",
                "send-text" to """{"bracketed_paste":"disable","data":"base64:aGVsbG8="}""",
                "send-key" to """{"keys":["ctrl+a"]}""",
                "scroll-window" to """{"amount":[3,"l"]}""",
                "focus-window" to "{}",
                "signal-child" to """{"signals":["SIGINT"]}""",
            )
        for ((cmd, payload) in defaults) {
            val response = dispatch(cmd, payload = payload)
            assertTrue("$cmd $payload 必须被接受: ${response["error"]}", response.ok())
        }
    }

    @Test
    fun `new-window accepts window_type kitty but rejects other window types`() = runTest {
        assertTrue(dispatch("new-window", payload = """{"window_type":"kitty"}""").ok())

        val rejected = dispatch("new-window", payload = """{"window_type":"os"}""")
        assertFalse(rejected.ok())
        assertTrue(rejected.error().contains("window_type"))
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
                rows = 24,
                cols = 80,
                foregroundProcesses = listOf(KittyForegroundProcess(pid = 100, cmdline = listOf("vim", "a.txt"))),
            ),
            KittySession(
                id = 9L,
                title = "",
                cmdline = listOf("bash"),
                cwd = "/home",
                pid = 43L,
                isFocused = false,
                rows = 24,
                cols = 80,
            ),
        )
    private val active: Long? = 5L
    val focused = mutableListOf<List<Long>>()
    val closed = mutableListOf<List<Long>>()
    val written = mutableListOf<Triple<Long, String, KittyBracketedPaste>>()
    val sentKeys = mutableListOf<Pair<Long, List<String>>>()
    val scrolled = mutableListOf<Any>()
    val colorRequests = mutableListOf<Boolean>()
    var colorLines = ""
    var launchedArgs: List<String> = emptyList()
    var launchedCwd: String? = null
    var launchedEnv: Map<String, String> = emptyMap()
    var launchedWindowTitle: String? = null
    var launchedTabTitle: String? = null
    var launchedKeepFocus = false
    var launchedWaitForChildExit = false
    var launchOutcome: KittyLaunchOutcome = KittyLaunchOutcome.Window(77L)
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
        waitForChildExit: Boolean,
    ): KittyLaunchOutcome {
        launchedArgs = args
        launchedCwd = cwd
        launchedEnv = env
        launchedWindowTitle = windowTitle
        launchedTabTitle = tabTitle
        launchedKeepFocus = keepFocus
        launchedWaitForChildExit = waitForChildExit
        return launchOutcome
    }

    /** 这些会话的动作返回失败（模拟会话在快照之后被关闭）。 */
    var failingSessions: Set<Long> = emptySet()

    override fun writeBytes(sessionId: Long, bytes: ByteArray, bracketedPaste: KittyBracketedPaste): Boolean {
        written += Triple(sessionId, bytes.decodeToString(), bracketedPaste)
        return sessionId !in failingSessions
    }

    override fun sendKeys(sessionId: Long, keys: List<String>): Boolean {
        sentKeys += sessionId to keys
        return sessionId !in failingSessions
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

    override fun signal(sessionId: Long, signalNames: List<String>): Boolean {
        // 与真实宿主一致：未知名称在记录/送达任何信号前抛错。
        for (name in signalNames) {
            if (name !in KNOWN_SIGNALS) throw KittyRemoteException("不支持的信号: $name")
        }
        signals += signalNames.map { sessionId to it }
        return sessionId !in failingSessions
    }

    private companion object {
        val KNOWN_SIGNALS = setOf("SIGINT", "SIGTERM", "SIGCONT")
    }

    override fun text(sessionId: Long, extent: String): String = textOverride ?: "text:$sessionId:$extent"

    val colorTargets = mutableListOf<Long?>()

    override fun colors(sessionId: Long?, configured: Boolean): String {
        colorRequests += configured
        colorTargets += sessionId
        return colorLines
    }
}
