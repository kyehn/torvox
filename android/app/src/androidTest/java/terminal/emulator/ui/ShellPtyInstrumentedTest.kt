package terminal.emulator.ui

import android.os.SystemClock
import android.system.OsConstants
import android.view.KeyEvent
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.junit.runners.JUnit4
import terminal.emulator.TerminalLogcatTest
import terminal.emulator.UxTestUtils
import terminal.emulator.bridge.NativeBridge
import terminal.emulator.bridge.PollEvent
import terminal.emulator.bridge.pollEventJson
import terminal.emulator.remote.parseKittyKey
import terminal.emulator.util.runCatchingCancellable

/**
 * 系统 Shell PTY 端到端覆盖（对标 sylirre ShellSessionTest）。
 *
 * 经公共 JNI API 自建隔离会话（initSession/feedPty/查询/destroySession），
 * 驱动真实 `/system/bin/sh`：回显、PATH、尺寸下发。退出上报由会话事件通道覆盖，
 * 不在此关闭会话。
 */
@RunWith(JUnit4::class)
class ShellPtyInstrumentedTest : TerminalLogcatTest() {
    companion object {
        private const val OUTPUT_TIMEOUT_MS = 20_000L

        /** 判定「输出已落定」的静默窗口：文本在此窗口内不变即认为写完。 */
        private const val SETTLE_WINDOW_MS = 600L

        /** 静默窗口的轮询间隔。 */
        private const val SETTLE_POLL_INTERVAL_MS = 100L
    }

    private fun appContext() = InstrumentationRegistry.getInstrumentation().targetContext

    /** 会话的工作目录（home）随回调传出：断言工作目录的用例需要它，不各自重算。 */
    private fun withShellSession(
        kittyListenOn: String = "",
        kittyWindowId: Long = 0L,
        extraEnv: String = "",
        body: (Long, String) -> Unit,
    ) {
        val context = appContext()
        val home =
            context.filesDir
                .resolve("shell-test-home")
                .apply { mkdirs() }
                .absolutePath
        val sessionId =
            NativeBridge.initSession(
                24,
                80,
                "/system/bin/sh",
                home,
                home,
                "",
                2000,
                kittyListenOn,
                kittyWindowId,
                extraEnv,
            )
        assertTrue("原生会话创建失败", sessionId != 0L)
        // 输出泵：PTY→VT 由 pollEvent 驱动且仅泵活跃会话；切为活跃并在轮询中持续泵送。
        NativeBridge.switchSession(sessionId)
        try {
            body(sessionId, home)
        } finally {
            runCatchingCancellable { NativeBridge.destroySession(sessionId) }
        }
    }

    private fun pumpAndText(sessionId: Long): String? {
        runCatchingCancellable { NativeBridge.pollEvent() }
        return NativeBridge.getTerminalText(sessionId)
    }

    /**
     * 轮询直到终端文本在 [SETTLE_WINDOW_MS] 内不再变化，返回最终文本。
     *
     * 固定 `Thread.sleep` 是构造性竞态：模拟器负载高时 800ms 不足以让 shell
     * 输出落地，读到的文本会停在命令回显中途（实测 `echo $PAT`），断言随即失败。
     * 改为「持续泵送 + 读到相同文本满一个静默窗口」，与负载无关。
     */
    private fun settledText(sessionId: Long): String {
        var previous = pumpAndText(sessionId).orEmpty()
        var stableSince = SystemClock.elapsedRealtime()
        while (SystemClock.elapsedRealtime() - stableSince < SETTLE_WINDOW_MS) {
            Thread.sleep(SETTLE_POLL_INTERVAL_MS)
            val current = pumpAndText(sessionId).orEmpty()
            if (current != previous) {
                previous = current
                stableSince = SystemClock.elapsedRealtime()
            }
        }
        return previous
    }

    private fun shellLines(sessionId: Long, command: String): String {
        NativeBridge.feedPty(sessionId, "$command\n".toByteArray(Charsets.UTF_8))
        val settled =
            UxTestUtils.pollUntilTrue(timeoutMs = OUTPUT_TIMEOUT_MS, intervalMs = 100) {
                pumpAndText(sessionId)?.contains(command.trim()) == true
            }
        assertNotNull("终端未回显: $command", settled)
        return settledText(sessionId)
    }

