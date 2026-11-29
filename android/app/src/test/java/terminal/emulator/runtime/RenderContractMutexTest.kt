package terminal.emulator.runtime

import android.content.Context
import androidx.test.core.app.ApplicationProvider
import io.mockk.every
import io.mockk.mockk
import io.mockk.mockkStatic
import io.mockk.unmockkStatic
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertFalse
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import terminal.emulator.TransientMessageChannel
import terminal.emulator.bridge.Bridge
import terminal.emulator.bridge.rasterScaleRange
import terminal.emulator.settings.SettingsRepository
import terminal.emulator.settings.TermuxConfiguration
import terminal.emulator.settings.TermuxPropertiesRepository
import terminal.emulator.util.TerminalDispatchers
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

@RunWith(RobolectricTestRunner::class)
class RenderContractMutexTest {
    @Test
    fun `font application shares the render contract mutex`() = runBlocking {
        mockkStatic("terminal.emulator.bridge.RenderContractKt")
        every { rasterScaleRange } returns (0.5f..8f)
        val settingsRepository = mockk<SettingsRepository>()
        every { settingsRepository.settings } returns flowOf(
            SettingsRepository.SettingsState(
                fontSize = 14f,
                themeName = "",
                dayThemeName = "",
                nightThemeName = "",
            ),
        )
        every { settingsRepository.fontFamily } returns flowOf("")
        val termuxProperties = mockk<TermuxPropertiesRepository>(relaxed = true)
        every { termuxProperties.configuration } returns MutableStateFlow(TermuxConfiguration())
        val runtime = TerminalRuntime(
            context = ApplicationProvider.getApplicationContext<Context>(),
            settingsRepository = settingsRepository,
            termuxProperties = termuxProperties,
            transientMessages = TransientMessageChannel(),
        )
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
