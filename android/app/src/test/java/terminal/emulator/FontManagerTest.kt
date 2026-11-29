package terminal.emulator

import android.content.Context
import io.mockk.coEvery
import io.mockk.every
import io.mockk.mockk
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import terminal.emulator.runtime.TerminalRuntime
import terminal.emulator.settings.SettingsRepository
import terminal.emulator.util.TerminalDispatchers
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger

class FontManagerTest {
    @Test
    fun `font family and size commits are serialized`() = runBlocking {
        val familyApplyStarted = CountDownLatch(1)
        val releaseFamilyApply = CountDownLatch(1)
        val sizePersisted = CountDownLatch(1)
        val applyCalls = AtomicInteger()
        val settingsRepository = mockk<SettingsRepository>()
        coEvery { settingsRepository.setFontFamily("A") } returns Unit
        coEvery { settingsRepository.setFontSize(20f) } coAnswers { sizePersisted.countDown() }
        val runtime = mockk<TerminalRuntime>()
        every { runtime.bridge() } returns null
        coEvery { runtime.applyFontSettings() } coAnswers {
            if (applyCalls.incrementAndGet() == 1) {
                familyApplyStarted.countDown()
                releaseFamilyApply.await(5, TimeUnit.SECONDS)
            }
            true
        }
        val scope = CoroutineScope(SupervisorJob() + TerminalDispatchers.inputOutput)
        val manager = FontManager(
            runtime = runtime,
            settingsRepository = settingsRepository,
            context = mockk<Context>(relaxed = true),
            scope = scope,
            messages = TransientMessageChannel(),
        )
        try {
            manager.setFontFamily("A")
            assertTrue("家族应用未开始", familyApplyStarted.await(5, TimeUnit.SECONDS))
            manager.setFontSize(20f)
            val sizePassedFamily = sizePersisted.await(200, TimeUnit.MILLISECONDS)
            releaseFamilyApply.countDown()
            assertFalse("字号提交越过了仍在执行的家族应用", sizePassedFamily)
            assertTrue("家族应用完成后字号未提交", sizePersisted.await(5, TimeUnit.SECONDS))
        } finally {
            releaseFamilyApply.countDown()
            scope.cancel()
        }
    }
}
