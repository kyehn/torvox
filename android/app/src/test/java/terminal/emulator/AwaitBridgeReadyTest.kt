package terminal.emulator

import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.currentTime
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import terminal.emulator.runtime.RuntimeState

/**
 * 打开设置页前等待 bridge 出现的等待预算。
 *
 * 等待挂在会话状态流上而不是轮询：预算内就绪即返回，迟迟不就绪则按预算超时返回，
 * 不无限等待。
 */
@OptIn(ExperimentalCoroutinesApi::class)
class AwaitBridgeReadyTest {

    @Test
    fun `returns true without waiting when the bridge is already ready`() = runTest {
        val state = MutableStateFlow(RuntimeState())
        assertTrue(awaitBridgeReady(state) { true })
        assertEquals(0L, currentTime)
    }

    @Test
    fun `returns true when the bridge becomes ready while waiting`() = runTest {
        val state = MutableStateFlow(RuntimeState())
        launch { state.value = RuntimeState(activeSessionId = 1L) }
        assertTrue(awaitBridgeReady(state) { true })
    }

    @Test
    fun `gives up once the time budget is exhausted`() = runTest {
        val state = MutableStateFlow(RuntimeState())
        assertFalse(awaitBridgeReady(state) { false })
        assertEquals(2500L, currentTime)
    }
}
