package terminal.emulator

import io.mockk.every
import io.mockk.verify
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Test

/**
 * 键盘输入与粘贴贴底语义：
 * - 用户输入出口触发 [TerminalViewModel.onUserInputForScrollSnap] 并唤醒贴底；
 * - 滚轮/鼠标等原始 PTY 写入（[TerminalViewModel.writeToPty]）不得贴底，否则浏览手势会被打断。
 */
class InputScrollSnapTest {
    @Test
    fun `raw pty write does not snap scroll`() {
        val runtime = createTestRuntime(sessionIds = listOf(7L))
        val viewModel = createTestViewModel(runtime)

        viewModel.writeToPty(7L, byteArrayOf('a'.code.toByte()))

        verify(exactly = 0) { runtime.snapScrollToBottom() }
        assertEquals(0L, viewModel.state.value.scrollEpoch)
    }

    @Test
    fun `user input snap clears scroll lock bumps epoch and asks runtime to snap`() {
        val runtime = createTestRuntime(sessionIds = listOf(7L))
        val viewModel = createTestViewModel(runtime)
        viewModel.toggleScrollMode()
        assertEquals(true, viewModel.state.value.scrollActive)

        viewModel.onUserInputForScrollSnap()

        verify(exactly = 1) { runtime.snapScrollToBottom() }
        assertFalse(viewModel.state.value.scrollActive)
        assertEquals(1L, viewModel.state.value.scrollEpoch)
    }

    @Test
    fun `paste path snaps before writing`() {
        val runtime = createTestRuntime(sessionIds = listOf(7L))
        val viewModel = createTestViewModel(runtime)
        val writes = mutableListOf<Pair<Long, ByteArray>>()
        viewModel.pasteSink = { sessionId, data -> writes += sessionId to data }

        viewModel.writeToPtyQueued(7L, byteArrayOf('x'.code.toByte()))

        verify(exactly = 1) { runtime.snapScrollToBottom() }
        assertEquals(1, writes.size)
        assertEquals(1L, viewModel.state.value.scrollEpoch)
    }
}
