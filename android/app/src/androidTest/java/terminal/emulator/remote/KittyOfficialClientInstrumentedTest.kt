package terminal.emulator.remote

import android.os.Build
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.test.platform.app.InstrumentationRegistry
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.long
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import terminal.emulator.MainActivity
import terminal.emulator.UxTestUtils
import terminal.emulator.waitForSession
import java.io.File
import java.net.HttpURLConnection
import java.net.URL
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference

/**
 * 用官方 release 的 `kitten` 客户端验证 kitty Remote Control。
 *
 * 设备内 Termux 的 `kitten` 以 Go 的 `GOOS=android` 构建，客户端自身拒绝 `unix:@name`；
 * 官方 release 的 `kitten-linux-*` 是静态 Linux 二进制，可直接在设备内运行。测试从
 * `releases/latest` 取当前最新版，经真实 abstract socket 驱动 `ls`、`send-text`、
 * `send-key` 与 `get-text`，不依赖宿主机或 nix store；取不到客户端即失败，不跳过。
 */
class KittyOfficialClientInstrumentedTest {
    @get:Rule
    val composeTestRule = createAndroidComposeRule<MainActivity>()

    @Test
    fun officialKittenClientDrivesTheActiveSession() {
        composeTestRule.waitForSession()
        val terminalViewModel = AtomicReference<terminal.emulator.TerminalViewModel>()
        composeTestRule.activityRule.scenario.onActivity { activity ->
            terminalViewModel.set(activity.terminalViewModel)
        }
        val viewModel = terminalViewModel.get()
        val kitten = downloadOfficialKitten()
        var sessionId: Long? = null
        try {
            val created =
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
            sessionId = created
            val windowId =
                viewModel.runtime.kittyWindows().firstOrNull { it.sessionId == created }?.windowId
                    ?: error("新会话没有 kitty 窗口 id")
            val listenOn = viewModel.runtime.kittyListenOn

            // ls：官方客户端把协议里的 data 字符串解析后打印窗口树，新窗口必须在树里。
            val windowIds =
                Json
                    .parseToJsonElement(runKitten(kitten, listenOn, "ls"))
                    .jsonArray
                    .single()
                    .jsonObject
                    .getValue("tabs")
                    .jsonArray
                    .flatMap { it.jsonObject.getValue("windows").jsonArray }
                    .map { it.jsonObject.getValue("id").jsonPrimitive.long }
            assertTrue("ls 的窗口树必须包含新会话窗口 $windowId：$windowIds", windowId in windowIds)

            val marker = "KITTEN_${System.nanoTime()}"
            runKitten(kitten, listenOn, "send-text", "--match", "id:$windowId", "echo $marker")
            runKitten(kitten, listenOn, "send-key", "--match", "id:$windowId", "enter")
            val seen =
                UxTestUtils.pollUntilTrue(timeoutMs = SCREEN_TIMEOUT_MS, intervalMs = 300) {
                    runKitten(kitten, listenOn, "get-text", "--match", "id:$windowId", "--extent", "screen")
                        .contains(marker)
                }
            assertTrue("get-text 必须读回 send-text 写入的 $marker", seen != null)
        } finally {
            runBlocking {
                sessionId?.let { viewModel.closeSessionAwait(it) }
                viewModel.setKittyRemoteControl(false)
                UxTestUtils.pollUntilTrue(timeoutMs = SETTINGS_TIMEOUT_MS, intervalMs = 100) {
                    !viewModel.settings.value.kittyRemoteControl && viewModel.runtime.kittyListenOn.isEmpty()
                }
            }
        }
    }

