package terminal.emulator

import io.mockk.coEvery
import io.mockk.mockk
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import terminal.emulator.runtime.TerminalRuntime
import terminal.emulator.settings.SettingsRepository
import terminal.emulator.settings.SettingsWriteQueue
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/**
 * 主题变更的落盘顺序必须与用户的操作顺序一致。
 *
 * 每次变更各自启一个 IO 协程时，两个写事务到达 DataStore 的先后不由调用顺序决定：
 * 用户先选 A 再选 B，存下的却可能是 A。本用例把第一次写入挂起，逼出第二次写入的
 * 抢跑——串行化必须由提交顺序决定，而不是由协程的到达顺序决定。
 */
class ThemeManagerTest {
    @Test
    fun `theme changes persist in submission order`() = runBlocking {
        val writes = CopyOnWriteArrayList<String>()
        val firstWriteStarted = CountDownLatch(1)
        val releaseFirstWrite = CountDownLatch(1)
        val secondWriteDone = CountDownLatch(1)
        val settingsRepository = mockk<SettingsRepository>()
        coEvery { settingsRepository.setThemeName(any()) } coAnswers {
            val name = firstArg<String>()
            if (name == FIRST) {
                firstWriteStarted.countDown()
                releaseFirstWrite.await(5, TimeUnit.SECONDS)
            }
            writes += name
            if (name == SECOND) secondWriteDone.countDown()
        }
        val runtime = mockk<TerminalRuntime>(relaxed = true)
        val manager = ThemeManager(settingsRepository, runtime, SettingsWriteQueue())
        try {
            manager.setThemeName(FIRST)
            assertTrue("第一次主题写入未开始", firstWriteStarted.await(5, TimeUnit.SECONDS))
            manager.setThemeName(SECOND)
            // 第二次写入必须等第一次落盘：此刻它还不该落地。
            val secondLandedEarly = secondWriteDone.await(300, TimeUnit.MILLISECONDS)
            releaseFirstWrite.countDown()
            assertFalse("后一次主题变更越过了前一次", secondLandedEarly)
            assertTrue("第二次主题写入未落盘", secondWriteDone.await(5, TimeUnit.SECONDS))
            assertEquals(listOf(FIRST, SECOND), writes.toList())
        } finally {
            releaseFirstWrite.countDown()
        }
    }

    private companion object {
        const val FIRST = "first-theme"
        const val SECOND = "second-theme"
    }
}
