package terminal.emulator.remote

import android.net.LocalSocket
import android.net.LocalSocketAddress
import android.os.Process
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import terminal.emulator.MainActivity
import terminal.emulator.UxTestUtils
import terminal.emulator.runtime.SessionEntry
import terminal.emulator.waitForSession
import java.util.Base64
import java.util.concurrent.atomic.AtomicReference

/**
 * 远程控制经**真实宿主**到 PTY 的端到端路径。
 *
 * 分发层单测只证明「请求被解码成宿主调用」，监听端测试只证明「帧能在 LocalSocket 上往返」。
 * 这里把两者接起来：官方协议的 send-text / send-key 经 [KittyRemoteServer]、
 * [KittyCommandDispatcher]、[terminal.emulator.TerminalViewModel] 的宿主实现写进真实
 * shell 的 PTY，再用 get-text 读回终端内容断言命令确实执行了。
 *
 * 官方 release 的 `kitten @` 由 [terminal.emulator.remote.KittyOfficialClientInstrumentedTest]
 * 在设备内验证；本类补上设备内 LocalSocket 下客户端写完即关的 `no_response` 路径。
 */
class KittyEndToEndInstrumentedTest {
    @get:Rule
    val composeTestRule = createAndroidComposeRule<MainActivity>()

    @Test
    fun sendTextAndSendKeyReachTheShellThroughTheRealHost() {
        composeTestRule.waitForSession()
        val terminalViewModel = AtomicReference<terminal.emulator.TerminalViewModel>()
        composeTestRule.activityRule.scenario.onActivity { activity ->
            terminalViewModel.set(activity.terminalViewModel)
        }
        val viewModel = terminalViewModel.get()
        val sessionId =
            runBlocking {
                viewModel.setKittyRemoteControl(true)
                val ready =
                    UxTestUtils.pollUntilTrue(timeoutMs = SETTINGS_TIMEOUT_MS, intervalMs = 100) {
                        viewModel.runtime.kittyListenOn.isNotEmpty()
                    }
                assertTrue("kitty Remote Control 开关必须在期限内生效", ready != null)
                viewModel.createSessionAwait(null) ?: error("新建会话失败")
            }
        try {
            val windowId =
                viewModel.runtime.kittyWindows().firstOrNull { it.sessionId == sessionId }?.windowId
                    ?: error("新会话没有 kitty 窗口 id")
            // 屏幕回显里出现的是未展开的命令行，断言展开后的结果才证明命令真的执行了。
            sendWithoutResponse(
                """{"cmd":"send-text","no_response":true,"kitty_window_id":$windowId,""" +
                    """"payload":{"match":"id:$windowId","data":"base64:${base64(
                        "echo KITTY_$((40 + 2))_TEXT\n",
                    )}","bracketed_paste":"disable"}}""",
            )
            awaitScreenText(windowId, "KITTY_42_TEXT")

            sendWithoutResponse(
                """{"cmd":"send-text","no_response":true,"kitty_window_id":$windowId,""" +
                    """"payload":{"match":"id:$windowId","data":"base64:${base64(
                        "echo KITTY_KEY_$((6 * 7))",
                    )}","bracketed_paste":"disable"}}""",
            )
            sendWithoutResponse(
                """{"cmd":"send-key","no_response":true,"kitty_window_id":$windowId,"payload":{"match":"id:$windowId","keys":["enter"]}}""",
            )
            awaitScreenText(windowId, "KITTY_KEY_42")
        } finally {
            runBlocking {
                viewModel.closeSessionAwait(sessionId)
                // 监听端是进程级的：必须确认它已停止，否则下一个测试的 ViewModel
                // 会绑同一个 abstract socket 名而失败。
                disableKittyAndWait(viewModel)
            }
        }
    }

