package terminal.emulator.runtime

import io.mockk.every
import io.mockk.mockk
import io.mockk.unmockkStatic
import kotlinx.coroutines.async
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertFalse
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import terminal.emulator.bridge.Bridge
import terminal.emulator.util.TerminalDispatchers
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

@RunWith(RobolectricTestRunner::class)
class RenderContractMutexTest {
    @Test
    fun `font application shares the render contract mutex`() = runBlocking {
        val runtime = createRuntimeWithStubbedSettings()
        val fontFamilyCalled = CountDownLatch(1)
        val bridge = mockk<Bridge>(relaxed = true)
        every { bridge.setFontFamily(any()) } answers {
            fontFamilyCalled.countDown()
            true
        }
        every { bridge.cellSize() } returns (0f to 0f)
        runtime.sessionRegistry.register(
            SessionEntry(
                sessionId = 0L,
                bridge = bridge,
                renderThreadRef = null,
                running = true,
            ),
        )
        val mutexField = TerminalRuntime::class.java.getDeclaredField("renderContractMutex")
        mutexField.isAccessible = true
        val mutex = mutexField.get(runtime) as Mutex
        mutex.lock()
        try {
            val application = async(TerminalDispatchers.inputOutput) { runtime.applyFontSettings() }
            val passedContractLock = fontFamilyCalled.await(200, TimeUnit.MILLISECONDS)
            mutex.unlock()
            assertFalse("字体应用绕过了渲染契约锁", passedContractLock)
            withTimeout(5_000) { application.await() }
        } finally {
            if (mutex.isLocked) mutex.unlock()
            unmockkStatic("terminal.emulator.bridge.RenderContractKt")
        }
        Unit
    }
}
