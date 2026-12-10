package terminal.emulator.runtime

import android.graphics.SurfaceTexture
import android.view.Surface
import io.mockk.every
import io.mockk.mockk
import io.mockk.unmockkStatic
import kotlinx.coroutines.test.runTest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.BeforeClass
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import terminal.emulator.bridge.Bridge
import java.io.File

@RunWith(RobolectricTestRunner::class)
class NativeSessionActivationFailureTest {
    private companion object {
        @JvmStatic
        @BeforeClass
        fun loadNativeLibrary() {
            val source = File("../../native/target/release/libnative.so")
            val isolatedCopy = File.createTempFile("native-session-activation-", ".so")
            source.copyTo(isolatedCopy, overwrite = true)
            isolatedCopy.deleteOnExit()
            System.load(isolatedCopy.absolutePath)
        }
    }

    private lateinit var runtime: TerminalRuntime

    @Before
    fun setUp() {
        runtime = createRuntimeWithStubbedSettings()
        forceBackgroundPause()
    }

    @After
    fun tearDown() {
        unmockkStatic("terminal.emulator.bridge.RenderContractKt")
    }

    private fun forceBackgroundPause() {
        val backgroundPause =
            TerminalRuntime::class.java.getDeclaredField("backgroundRenderPause").apply {
                isAccessible = true
            }.get(runtime)
        BackgroundRenderPause::class.java.getDeclaredField("pauseToken").apply {
            isAccessible = true
        }.set(backgroundPause, 0L)
    }

    @Test
    fun `native rejection aborts the switch and removes the dead target`() = runTest {
        val current = sessionEntry(1L, activates = true)
        val target = sessionEntry(2L, activates = false)
        runtime.sessionRegistry.register(current)
        runtime.sessionRegistry.register(target)
        runtime.sessionRegistry.setActive(current.sessionId)

        val switched = runtime.switchSession(target.sessionId, surface(), 1080, 2209)

        assertFalse(switched)
        assertFalse(runtime.sessionRegistry.contains(target.sessionId))
        assertEquals(current.sessionId, runtime.sessionRegistry.activeSessionId)
        assertEquals(listOf(current.sessionId), runtime.state.value.sessionIds)
    }

    @Test
    fun `consecutive dead replacements are removed until a live session activates`() {
        val live = sessionEntry(1L, activates = true)
        val firstDead = sessionEntry(2L, activates = false)
        val secondDead = sessionEntry(3L, activates = false)
        runtime.sessionRegistry.register(live)
        runtime.sessionRegistry.register(firstDead)
        runtime.sessionRegistry.register(secondDead)
        runtime.sessionRegistry.setActive(secondDead.sessionId)

        runtime.closeDeadSession(secondDead, "test")

        assertEquals(listOf(live.sessionId), runtime.sessionRegistry.ids())
        assertEquals(live.sessionId, runtime.sessionRegistry.activeSessionId)
        assertEquals(listOf(live.sessionId), runtime.state.value.sessionIds)
    }

    @Test
    fun `rejecting the last replacement leaves an empty active state`() {
        val deadReplacement = sessionEntry(1L, activates = false)
        val closing = sessionEntry(2L, activates = true)
        runtime.sessionRegistry.register(deadReplacement)
        runtime.sessionRegistry.register(closing)
        runtime.sessionRegistry.setActive(closing.sessionId)

        runtime.closeDeadSession(closing, "test")

        assertTrue(runtime.sessionRegistry.isEmpty())
        assertEquals(0L, runtime.sessionRegistry.activeSessionId)
        assertEquals(0L, runtime.state.value.activeSessionId)
        assertTrue(runtime.state.value.sessionIds.isEmpty())
    }

    private fun sessionEntry(sessionId: Long, activates: Boolean): SessionEntry {
        val bridge = mockk<Bridge>(relaxed = true)
        every { bridge.activateNativeSession(any()) } returns activates
        every { bridge.render() } returns 0
        every { bridge.cellSize() } returns Pair(10f, 20f)
        every { bridge.getGridRowsColsPacked() } returns 0L
        return SessionEntry(sessionId, bridge, renderThreadRef = null, running = false)
    }

    private fun surface(): Surface = Surface(SurfaceTexture(0))
}