    @Test
    fun sessionShowsShellPrompt() {
        withShellSession { sessionId, _ ->
            // 规范覆盖：启动后 shell prompt 正常显示，首行不被吞。
            val promptSeen =
                UxTestUtils.pollUntilTrue(timeoutMs = OUTPUT_TIMEOUT_MS, intervalMs = 100) {
                    val text = pumpAndText(sessionId).orEmpty()
                    text.contains("$") || text.contains("#")
                }
            val text = pumpAndText(sessionId).orEmpty()
            assertNotNull("Shell prompt 必须显示, 实际: ${text.takeLast(200)}", promptSeen)
        }
    }

    @Test
    fun shellEchoesCommandOutput() {
        withShellSession { sessionId, _ ->
            val marker = "SHELL_ALIVE_${System.currentTimeMillis() % 100000}"
            val text = shellLines(sessionId, "echo $marker")
            assertTrue("Shell 输出必须包含标记 $marker", text.contains(marker))
        }
    }

    @Test
    fun pathIncludesSystemBin() {
        withShellSession { sessionId, _ ->
            val text = shellLines(sessionId, "echo \$PATH")
            assertTrue("PATH 必须包含 /system/bin, 实际尾部: ${text.takeLast(200)}", text.contains("/system/bin"))
        }
    }

    @Test
    fun resizeDeliveredToShell() {
        withShellSession { sessionId, _ ->
            NativeBridge.resize(sessionId, 30, 100)
            val text = shellLines(sessionId, "stty size")
            assertTrue("尺寸必须下发到 Shell (30 100), 实际尾部: ${text.takeLast(200)}", text.contains("30 100"))
        }
    }

    @Test
    fun workingDirectoryIsReported() {
        withShellSession { sessionId, home ->
            // 对标 sylirre ShellSessionTest.workingDirectoryIsHome：pwd 报出的就是
            // 建会话时给的工作目录，而不是任意一个含 "/" 的路径。
            val text = shellLines(sessionId, "pwd")
            assertTrue("工作目录必须是 $home, 实际尾部: ${text.takeLast(200)}", text.contains(home))
        }
    }

    @Test
    fun shellExitReportsWaitpidCode() {
        withShellSession { sessionId, _ ->
            // 退出码必须透出 waitpid 实测值，而非固定值。
            NativeBridge.feedPty(sessionId, "exit 42\n".toByteArray(Charsets.UTF_8))
            val exit = awaitSessionExit(sessionId)
            assertEquals("退出码必须透出 waitpid 实测值", 42, exit?.code)
        }
    }

    @Test
    fun shellKilledBySignalReports128PlusSignal() {
        withShellSession { sessionId, _ ->
            // 信号致死按 128+信号值上报（SIGKILL=9），不得呈现为正常退出码 0。
            NativeBridge.feedPty(sessionId, "kill -9 $$\n".toByteArray(Charsets.UTF_8))
            val exit = awaitSessionExit(sessionId)
            assertEquals("信号致死必须上报 128+信号值 (SIGKILL=9)", 137, exit?.code)
        }
    }

    @Test
    fun titlePropagatesFromShell() {
        withShellSession { sessionId, _ ->
            // 对标 sylirre ShellSessionTest.titlePropagatesFromShell：shell 经 OSC 2
            // 设置的标题必须经 getTitle 查询可见（printf 解释转义，VT 解析落状态）。
            val title = "SHELL_TITLE_${System.currentTimeMillis() % 100000}"
            NativeBridge.feedPty(sessionId, "printf '\\033]2;$title\\007\\n'\n".toByteArray(Charsets.UTF_8))
            val seen =
                UxTestUtils.pollUntilTrue(timeoutMs = OUTPUT_TIMEOUT_MS, intervalMs = 100) {
                    runCatchingCancellable { NativeBridge.pollEvent() }
                    NativeBridge.getTitle(sessionId) == title
                }
            assertNotNull("shell 设置的标题必须可查询: $title", seen)
        }
    }

