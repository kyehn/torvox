package terminal.emulator.runtime

import android.annotation.SuppressLint
import android.content.ClipboardManager
import android.content.Context
import androidx.test.core.app.ApplicationProvider
import io.mockk.mockk
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import terminal.emulator.TransientMessageChannel
import terminal.emulator.bridge.Bridge
import terminal.emulator.settings.SettingsRepository
import terminal.emulator.settings.TermuxPropertiesRepository

/**
 * 退出帧仍派发非退出事件；读请求只应答一次。
 *
 * 判别力在 `clipboardResult` 的调用次数与剪贴板内容：提前返回会丢写入，
 * 若退出帧后仍无条件派发读请求则会重复应答。
 */
@RunWith(RobolectricTestRunner::class)
class ExitFrameEventDispatchTest {
    @SuppressLint("DeprecatedCall")
    @Test
    fun `exit frame writes clipboard and replies to reads exactly once`() {
        val replies = mutableListOf<Long>()
        val context = ApplicationProvider.getApplicationContext<Context>()
        val runtime =
            TerminalRuntime(
                context = context,
                settingsRepository = mockk<SettingsRepository>(relaxed = true),
                termuxProperties = mockk<TermuxPropertiesRepository>(relaxed = true),
                transientMessages = TransientMessageChannel(),
            )
        val poll =
            Bridge.PollResult(
                clipboard = "hello",
                hasClipboard = true,
                exit = true,
                exitCode = 0,
                sessionId = 7L,
                clipboardReads = listOf(Bridge.ClipboardRequest(7L, 9L)),
            )

        val dispatcher = runtime.EventDispatcher { requests -> replies += requests.map { it.requestId } }
        dispatcher.handle(poll, handleClipboardReads = false)
        val clipboard = context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
        assertEquals("hello", clipboard.primaryClip?.getItemAt(0)?.text?.toString())
        assertTrue("读请求已在退出清理前应答，不得重复", replies.isEmpty())

        dispatcher.handle(poll, handleClipboardReads = true)
        assertEquals(listOf(9L), replies)
    }
}
