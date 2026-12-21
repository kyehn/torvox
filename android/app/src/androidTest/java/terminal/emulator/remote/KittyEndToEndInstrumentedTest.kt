package terminal.emulator.remote

import android.net.LocalSocket
import android.net.LocalSocketAddress
import android.os.Process
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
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
