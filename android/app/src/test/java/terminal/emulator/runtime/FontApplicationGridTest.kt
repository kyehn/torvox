package terminal.emulator.runtime

import io.mockk.every
import io.mockk.mockk
import io.mockk.unmockkStatic
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import terminal.emulator.bridge.Bridge

/**
 * 改字号时的网格发布：全局网格是**活动会话**的量。
 *
 * 网格尺寸存在全局状态（`RuntimeState.rows/cols`）里，界面按它排版、按它钳选区。
 * 后台会话在 Surface 尺寸变化时不被触及（见 `switchSession` 的注释），故它的网格
 * 往往与活动会话不同。把后台会话的网格发布成全局网格，用户看到的选区会被按旧
 * 网格钳掉——选区只缩不涨，缩过一次就再也回不来。
 */
@RunWith(RobolectricTestRunner::class)
class FontApplicationGridTest {

    private fun packed(rows: Int, cols: Int): Long = (rows.toLong() shl 32) or cols.toLong()

    @Test
    fun `font application never publishes a background session grid globally`() = runBlocking {
        val runtime = createRuntimeWithStubbedSettings()
        // 活动会话 id 0（注册表的活动 id 初值即 0），后台会话 id 1。
        val active = mockk<Bridge>(relaxed = true)
        every { active.getGridRowsColsPacked() } returns packed(40, 100)
        every { active.cellSize() } returns (0f to 0f)
        val background = mockk<Bridge>(relaxed = true)
        every { background.getGridRowsColsPacked() } returns packed(33, 77)
        every { background.cellSize() } returns (0f to 0f)
        runtime.sessionRegistry.register(
            SessionEntry(sessionId = 0L, bridge = active, renderThreadRef = null, running = true),
        )
        runtime.sessionRegistry.register(
            SessionEntry(sessionId = 1L, bridge = background, renderThreadRef = null, running = true),
        )

        val observed = mutableListOf<Pair<Int, Int>>()
        val collector = launch(Dispatchers.Unconfined) {
            runtime.state.collect { observed += it.rows to it.cols }
        }
        try {
            runtime.applyFontSettings()
        } finally {
            collector.cancel()
            unmockkStatic("terminal.emulator.bridge.RenderContractKt")
        }

        assertFalse(
            "后台会话的网格不得发布成全局网格: $observed",
            observed.any { it == 33 to 77 },
        )
        assertEquals(
            "全局网格必须是活动会话的网格",
            40 to 100,
            runtime.state.value.rows to runtime.state.value.cols,
        )
    }
}