    /**
     * 其余已支持命令经官方客户端走一遍：get-colors、launch（含 wait 退出码与
     * keep_focus）、focus-window、scroll-window、close-window。
     *
     * 这些命令此前只有分发层单测（假宿主），官方客户端实际发送的字段组合
     * （如 launch 的一组默认字段）从未验证过。
     */
    @Test
    fun officialKittenClientDrivesColorsLaunchFocusAndScroll() {
        composeTestRule.waitForSession()
        val terminalViewModel = AtomicReference<terminal.emulator.TerminalViewModel>()
        composeTestRule.activityRule.scenario.onActivity { activity ->
            terminalViewModel.set(activity.terminalViewModel)
        }
        val viewModel = terminalViewModel.get()
        val kitten = downloadOfficialKitten()
        var first: Long? = null
        try {
            val listenOn =
                runBlocking {
                    viewModel.setKittyRemoteControl(true)
                    assertTrue(
                        "kitty Remote Control 开关必须在期限内生效",
                        UxTestUtils.pollUntilTrue(timeoutMs = SETTINGS_TIMEOUT_MS, intervalMs = 100) {
                            viewModel.runtime.kittyListenOn.isNotEmpty()
                        } != null,
                    )
                    val created = viewModel.createSessionAwait(null) ?: error("新建会话失败")
                    first = created
                    viewModel.runtime.kittyListenOn
                }

            // get-colors：官方客户端原样打印 data，必须是 kitty.conf 的 `key #rrggbb` 行。
            val colors = runKitten(kitten, listenOn, "get-colors")
            assertTrue("get-colors 缺少 background：$colors", colors.lineSequence().any { it.startsWith("background #") })
            assertTrue("get-colors 缺少 color0：$colors", colors.lineSequence().any { it.startsWith("color0 #") })

            // launch --wait-for-child-to-exit：响应 data 是退出码而不是窗口 id。
            val exitCode = launchWaitingExitCode(kitten, listenOn, viewModel, listOf("/system/bin/sh", "-c", "exit 7"))
            assertEquals("launch --wait-for-child-to-exit 必须返回子进程退出码", "7", exitCode)
            // 信号致死沿用本应用统一的 128+信号值（与 [Process completed] 提示同源）。
            // kitty 原版打印信号名；本应用不跨桥携带原始 wait status，规范记录了这一差异。
            val killed =
                launchWaitingExitCode(kitten, listenOn, viewModel, listOf("/system/bin/sh", "-c", "kill -TERM \$\$"))
            assertEquals("信号致死必须报 128+SIGTERM", "143", killed)

            // launch --keep-focus：新会话建出但活动会话保持不变；cwd 与 env 必须生效。
            val activeBefore = viewModel.runtime.state.value.activeSessionId
            val cwd =
                androidx.test.platform.app.InstrumentationRegistry
                    .getInstrumentation()
                    .targetContext.filesDir.absolutePath
            val keptWindow =
                runKitten(
                    kitten,
                    listenOn,
                    "launch",
                    "--keep-focus",
                    "--cwd",
                    cwd,
                    "--env",
                    "LAUNCH_ENV=kitty_env",
                    "/system/bin/sh",
                    "-c",
                    "pwd; echo ENV=\$LAUNCH_ENV; sleep 60",
                ).trim().toLong()
            assertTrue("launch --keep-focus 必须返回新窗口 id：$keptWindow", keptWindow > 0)
            assertTrue(
                "launch 的 cwd/env 必须生效（期望 $cwd 与 ENV=kitty_env）",
                UxTestUtils.pollUntilTrue(timeoutMs = SCREEN_TIMEOUT_MS, intervalMs = 200) {
                    val screen = screenText(kitten, listenOn, keptWindow)
                    screen.contains(cwd) && screen.contains("ENV=kitty_env")
                } != null,
            )
            assertTrue(
                "launch --keep-focus 不得抢走焦点（原活动会话 $activeBefore）",
                UxTestUtils.pollUntilTrue(timeoutMs = SETTINGS_TIMEOUT_MS, intervalMs = 100) {
                    viewModel.runtime.state.value.activeSessionId == activeBefore
                } != null,
            )

            // focus-window：切到 first 之后再用窗口 id 把焦点切回 kept。
            val firstWindow = windowIdOf(viewModel, checkNotNull(first))
            runKitten(kitten, listenOn, "focus-window", "--match", "id:$keptWindow")
            assertTrue(
                "focus-window 必须把活动会话切到 id:$keptWindow",
                UxTestUtils.pollUntilTrue(timeoutMs = SETTINGS_TIMEOUT_MS, intervalMs = 100) {
                    viewModel.runtime.kittyWindows().firstOrNull { it.isActive }?.windowId == keptWindow
                } != null,
            )
            // 保留变量必须在建会话之前被拒绝（官方客户端把错误原样打印）。
            val rejected = runKittenExpectingFailure(kitten, listenOn, "launch", "--env", "HOME=/x")
            assertTrue("保留变量的拒绝信息必须指明变量：$rejected", rejected.contains("HOME"))
            runKitten(kitten, listenOn, "focus-window", "--match", "id:$firstWindow")

            // scroll-window：先制造回滚内容，再上滚、回到底部，用 get-text 观察视口。
            runKitten(kitten, listenOn, "send-text", "--match", "id:$firstWindow", "seq 1 300")
            runKitten(kitten, listenOn, "send-key", "--match", "id:$firstWindow", "enter")
            assertTrue(
                "seq 输出必须出现在屏幕上",
                UxTestUtils.pollUntilTrue(timeoutMs = SCREEN_TIMEOUT_MS, intervalMs = 300) {
                    screenText(kitten, listenOn, firstWindow).contains("300")
                } != null,
            )
            runKitten(kitten, listenOn, "scroll-window", "--match", "id:$firstWindow", "10l-")
            assertTrue(
                "上滚 10 行后视口不应再显示末行 300",
                UxTestUtils.pollUntilTrue(timeoutMs = SCREEN_TIMEOUT_MS, intervalMs = 300) {
                    !screenText(kitten, listenOn, firstWindow).contains("300")
                } != null,
            )
            runKitten(kitten, listenOn, "scroll-window", "--match", "id:$firstWindow", "end")
            assertTrue(
                "scroll-window end 必须回到底部",
                UxTestUtils.pollUntilTrue(timeoutMs = SCREEN_TIMEOUT_MS, intervalMs = 300) {
                    screenText(kitten, listenOn, firstWindow).contains("300")
                } != null,
            )

            // close-window：关闭 keep-focus 建出的会话，窗口从 ls 中消失。
            runKitten(kitten, listenOn, "close-window", "--match", "id:$keptWindow")
            assertTrue(
                "close-window 之后会话必须消失",
                UxTestUtils.pollUntilTrue(timeoutMs = SETTINGS_TIMEOUT_MS, intervalMs = 100) {
                    viewModel.runtime.kittyWindows().none { it.windowId == keptWindow }
                } != null,
            )
        } finally {
            runBlocking {
                first?.let { viewModel.closeSessionAwait(it) }
                viewModel.setKittyRemoteControl(false)
                UxTestUtils.pollUntilTrue(timeoutMs = SETTINGS_TIMEOUT_MS, intervalMs = 100) {
                    !viewModel.settings.value.kittyRemoteControl && viewModel.runtime.kittyListenOn.isEmpty()
                }
            }
        }
    }