    @Test
    fun aSessionCreatedBeforeTheSwitchIsEnabledGetsAWindowId() {
        composeTestRule.waitForSession()
        val terminalViewModel = AtomicReference<terminal.emulator.TerminalViewModel>()
        composeTestRule.activityRule.scenario.onActivity { activity ->
            terminalViewModel.set(activity.terminalViewModel)
        }
        val viewModel = terminalViewModel.get()
        val sessionId =
            runBlocking {
                disableKittyAndWait(viewModel)
                viewModel.createSessionAwait(null) ?: error("新建会话失败")
            }
        try {
            // 窗口 id 恒分配、开关只管监听与环境注入：开启前创建的会话也必须可寻址。
            val windowId =
                viewModel.runtime.kittyWindows().firstOrNull { it.sessionId == sessionId }?.windowId
                    ?: error("开关关闭时创建的会话也必须有窗口 id")
            assertEquals(sessionId, viewModel.runtime.kittySessionId(windowId))
        } finally {
            runBlocking {
                viewModel.closeSessionAwait(sessionId)
                disableKittyAndWait(viewModel)
            }
        }
    }

    /**
     * 子进程在会话创建期间就退出时，退出码仍必须送到等待方（`launch --wait-for-child-to-exit`
     * 的宿主原语）。
     *
     * 原生会话一 spawn 就可能退出，而 Kotlin 条目在 spawn 返回后才登记：这期间渲染线程
     * 取走的退出事件曾按 id 查不到条目而被静默丢弃，等待方永久挂起、会话带着死子进程泄漏。
     * 这里连做三轮，断言退出信号总能在期限内完成且码是真实退出码。
     */
    @Test
    fun aChildThatExitsDuringCreationStillDeliversItsExitCode() {
        composeTestRule.waitForSession()
        val terminalViewModel = AtomicReference<terminal.emulator.TerminalViewModel>()
        composeTestRule.activityRule.scenario.onActivity { activity ->
            terminalViewModel.set(activity.terminalViewModel)
        }
        val viewModel = terminalViewModel.get()
        repeat(3) { round ->
            var registered: SessionEntry? = null
            val sessionId =
                runBlocking {
                    viewModel.createSessionAwait("/system/bin/sh -c 'exit 7'") { registered = it }
                }
            val entry = checkNotNull(registered) { "第 $round 轮：会话必须已登记" }
            val exitCode =
                runBlocking {
                    withTimeoutOrNull(EXIT_TIMEOUT_MS) { entry.exitSignal.await() }
                }
            assertEquals("第 $round 轮：创建期间退出也必须回报真实退出码", 7, exitCode)
            assertTrue(
                "第 $round 轮：返回的会话 id 必须与登记的条目一致",
                sessionId == null || sessionId == entry.sessionId,
            )
            // 非零退出的活动会话停在 [Process completed] 提示上：关掉再进入下一轮。
            runBlocking { viewModel.closeSessionAwait(entry.sessionId) }
        }
    }

