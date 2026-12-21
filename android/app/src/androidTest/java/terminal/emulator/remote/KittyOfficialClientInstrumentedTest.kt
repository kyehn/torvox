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

    private fun runKitten(kitten: File, listenOn: String, vararg args: String): String {
        val process =
            ProcessBuilder(listOf(kitten.path, "@", "--to", listenOn) + args)
                .redirectErrorStream(true)
                .start()
        val output = process.inputStream.bufferedReader().readText()
        if (!process.waitFor(COMMAND_TIMEOUT_SECONDS, TimeUnit.SECONDS)) {
            process.destroyForcibly()
            error("kitten ${args.first()} 超时")
        }
        assertEquals("kitten ${args.first()} 失败：$output", 0, process.exitValue())
        return output
    }

    private companion object {
        const val SETTINGS_TIMEOUT_MS = 10_000L
        const val SCREEN_TIMEOUT_MS = 10_000L
        const val CONNECT_TIMEOUT_MS = 30_000
        const val READ_TIMEOUT_MS = 120_000
        const val COMMAND_TIMEOUT_SECONDS = 10L
    }
}
