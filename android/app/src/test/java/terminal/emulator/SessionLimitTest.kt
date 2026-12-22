package terminal.emulator

import android.view.Surface
import io.mockk.coVerify
import io.mockk.every
import io.mockk.mockk
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertNull
import org.junit.Test

/** 会话总数上限：超出后新建被明确拒绝，已有会话不受影响。 */
class SessionLimitTest {
    @Test
    fun `creating beyond the session cap is rejected before touching the runtime`() = runBlocking {
        val runtime = createTestRuntime((1L..TerminalViewModel.MAX_SESSIONS).toList())
        val viewModel = createTestViewModel(runtime)
        val surface = mockk<Surface>()
        every { surface.isValid } returns true
        // 尺寸先于 Surface：currentSurface 的 setter 会补建挂起的 Failsafe 会话。
        viewModel.surfaceWidth = 100
        viewModel.surfaceHeight = 100
        viewModel.currentSurface = surface

        assertNull("达到上限后必须拒绝新建", viewModel.createSessionAwait(null))

        coVerify(exactly = 0) {
            runtime.createSession(any(), any(), any(), any(), any(), any(), any())
        }
    }
}