    /**
     * `get-text` 的各 extent 按真实屏幕状态取内容：`all` 含回滚区、`alternate` 只在
     * 备用屏激活时可读，退出备用屏后必须明确报错。
     */
    @Test
    fun getTextExtentsFollowTheScreenState() {
        composeTestRule.waitForSession()
        val terminalViewModel = AtomicReference<terminal.emulator.TerminalViewModel>()
        composeTestRule.activityRule.scenario.onActivity { activity ->
            terminalViewModel.set(activity.terminalViewModel)
        }
        val viewModel = terminalViewModel.get()
        val sessionId =
            runBlocking {
                viewModel.setKittyRemoteControl(true)
                assertTrue(
                    "kitty Remote Control 开关必须在期限内生效",
                    UxTestUtils.pollUntilTrue(timeoutMs = SETTINGS_TIMEOUT_MS, intervalMs = 100) {
                        viewModel.runtime.kittyListenOn.isNotEmpty()
                    } != null,
                )
                viewModel.createSessionAwait(null) ?: error("新建会话失败")
            }
        try {
            val windowId =
                viewModel.runtime.kittyWindows().firstOrNull { it.sessionId == sessionId }?.windowId
                    ?: error("新会话没有 kitty 窗口 id")
            // 先写主屏标记，再刷出超过一屏的回滚内容，使标记只剩在回滚区。
            writeText(windowId, "printf 'MAIN_MARKER\\n'; seq 1 100\n")
            // 等「100」独占一行：命令回显里也有 "100"（`seq 1 100`），子串匹配会在
            // 输出尚未到达时就命中。整行相等只有真正打印完 100 行才成立。
            assertTrue(
                "seq 的输出必须出现在屏幕上",
                UxTestUtils.pollUntilTrue(timeoutMs = SCREEN_TIMEOUT_MS, intervalMs = 200) {
                    textOf(windowId, "screen").lines().any { it.trim() == "100" }
                } != null,
            )
            val screen = textOf(windowId, "screen")
            val all = textOf(windowId, "all")
            assertTrue("主屏标记已滚出视口，screen 不应含它：$screen", !screen.contains("MAIN_MARKER"))
            assertTrue("all 必须包含回滚区里的主屏标记", all.contains("MAIN_MARKER"))
            assertTrue("all 必须比 screen 更长（含回滚）", all.length > screen.length)

            // 进入备用屏：alternate 与 alternate_scrollback 都可读。
            writeText(windowId, "printf '\\033[?1049h'; echo ALT_MARKER\n")
            assertTrue(
                "备用屏激活后 alternate 必须返回备用屏内容",
                UxTestUtils.pollUntilTrue(timeoutMs = SCREEN_TIMEOUT_MS, intervalMs = 200) {
                    textOf(windowId, "alternate").contains("ALT_MARKER")
                } != null,
            )
            val alternateScrollback = getText(windowId, "alternate_scrollback")
            assertTrue(
                "备用屏激活时 alternate_scrollback 必须成功：$alternateScrollback",
                alternateScrollback["ok"]?.jsonPrimitive?.content == "true",
            )

            // 退出备用屏：alternate 必须明确报错，而不是返回空文本冒充成功。
            writeText(windowId, "printf '\\033[?1049l'\n")
            val restored =
                UxTestUtils.pollUntilTrue(timeoutMs = SCREEN_TIMEOUT_MS, intervalMs = 200) {
                    val response = getText(windowId, "alternate")
                    response["ok"]?.jsonPrimitive?.content == "false" &&
                        response["error"]?.jsonPrimitive?.content?.contains("备用屏") == true
                }
            assertTrue("退出备用屏后 alternate 必须明确报错", restored != null)
        } finally {
            runBlocking {
                viewModel.closeSessionAwait(sessionId)
                disableKittyAndWait(viewModel)
            }
        }
    }

    /**
     * `get-text --extent selection` 只属于活动会话：后台会话没有选区，不能把活动
     * 会话的选区当成它的内容返回（切换会话即清空选区，见 DESIGN 会话列表）。
     */
    @Test
    fun getTextSelectionBelongsToTheActiveSessionOnly() {
        composeTestRule.waitForSession()
        val terminalViewModel = AtomicReference<terminal.emulator.TerminalViewModel>()
        composeTestRule.activityRule.scenario.onActivity { activity ->
            terminalViewModel.set(activity.terminalViewModel)
        }
        val viewModel = terminalViewModel.get()
        var first: Long? = null
        var second: Long? = null
        try {
            runBlocking {
                viewModel.setKittyRemoteControl(true)
                assertTrue(
                    "kitty Remote Control 开关必须在期限内生效",
                    UxTestUtils.pollUntilTrue(timeoutMs = SETTINGS_TIMEOUT_MS, intervalMs = 100) {
                        viewModel.runtime.kittyListenOn.isNotEmpty()
                    } != null,
                )
                first = viewModel.createSessionAwait(null) ?: error("新建会话失败")
                second = viewModel.createSessionAwait(null) ?: error("新建会话失败")
            }
            val firstWindow =
                viewModel.runtime.kittyWindows().firstOrNull { it.sessionId == first }?.windowId
                    ?: error("会话 $first 没有 kitty 窗口 id")
            val secondWindow =
                viewModel.runtime.kittyWindows().firstOrNull { it.sessionId == second }?.windowId
                    ?: error("会话 $second 没有 kitty 窗口 id")
            writeText(firstWindow, "echo SELECTION_FIRST\n")
            writeText(secondWindow, "echo SELECTION_SECOND\n")
            assertTrue(
                "两个会话的输出都必须落屏",
                UxTestUtils.pollUntilTrue(timeoutMs = SCREEN_TIMEOUT_MS, intervalMs = 200) {
                    textOf(firstWindow, "screen").contains("SELECTION_FIRST") &&
                        textOf(secondWindow, "screen").contains("SELECTION_SECOND")
                } != null,
            )
            // second 是活动会话：全选只作用于它。
            composeTestRule.runOnUiThread { viewModel.selectAll() }
            assertTrue(
                "活动会话的选区文本必须可读",
                UxTestUtils.pollUntilTrue(timeoutMs = SCREEN_TIMEOUT_MS, intervalMs = 200) {
                    textOf(secondWindow, "selection").contains("SELECTION_SECOND")
                } != null,
            )
            assertEquals("后台会话不得返回活动会话的选区", "", textOf(firstWindow, "selection"))
        } finally {
            runBlocking {
                first?.let { viewModel.closeSessionAwait(it) }
                second?.let { viewModel.closeSessionAwait(it) }
                disableKittyAndWait(viewModel)
            }
        }
    }