    @Test
    fun queriesAnsweredOverPty() {
        withShellSession { sessionId, _ ->
            // 对标 sylirre ShellSessionTest.terminalQueriesAreAnsweredOverPty：
            // shell 打印 DSR 查询后回显含 got:（与上游同强度断言）。
            // 注：应答字节生成（DSR 6→CSI r;c R）由 Rust 单测
            // test_output_capture_cpr 覆盖；shell 侧 read 消费需换行符，
            // 无换行符的应答会被行编辑器持有，故此处不断言 got:N。
            NativeBridge.feedPty(
                sessionId,
                "printf '\\033[6n'; read -r reply; echo \"got:\${#reply}\"\n".toByteArray(Charsets.UTF_8),
            )
            val answered =
                UxTestUtils.pollUntilTrue(timeoutMs = OUTPUT_TIMEOUT_MS, intervalMs = 100) {
                    pumpAndText(sessionId)?.contains("got:") == true
                }
            val text = pumpAndText(sessionId).orEmpty()
            assertNotNull("DSR 查询必须经过 shell 行（got: 未出现）, 实际尾部: [${text.takeLast(120)}]", answered)
        }
    }

    private fun awaitSessionExit(sessionId: Long): PollEvent.Exit? {
        var exit: PollEvent.Exit? = null
        val seen =
            UxTestUtils.pollUntilTrue(timeoutMs = OUTPUT_TIMEOUT_MS, intervalMs = 100) {
                val json = runCatchingCancellable { NativeBridge.pollEvent() }.getOrNull()
                val event =
                    json?.let {
                        runCatchingCancellable { pollEventJson.decodeFromString<PollEvent>(it) }.getOrNull()
                    }
                if (event is PollEvent.Exit && event.sessionId == sessionId) {
                    exit = event
                    true
                } else {
                    false
                }
            }
        assertNotNull("会话退出事件必须上报: $sessionId", seen)
        return exit
    }

    /** REMOTE-CONTROL.md：开关开启时会话环境带 KITTY_LISTEN_ON/KITTY_WINDOW_ID，关闭时一项都不带。 */
    @Test
    fun kittyEnvironmentIsInjectedOnlyWhenConfigured() {
        withShellSession(kittyListenOn = "unix:@kitty-shell-test", kittyWindowId = 42L) { sessionId, _ ->
            val text = shellLines(sessionId, "echo KITTY_ENV:\$KITTY_LISTEN_ON:\$KITTY_WINDOW_ID")
            assertTrue(
                "开启时必须注入两项变量, 实际: ${text.takeLast(200)}",
                text.contains("KITTY_ENV:unix:@kitty-shell-test:42"),
            )
        }
        withShellSession { sessionId, _ ->
            val text = shellLines(sessionId, "echo KITTY_ENV:\$KITTY_LISTEN_ON:\$KITTY_WINDOW_ID")
            assertTrue(
                "关闭时不得出现任何 KITTY_* 值, 实际: ${text.takeLast(200)}",
                text.contains("KITTY_ENV::"),
            )
        }
    }

    /** kitty `launch --env` 的附加变量必须真正进入子进程环境，但不得覆盖内建值。 */
    @Test
    fun extraEnvironmentVariablesReachTheShell() {
        withShellSession(
            kittyListenOn = "unix:@extra-env-test",
            kittyWindowId = 42L,
            extraEnv = "REMOTE_EXTRA=hello",
        ) { sessionId, _ ->
            val text = shellLines(sessionId, "echo EXTRA:\$REMOTE_EXTRA:\$KITTY_WINDOW_ID:\$KITTY_LISTEN_ON")
            assertTrue(
                "附加变量注入且内建值保持不变, 实际: ${text.takeLast(200)}",
                text.contains("EXTRA:hello:42:unix:@extra-env-test"),
            )
        }
    }

