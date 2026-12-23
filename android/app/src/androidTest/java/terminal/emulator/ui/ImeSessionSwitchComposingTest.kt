package terminal.emulator.ui

import android.view.inputmethod.EditorInfo
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Before
import org.junit.Test
import terminal.emulator.ComposeTerminalLogcatTest
import terminal.emulator.UxTestUtils
import terminal.emulator.activeSessionId
import terminal.emulator.awaitBridge
import terminal.emulator.awaitShellPrompt
import terminal.emulator.findTerminalSurface
import terminal.emulator.onUiThread
import terminal.emulator.tapToFocus
import terminal.emulator.waitForSession

/**
 * 切换会话必须结束输入法组字。
 *
 * `ime-editor-contract`「切换会话结束组字基线」：组字串属于旧会话，若不结束，
 * 输入法随后的退格会按旧组字长度折算，把退格打进新会话。
 *
 * 判别力：切换后不结束组字时 `getTextBeforeCursor` 仍返回旧组字，断言直接失败；
 * 修复后基线为空。
 */
class ImeSessionSwitchComposingTest : ComposeTerminalLogcatTest() {
    @Before
    fun setUp() {
        composeTestRule.waitForSession()
    }

    @Test
    fun switching_sessions_ends_ime_composing() {
        val bridge = composeTestRule.awaitBridge()
        awaitShellPrompt(bridge)

        val surface = onUiThread { findTerminalSurface(composeTestRule.activity) }
        tapToFocus(surface)
        val connection =
            requireNotNull(onUiThread { surface.onCreateInputConnection(EditorInfo()) }) {
                "onCreateInputConnection 返回 null"
            }

        // 获焦后的抑制窗口内写入被拒：先等一次真的受理。
        val accepted =
            UxTestUtils.pollUntilTrue(timeoutMs = 5_000, intervalMs = 100) {
                onUiThread { connection.setComposingText("compose-probe", 1) } == true
            }
        assertNotNull("输入法写入一直被拒（抑制窗口），本用例无判别力", accepted)
        assertEquals(
            "前置：组字基线必须已建立",
            "compose-probe",
            onUiThread { connection.getTextBeforeCursor(64, 0).toString() },
        )

        val before = composeTestRule.activeSessionId()
        onUiThread { composeTestRule.activity.terminalViewModel.createSession() }
        val switched =
            UxTestUtils.pollUntilTrue(timeoutMs = 20_000, intervalMs = 100) {
                composeTestRule.activeSessionId() != before
            }
        assertNotNull("新会话必须在 20s 内成为活动会话", switched)
        composeTestRule.waitForIdle()

        assertEquals(
            "切换会话后组字基线必须结束，否则退格会按旧组字长度打进新会话",
            "",
            onUiThread { connection.getTextBeforeCursor(64, 0).toString() },
        )
    }
}