    /**
     * `get-colors` 取**目标会话**的当前调色板：两个会话各自经 OSC 4 改写同一色位，
     * 查询必须各回各的颜色（kitty 取第一个匹配窗口的 current_colors）。
     */
    @Test
    fun getColorsReadsTheTargetedSession() {
        composeTestRule.waitForSession()
        val terminalViewModel = AtomicReference<terminal.emulator.TerminalViewModel>()
        composeTestRule.activityRule.scenario.onActivity { activity ->
            terminalViewModel.set(activity.terminalViewModel)
        }
        val viewModel = terminalViewModel.get()
        var first: Long? = null
        var second: Long? = null
        try {
            runBlocking {
                viewModel.setKittyRemoteControl(true)
                assertTrue(
                    "kitty Remote Control 开关必须在期限内生效",
                    UxTestUtils.pollUntilTrue(timeoutMs = SETTINGS_TIMEOUT_MS, intervalMs = 100) {
                        viewModel.runtime.kittyListenOn.isNotEmpty()
                    } != null,
                )
                first = viewModel.createSessionAwait(null) ?: error("新建会话失败")
                second = viewModel.createSessionAwait(null) ?: error("新建会话失败")
            }
            val firstWindow =
                viewModel.runtime.kittyWindows().firstOrNull { it.sessionId == first }?.windowId
                    ?: error("会话 $first 没有 kitty 窗口 id")
            val secondWindow =
                viewModel.runtime.kittyWindows().firstOrNull { it.sessionId == second }?.windowId
                    ?: error("会话 $second 没有 kitty 窗口 id")
            val configuredBefore = configuredColors()
            writeText(firstWindow, "printf '\\033]4;1;#ff0000\\007'\n")
            writeText(secondWindow, "printf '\\033]4;1;#00ff00\\007'\n")
            assertTrue(
                "get-colors 必须各回各会话的调色板",
                UxTestUtils.pollUntilTrue(timeoutMs = SCREEN_TIMEOUT_MS, intervalMs = 200) {
                    colorsOf(firstWindow).contains("color1 #ff0000") &&
                        colorsOf(secondWindow).contains("color1 #00ff00")
                } != null,
            )
            assertEquals(
                "configured=true 必须忽略运行期 OSC 4 覆写",
                configuredBefore,
                configuredColors(),
            )
        } finally {
            runBlocking {
                first?.let { viewModel.closeSessionAwait(it) }
                second?.let { viewModel.closeSessionAwait(it) }
                disableKittyAndWait(viewModel)
            }
        }
    }