    /**
     * 跑一次 `launch --wait-for-child-to-exit` 并返回客户端打印的 data（退出码）。
     *
     * 子进程可能在会话创建期间就退出（会话随后被关闭）：新会话按创建前后的会话集合差
     * 识别，不能假定「活动会话就是刚 launch 的那个」。
     */
    private fun launchWaitingExitCode(
        kitten: File,
        listenOn: String,
        viewModel: terminal.emulator.TerminalViewModel,
        command: List<String>,
    ): String {
        val before = viewModel.runtime.kittyWindows().map { it.sessionId }.toSet()
        val output =
            runKitten(kitten, listenOn, "launch", "--wait-for-child-to-exit", *command.toTypedArray()).trim()
        val launched = viewModel.runtime.kittyWindows().map { it.sessionId }.toSet() - before
        runBlocking { launched.forEach { viewModel.closeSessionAwait(it) } }
        assertTrue(
            "关闭 launch 的会话后必须有接替的活动会话",
            UxTestUtils.pollUntilTrue(timeoutMs = SETTINGS_TIMEOUT_MS, intervalMs = 100) {
                viewModel.runtime.state.value.activeSessionId !in launched
            } != null,
        )
        return output
    }

    private fun windowIdOf(viewModel: terminal.emulator.TerminalViewModel, sessionId: Long): Long =
        viewModel.runtime.kittyWindows().firstOrNull { it.sessionId == sessionId }?.windowId
            ?: error("会话 $sessionId 没有 kitty 窗口 id")