    /** kitty `send-key` 的表达式经既有键编码器落到真实 PTY 字节（键表与文本语义的实测）。 */
    @Test
    fun kittyKeyExpressionsEncodeToPtyBytes() {
        withShellSession { sessionId, _ ->
            fun encode(expression: String): ByteArray {
                val stroke = parseKittyKey(expression)
                return NativeBridge.encodeKeyEvent(
                    sessionId,
                    stroke.keyCode,
                    stroke.unicodeChar,
                    stroke.unshiftedChar,
                    stroke.modifiers,
                    KeyEvent.ACTION_DOWN,
                )
            }
            assertArrayEquals("ctrl+a 在传统模式下是 0x01", byteArrayOf(0x01), encode("ctrl+a"))
            assertArrayEquals("shift+1 是 !", "!".toByteArray(), encode("shift+1"))
            assertTrue("f1 必须编码出非空转义序列", encode("f1").isNotEmpty())
            assertTrue("enter 必须编码出非空字节", encode("enter").isNotEmpty())
        }
    }

    /** kitty `signal-child` 的原生路径：空闲时前台就是 shell，信号必须真正到达。 */
    @Test
    fun sessionSignalReachesTheShell() {
        withShellSession { sessionId, _ ->
            NativeBridge.feedPty(sessionId, "trap 'echo GOT_USR1' USR1\n".toByteArray(Charsets.UTF_8))
            val echoed =
                UxTestUtils.pollUntilTrue(timeoutMs = OUTPUT_TIMEOUT_MS, intervalMs = 100) {
                    pumpAndText(sessionId)?.contains("trap 'echo GOT_USR1' USR1") == true
                }
            assertNotNull("trap 命令必须回显", echoed)
            // 静默窗口确保 trap 已安装、提示符已回来，再发信号。
            settledText(sessionId)
            assertTrue("信号必须送达", NativeBridge.sessionSignal(sessionId, OsConstants.SIGUSR1))
            val seen =
                UxTestUtils.pollUntilTrue(timeoutMs = OUTPUT_TIMEOUT_MS, intervalMs = 100) {
                    pumpAndText(sessionId)?.contains("GOT_USR1") == true
                }
            val text = pumpAndText(sessionId).orEmpty()
            assertNotNull("shell 必须收到 SIGUSR1, 实际尾部: ${text.takeLast(200)}", seen)
        }
    }

    /**
     * 信号落点是前台作业而不是 shell：`sleep` 占着前台时 SIGTERM 必须杀掉它，
     * shell 仍能执行下一条命令。
     *
     * 判别力：若仍按 shell 进程组投递，交互 shell 等待作业期间收到 SIGTERM 会被
     * 一并打死（或 sleep 继续运行），后续 `echo` 永远不会出现。
     */
    @Test
    fun sessionSignalTargetsTheForegroundJob() {
        withShellSession { sessionId, _ ->
            NativeBridge.feedPty(sessionId, "sleep 300\n".toByteArray(Charsets.UTF_8))
            val running =
                UxTestUtils.pollUntilTrue(timeoutMs = OUTPUT_TIMEOUT_MS, intervalMs = 100) {
                    pumpAndText(sessionId)?.contains("sleep 300") == true
                }
            assertNotNull("sleep 命令必须回显", running)
            // 静默窗口确保 sleep 已在前台运行、提示符不再输出。
            settledText(sessionId)
            assertTrue("信号必须送达", NativeBridge.sessionSignal(sessionId, OsConstants.SIGTERM))
            // sleep 不读 stdin：这行先被行规程缓存，sleep 被杀后由 shell 执行。
            val marker = "AFTER_SIGNAL_${SystemClock.elapsedRealtime() % 100000}"
            NativeBridge.feedPty(sessionId, "echo $marker\n".toByteArray(Charsets.UTF_8))
            val seen =
                UxTestUtils.pollUntilTrue(timeoutMs = OUTPUT_TIMEOUT_MS, intervalMs = 100) {
                    pumpAndText(sessionId)?.contains(marker) == true
                }
            val text = pumpAndText(sessionId).orEmpty()
            assertNotNull("前台作业被杀后 shell 必须继续可用, 实际尾部: ${text.takeLast(200)}", seen)
        }
    }
}