    /**
     * `get-text --extent last_cmd_output` 经真实宿主随 OSC 133 标记变化：
     * 无标记时明确报错；命令结束后的输出可读且不混入提示符；空输出不回退到上一条。
     */
    @Test
    fun getTextLastCommandOutputFollowsOsc133Marks() {
        composeTestRule.waitForSession()
        val terminalViewModel = AtomicReference<terminal.emulator.TerminalViewModel>()
        composeTestRule.activityRule.scenario.onActivity { activity ->
            terminalViewModel.set(activity.terminalViewModel)
        }
        val viewModel = terminalViewModel.get()
        var sessionId: Long? = null
        try {
            sessionId =
                runBlocking {
                    viewModel.setKittyRemoteControl(true)
                    assertTrue(
                        "kitty Remote Control 开关必须在期限内生效",
                        UxTestUtils.pollUntilTrue(timeoutMs = SETTINGS_TIMEOUT_MS, intervalMs = 100) {
                            viewModel.runtime.kittyListenOn.isNotEmpty()
                        } != null,
                    )
                    viewModel.createSessionAwait(null) ?: error("新建会话失败")
                }
            val windowId =
                viewModel.runtime.kittyWindows().firstOrNull { it.sessionId == sessionId }?.windowId
                    ?: error("新会话没有 kitty 窗口 id")

            // 普通 shell 提示符不带 OSC 133 标记：无法界定输出区，必须明确报错。
            val noMarks = getText(windowId, "last_cmd_output")
            assertTrue(
                "无 OSC 133 标记时必须明确报错：$noMarks",
                noMarks["ok"]?.jsonPrimitive?.content == "false" &&
                    noMarks["error"]?.jsonPrimitive?.content?.contains("OSC 133") == true,
            )

            // 带输出的命令，结束后回到新提示符（A 行）。
            writeText(
                windowId,
                "printf '\\033]133;A\\007\$ \\033]133;B\\007echo hi\\r\\n" +
                    "\\033]133;C\\007LAST_OUT_1\\r\\nLAST_OUT_2\\r\\n\\033]133;A\\007\$ '\n",
            )
            var lastOutput = ""
            val outputSeen =
                UxTestUtils.pollUntilTrue(timeoutMs = SCREEN_TIMEOUT_MS, intervalMs = 200) {
                    val response = getText(windowId, "last_cmd_output")
                    lastOutput = response["data"]?.jsonPrimitive?.content.orEmpty()
                    response["ok"]?.jsonPrimitive?.content == "true" &&
                        lastOutput.contains("LAST_OUT_1") &&
                        lastOutput.contains("LAST_OUT_2") &&
                        !lastOutput.contains("$ ")
                }
            assertNotNull("last_cmd_output 必须返回最后一条命令的输出，实际: $lastOutput", outputSeen)

            // 空输出仍然是最后一条命令的答案，不得回退到上一条。
            writeText(
                windowId,
                "printf '\\033]133;A\\007\$ \\033]133;B\\007true\\r\\n" +
                    "\\033]133;C\\007\\033]133;A\\007\$ \\033]133;B\\007'\n",
            )
            var lastEmpty = "<none>"
            val emptySeen =
                UxTestUtils.pollUntilTrue(timeoutMs = SCREEN_TIMEOUT_MS, intervalMs = 200) {
                    val response = getText(windowId, "last_cmd_output")
                    lastEmpty = response["data"]?.jsonPrimitive?.content ?: "<none>"
                    response["ok"]?.jsonPrimitive?.content == "true" && lastEmpty == ""
                }
            assertNotNull("空输出不得回退到上一条命令的输出，实际: $lastEmpty", emptySeen)
        } finally {
            runBlocking {
                sessionId?.let { viewModel.closeSessionAwait(it) }
                disableKittyAndWait(viewModel)
            }
        }
    }

    private fun colorsOf(windowId: Long): String =
        request("""{"cmd":"get-colors","payload":{"match":"id:$windowId"}}""")["data"]
            ?.jsonPrimitive
            ?.content
            .orEmpty()

    private fun configuredColors(): String = request("""{"cmd":"get-colors","payload":{"configured":true}}""")["data"]
        ?.jsonPrimitive
        ?.content
        .orEmpty()

    private fun writeText(windowId: Long, command: String) {
        sendWithoutResponse(
            """{"cmd":"send-text","no_response":true,"kitty_window_id":$windowId,""" +
                """"payload":{"match":"id:$windowId","data":"base64:${base64(
                    command,
                )}","bracketed_paste":"disable"}}""",
        )
    }

    private fun getText(windowId: Long, extent: String): JsonObject =
        request("""{"cmd":"get-text","payload":{"match":"id:$windowId","extent":"$extent"}}""")

    private fun textOf(windowId: Long, extent: String): String =
        getText(windowId, extent)["data"]?.jsonPrimitive?.content.orEmpty()

