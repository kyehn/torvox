package terminal.emulator.runtime

import io.mockk.every
import io.mockk.unmockkStatic
import io.mockk.verify
import org.junit.After
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import terminal.emulator.bridge.Bridge

/**
 * 会话接替路径的 Surface 绑定：关闭活动会话时，接替会话必须接上当前 Surface。
 *
 * 回归锚点（真机 logcat 2026-12-31）：旧活动会话关闭时 `releaseGpuSurface()`
 * 已把全局渲染器的 Surface 拆走；接替会话若不重新绑定，渲染循环每帧索要重推
 * 而帧通道无人消费，VT 线程推帧即经 `frame_wake` 唤醒渲染线程再索要——
 * 自我唤醒风暴（实测 10k+ fps，CPU 打满，终端停在旧画面上，直到切后台
 * 重建 Surface 才自愈）。
 */
@RunWith(RobolectricTestRunner::class)
class SessionReplacementSurfaceBindingTest {
    private lateinit var runtime: TerminalRuntime

    @Before
    fun setUp() {
        runtime = createRuntimeWithStubbedSettings()
    }

    @After
    fun tearDown() {
        unmockkStatic("terminal.emulator.bridge.RenderContractKt")
    }

    @Test
    fun `closing the active session binds the pending surface to the replacement`() {
        forceBackgroundPause(runtime)
        val replacement = sessionEntry(1L, activates = true)
        val closing = sessionEntry(2L, activates = true)
        runtime.sessionRegistry.register(replacement)
        runtime.sessionRegistry.register(closing)
        runtime.sessionRegistry.setActive(closing.sessionId)

        val surface = testSurface()
        runtime.attachSurface(surface, 1080, 2209)

        runtime.closeSession(closing.sessionId)

        verify { replacement.bridge.attachSurface(surface, 1080, 2209) }
    }

    @Test
    fun `replacement activation binds nothing when no surface has been attached`() {
        forceBackgroundPause(runtime)
        val replacement = sessionEntry(1L, activates = true)
        val closing = sessionEntry(2L, activates = true)
        runtime.sessionRegistry.register(replacement)
        runtime.sessionRegistry.register(closing)
        runtime.sessionRegistry.setActive(closing.sessionId)

        runtime.closeSession(closing.sessionId)

        verify(exactly = 0) { replacement.bridge.attachSurface(any(), any(), any()) }
    }

    @Test
    fun `replacement activation wakes the first frame`() {
        val replacement = sessionEntry(1L, activates = true)
        val closing = sessionEntry(2L, activates = true)
        every { replacement.bridge.renderWithNewOutput() } returns
            Bridge.RenderResult(0, false, -1, -1, false, false)
        every { replacement.bridge.pollAll() } returns Bridge.PollResult()
        every { replacement.bridge.waitOutput(any(), any()) } answers {
            Thread.sleep(10_000)
            0L
        }
        runtime.sessionRegistry.register(replacement)
        runtime.sessionRegistry.register(closing)
        runtime.sessionRegistry.setActive(closing.sessionId)

        try {
            runtime.closeSession(closing.sessionId)

            verify { replacement.bridge.wakeRender() }
        } finally {
            runtime.closeSession(replacement.sessionId)
        }
    }
}
