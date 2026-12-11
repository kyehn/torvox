package terminal.emulator.runtime

import android.view.Surface
import io.mockk.Runs
import io.mockk.every
import io.mockk.just
import io.mockk.mockk
import io.mockk.mockkConstructor
import io.mockk.unmockkConstructor
import io.mockk.unmockkStatic
import io.mockk.verify
import kotlinx.coroutines.test.runTest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import terminal.emulator.bridge.Bridge

/**
 * 建会话失败不得消费应急请求：应急会话是「引导损坏时仍能开出一个可用终端」的最后手段，
 * 一次失败的建会话把它吃掉，下一次尝试就会退回普通 prefix shell——正是 failsafe 要防的结果。
 */
@RunWith(RobolectricTestRunner::class)
class SessionSpawnFailureTest {

    private val runtime: TerminalRuntime by lazy { createRuntimeWithStubbedSettings() }

    @Before
    fun setUp() {
        mockkConstructor(Bridge::class)
        every { anyConstructed<Bridge>().ping() } returns "native library OK, sessions=0"
        every { anyConstructed<Bridge>().setFontFamily(any()) } returns true
        every { anyConstructed<Bridge>().setFontSizeInPlace(any()) } just Runs
        every { anyConstructed<Bridge>().setRasterScale(any()) } just Runs
        every { anyConstructed<Bridge>().cellSize() } returns (8f to 16f)
        every { anyConstructed<Bridge>().shellPath() } returns "/system/bin/sh"
        every { anyConstructed<Bridge>().close() } just Runs
    }

    @After
    fun tearDown() {
        unmockkConstructor(Bridge::class)
        unmockkStatic("terminal.emulator.bridge.RenderContractKt")
    }

    @Test
    fun `a failed spawn keeps the failsafe request for the next attempt`() = runTest {
        every { anyConstructed<Bridge>().spawnTerminal(any(), any(), any()) } returns 0L
        runtime.requestFailsafeSession()

        assertEquals(-1L, runtime.createSession(surface(), SURFACE_WIDTH, SURFACE_HEIGHT))
        verify { anyConstructed<Bridge>().spawnTerminal(any(), any(), any()) }
        assertTrue("建会话失败不得消费应急请求", runtime.failsafeRequested)
    }

    private fun surface(): Surface = mockk { every { isValid } returns true }

    private companion object {
        const val SURFACE_WIDTH = 1080
        const val SURFACE_HEIGHT = 2209
    }
}