    /**
     * 监听端归进程级运行期所有：Activity 重建后 socket 仍是同一条、仍能服务请求。
     *
     * 判别力：若监听端归 ViewModel，旧实例被清掉后新实例要么重新绑定（同名冲突或换实例），
     * 要么 socket 已死；这里断言运行期是同一个单例、socket 名不变且真实请求仍有响应。
     */
    @Test
    fun theListenerOutlivesActivityRecreation() {
        composeTestRule.waitForSession()
        val before = currentViewModel()
        val listenOn =
            runBlocking {
                before.setKittyRemoteControl(true)
                assertTrue(
                    "kitty Remote Control 开关必须在期限内生效",
                    UxTestUtils.pollUntilTrue(timeoutMs = SETTINGS_TIMEOUT_MS, intervalMs = 100) {
                        before.runtime.kittyListenOn.isNotEmpty()
                    } != null,
                )
                before.runtime.kittyListenOn
            }
        try {
            composeTestRule.activityRule.scenario.recreate()
            composeTestRule.waitForSession()
            val after = currentViewModel()
            assertSame("监听端的持有者必须是进程级单例运行期", before.runtime, after.runtime)
            assertEquals("重建不得换 socket 名", listenOn, after.runtime.kittyListenOn)
            val response = request("""{"cmd":"ls"}""")
            assertTrue("重建后监听端仍必须服务请求：$response", response.getValue("ok").jsonPrimitive.boolean)
        } finally {
            runBlocking {
                before.setKittyRemoteControl(false)
                UxTestUtils.pollUntilTrue(timeoutMs = SETTINGS_TIMEOUT_MS, intervalMs = 100) {
                    before.runtime.kittyListenOn.isEmpty()
                }
            }
        }
    }

    /** 当前 Activity 的终端 ViewModel（Activity 重建后取到的是新实例）。 */
    private fun currentViewModel(): terminal.emulator.TerminalViewModel {
        val reference = AtomicReference<terminal.emulator.TerminalViewModel>()
        composeTestRule.activityRule.scenario.onActivity { activity -> reference.set(activity.terminalViewModel) }
        return reference.get()
    }

    /** 关闭开关并等到监听端真正停止（设置写入是异步的，只看 runtime 会提前返回）。 */
    private suspend fun disableKittyAndWait(viewModel: terminal.emulator.TerminalViewModel) {
        viewModel.setKittyRemoteControl(false)
        assertTrue(
            "开关必须关闭且监听端停止",
            UxTestUtils.pollUntilTrue(timeoutMs = SETTINGS_TIMEOUT_MS, intervalMs = 100) {
                !viewModel.settings.value.kittyRemoteControl && viewModel.runtime.kittyListenOn.isEmpty()
            } != null,
        )
    }

    private fun base64(text: String): String = Base64.getEncoder().encodeToString(text.toByteArray(Charsets.UTF_8))

    /** 官方 no_response 语义：写完即断，不读响应。 */
    private fun sendWithoutResponse(frame: String) {
        LocalSocket().use { client ->
            client.connect(LocalSocketAddress(socketName(), LocalSocketAddress.Namespace.ABSTRACT))
            client.outputStream.write(KittyProtocol.encodeFrame(frame))
            client.outputStream.flush()
        }
    }

    private fun request(frame: String): JsonObject {
        LocalSocket().use { client ->
            client.connect(LocalSocketAddress(socketName(), LocalSocketAddress.Namespace.ABSTRACT))
            client.soTimeout = TIMEOUT_MS
            client.outputStream.write(KittyProtocol.encodeFrame(frame))
            client.outputStream.flush()
            val decoder = KittyProtocol.Decoder()
            val buffer = ByteArray(READ_BUFFER_SIZE)
            while (true) {
                val read = client.inputStream.read(buffer)
                check(read >= 0) { "连接在响应前结束" }
                for (response in decoder.accept(buffer.copyOf(read))) {
                    return Json.parseToJsonElement(response.decodeToString()).jsonObject
                }
            }
        }
    }

    private fun awaitScreenText(windowId: Long, marker: String) {
        val found =
            UxTestUtils.pollUntilTrue(timeoutMs = SCREEN_TIMEOUT_MS, intervalMs = 200) {
                val screen =
                    request("""{"cmd":"get-text","payload":{"match":"id:$windowId","extent":"screen"}}""")["data"]
                        ?.jsonPrimitive
                        ?.content
                        .orEmpty()
                screen.contains(marker)
            }
        assertTrue("屏幕上必须出现 $marker", found != null)
    }

    private fun socketName(): String = "kitty-${Process.myPid()}"

    private companion object {
        const val TIMEOUT_MS = 5_000
        const val READ_BUFFER_SIZE = 64 * 1024
        const val SETTINGS_TIMEOUT_MS = 10_000L
        const val SCREEN_TIMEOUT_MS = 10_000L
        const val EXIT_TIMEOUT_MS = 10_000L
    }
}
