package terminal.emulator

import io.mockk.every
import io.mockk.mockk
import io.mockk.verify
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import terminal.emulator.bridge.Bridge
import terminal.emulator.runtime.RuntimeState
import terminal.emulator.runtime.TerminalRuntime
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/**
 * 选区文本提取必须离开主线程，且陈旧结果不得覆盖新选区。
 *
 * 提取是一次同步 VT 查询（原生格式化整段选区），大选区可达数百毫秒；它发生在
 * ACTION_UP 的手势收尾上，同步做即卡住主线程。
 */
class SelectionTextAsyncTest {
    private fun stateWithSelection(): MutableStateFlow<TerminalState> = MutableStateFlow(
        TerminalState(
            selection = SelectionState(
                active = true,
                dragging = true,
                start = SelectionAnchor(0, 0),
                end = SelectionAnchor(0, 5),
            ),
        ),
    )

    private fun manager(bridge: Bridge, state: MutableStateFlow<TerminalState>): SelectionManager {
        val runtime = mockk<TerminalRuntime>(relaxed = true)
        every { runtime.bridge() } returns bridge
        return SelectionManager(
            terminalState = state,
            runtime = runtime,
            context = mockk(relaxed = true),
            scope = CoroutineScope(Dispatchers.Unconfined),
        )
    }

    /** 提取进入后卡住，直到测试放行；[entered] 证明它真的开始跑了。 */
    private fun blockingBridge(entered: CountDownLatch, release: CountDownLatch, text: String): Bridge {
        val bridge = mockk<Bridge>()
        every { bridge.selectionText(any(), any(), any(), any()) } answers {
            entered.countDown()
            release.await(5, TimeUnit.SECONDS)
            text
        }
        return bridge
    }

    private fun awaitText(state: MutableStateFlow<TerminalState>, expected: String) {
        val deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(5)
        while (state.value.selection.selectedText != expected) {
            assertTrue("选区文本必须最终写回", System.nanoTime() < deadline)
            Thread.sleep(5)
        }
    }

    @Test
    fun `endSelection does not wait for text extraction`() {
        val entered = CountDownLatch(1)
        val release = CountDownLatch(1)
        val state = stateWithSelection()
        val manager = manager(blockingBridge(entered, release, "hello"), state)

        val startedAt = System.nanoTime()
        manager.endSelection()
        val elapsedMs = TimeUnit.NANOSECONDS.toMillis(System.nanoTime() - startedAt)

        assertTrue("提取被卡住时 endSelection 必须立即返回，实际 ${elapsedMs}ms", elapsedMs < 2_000)
        assertTrue("提取必须已经开始（在后台线程上）", entered.await(5, TimeUnit.SECONDS))
        release.countDown()
        awaitText(state, "hello")
    }

    @Test
    fun `stale extraction never overwrites a newer selection`() {
        val entered = CountDownLatch(1)
        val release = CountDownLatch(1)
        val state = stateWithSelection()
        val manager = manager(blockingBridge(entered, release, "stale"), state)
        manager.endSelection()
        assertTrue(entered.await(5, TimeUnit.SECONDS))

        // 提取完成前选区被替换（新长按）。
        val fresh =
            SelectionState(
                active = true,
                dragging = true,
                start = SelectionAnchor(1, 0),
                end = SelectionAnchor(1, 2),
            )
        state.value = state.value.copy(selection = fresh)
        release.countDown()

        val deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(1)
        while (System.nanoTime() < deadline) {
            assertNotEquals("陈旧文本不得覆盖新选区", "stale", state.value.selection.selectedText)
            Thread.sleep(10)
        }
        assertEquals(fresh, state.value.selection)
    }

    /** 选区绑定所属会话：会话已切走时必须按无选区处理，绝不能用新会话的终端解析旧选区。 */
    @Test
    fun `a selection owned by another session is treated as empty`() {
        val bridge = mockk<Bridge>(relaxed = true)
        val runtime = mockk<TerminalRuntime>(relaxed = true)
        every { runtime.bridge() } returns bridge
        every { runtime.state } returns MutableStateFlow(RuntimeState(activeSessionId = 9L))
        val state = MutableStateFlow(TerminalState(selection = ownedSelection(sessionId = 7L)))
        val manager =
            SelectionManager(
                terminalState = state,
                runtime = runtime,
                context = mockk(relaxed = true),
                scope = CoroutineScope(Dispatchers.Unconfined),
            )

        assertEquals("", manager.freshSelectionText())
        verify(exactly = 0) { bridge.selectionText(any(), any(), any(), any()) }
    }

    /** 同一会话时用该会话自己的桥提取，而不是碰巧活动的那个。 */
    @Test
    fun `a selection is extracted from its own session bridge`() {
        val bridge = mockk<Bridge>(relaxed = true)
        every { bridge.selectionText(any(), any(), any(), any()) } returns "hello"
        val runtime = mockk<TerminalRuntime>(relaxed = true)
        every { runtime.state } returns MutableStateFlow(RuntimeState(activeSessionId = 7L))
        every { runtime.bridgeFor(7L) } returns bridge
        val state = MutableStateFlow(TerminalState(selection = ownedSelection(sessionId = 7L)))
        val manager =
            SelectionManager(
                terminalState = state,
                runtime = runtime,
                context = mockk(relaxed = true),
                scope = CoroutineScope(Dispatchers.Unconfined),
            )

        assertEquals("hello", manager.freshSelectionText())
        verify { runtime.bridgeFor(7L) }
    }

    private fun ownedSelection(sessionId: Long): SelectionState = SelectionState(
        active = true,
        start = SelectionAnchor(0, 0),
        end = SelectionAnchor(0, 5),
        sessionId = sessionId,
    )
}