    private fun screenText(kitten: File, listenOn: String, windowId: Long): String =
        runKitten(kitten, listenOn, "get-text", "--match", "id:$windowId", "--extent", "screen")

    /** 取官方 `releases/latest` 里与设备 ABI 对应的静态 `kitten`，放进应用私有 cacheDir。 */
    private fun downloadOfficialKitten(): File {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val abi = Build.SUPPORTED_ABIS.first()
        val asset =
            when (abi) {
                "x86_64" -> "kitten-linux-amd64"
                "arm64-v8a" -> "kitten-linux-arm64"
                else -> error("不支持的 ABI：$abi")
            }
        val url = URL("https://github.com/kovidgoyal/kitty/releases/latest/download/$asset")
        val target = File(context.cacheDir, asset)
        val connection = url.openConnection() as HttpURLConnection
        connection.connectTimeout = CONNECT_TIMEOUT_MS
        connection.readTimeout = READ_TIMEOUT_MS
        try {
            val code = connection.responseCode
            assertEquals("下载官方 $asset 失败：HTTP $code（$url）", HttpURLConnection.HTTP_OK, code)
            connection.inputStream.use { input ->
                target.outputStream().use { output -> input.copyTo(output) }
            }
        } finally {
            connection.disconnect()
        }
        assertTrue("官方 $asset 下载为空：$url", target.length() > 0)
        assertTrue("官方 $asset 无法执行：${target.path}", target.setExecutable(true))
        return target
    }

    /** 跑一条官方客户端命令并要求成功（退出码 0）。 */
    private fun runKitten(kitten: File, listenOn: String, vararg args: String): String {
        val (exitCode, output) = runProcess(kitten, listenOn, args)
        assertEquals("kitten ${args.first()} 失败：$output", 0, exitCode)
        return output
    }

    /** 跑一条官方客户端命令并要求失败（服务端 ok=false 时客户端以非零退出）。 */
    private fun runKittenExpectingFailure(kitten: File, listenOn: String, vararg args: String): String {
        val (exitCode, output) = runProcess(kitten, listenOn, args)
        assertNotEquals("kitten ${args.first()} 必须失败：$output", 0, exitCode)
        return output
    }

    /**
     * 有界执行：输出在独立线程读取，主线程只等超时。
     *
     * 直接 `readText()` 会陪一个卡死的客户端无限等下去（曾实测挂满整轮测试）。
     */
    private fun runProcess(kitten: File, listenOn: String, args: Array<out String>): Pair<Int, String> {
        val process =
            ProcessBuilder(listOf(kitten.path, "@", "--to", listenOn) + args)
                .redirectErrorStream(true)
                .start()
        val output = StringBuilder()
        val reader =
            Thread {
                process.inputStream.bufferedReader().forEachLine { line -> output.appendLine(line) }
            }
        reader.isDaemon = true
        reader.start()
        if (!process.waitFor(COMMAND_TIMEOUT_SECONDS, TimeUnit.SECONDS)) {
            process.destroyForcibly()
            error("kitten ${args.first()} 超时")
        }
        reader.join(READER_JOIN_TIMEOUT_MS)
        return process.exitValue() to output.toString()
    }

    private companion object {
        const val SETTINGS_TIMEOUT_MS = 10_000L
        const val SCREEN_TIMEOUT_MS = 10_000L
        const val CONNECT_TIMEOUT_MS = 30_000
        const val READ_TIMEOUT_MS = 120_000
        const val COMMAND_TIMEOUT_SECONDS = 10L
        const val READER_JOIN_TIMEOUT_MS = 5_000L
    }
}
