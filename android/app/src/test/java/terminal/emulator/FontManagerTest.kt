package terminal.emulator

import android.content.Context
import io.mockk.coEvery
import io.mockk.every
import io.mockk.mockk
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import terminal.emulator.bridge.Bridge
import terminal.emulator.runtime.TerminalRuntime
import terminal.emulator.settings.SettingsRepository
import terminal.emulator.settings.SettingsWriteQueue
import terminal.emulator.util.TerminalDispatchers
import java.io.File
import java.util.concurrent.CopyOnWriteArrayList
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
            writeQueue = SettingsWriteQueue(),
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

    /**
     * 字号的落盘顺序必须与提交顺序一致：用户先选 20sp 再选 30sp，存下的必须是 30sp。
     *
     * 互斥锁只保证不并发，锁的授予顺序是协程到达锁的顺序而不是提交顺序；队列在
     * 调用点同步入队，故落盘顺序恒等于提交顺序。
     */
    @Test
    fun `font size commits persist in submission order`() = runBlocking {
        val writes = CopyOnWriteArrayList<Float>()
        val firstWriteStarted = CountDownLatch(1)
        val releaseFirstWrite = CountDownLatch(1)
        val secondWriteDone = CountDownLatch(1)
        val settingsRepository = mockk<SettingsRepository>()
        coEvery { settingsRepository.setFontSize(any()) } coAnswers {
            val size = firstArg<Float>()
            if (size == FIRST_SIZE) {
                firstWriteStarted.countDown()
                releaseFirstWrite.await(5, TimeUnit.SECONDS)
            }
            writes += size
            if (size == SECOND_SIZE) secondWriteDone.countDown()
        }
        val runtime = mockk<TerminalRuntime>(relaxed = true)
        every { runtime.bridge() } returns null
        coEvery { runtime.applyFontSettings() } returns true
        val manager = FontManager(
            runtime = runtime,
            settingsRepository = settingsRepository,
            context = mockk<Context>(relaxed = true),
            scope = CoroutineScope(SupervisorJob() + TerminalDispatchers.inputOutput),
            messages = TransientMessageChannel(),
            writeQueue = SettingsWriteQueue(),
        )
        try {
            manager.setFontSize(FIRST_SIZE)
            assertTrue("第一次字号写入未开始", firstWriteStarted.await(5, TimeUnit.SECONDS))
            manager.setFontSize(SECOND_SIZE)
            val secondLandedEarly = secondWriteDone.await(300, TimeUnit.MILLISECONDS)
            releaseFirstWrite.countDown()
            assertFalse("后一次字号提交越过了前一次", secondLandedEarly)
            assertTrue("第二次字号写入未落盘", secondWriteDone.await(5, TimeUnit.SECONDS))
            assertEquals(listOf(FIRST_SIZE, SECOND_SIZE), writes.toList())
        } finally {
            releaseFirstWrite.countDown()
        }
    }

    /**
     * 状态发射触发的重应用必须串行且在锁内读取最新字族：并发重应用时锁外读到的旧值
     * 可能在新值之后到达 bridge，把用户刚选的字族覆盖回去。
     */
    @Test
    fun `stored font reapplication never overwrites a newer family with a stale read`() = runBlocking {
        val firstStarted = CountDownLatch(1)
        val releaseFirst = CountDownLatch(1)
        val secondApplied = CountDownLatch(1)
        val applied = CopyOnWriteArrayList<String>()
        val family = MutableStateFlow("Old")
        val bridge = mockk<Bridge>(relaxed = true)
        coEvery { bridge.setFontFamily(any()) } coAnswers {
            val requested = firstArg<String>()
            // 先记录再放行：断言读的就是这份列表，latch 只表示「调用已发生」，
            // 先 countDown 后 append 会让断言与写入赛跑（实测偶发 [Old]）。
            applied += requested
            if (requested == "Old") {
                firstStarted.countDown()
                releaseFirst.await(5, TimeUnit.SECONDS)
            } else if (requested == "New") {
                secondApplied.countDown()
            }
            true
        }
        val runtime = mockk<TerminalRuntime>(relaxed = true)
        every { runtime.bridge() } returns bridge
        val settingsRepository = mockk<SettingsRepository>(relaxed = true)
        every { settingsRepository.fontFamily } returns family
        val context = mockk<Context>(relaxed = true)
        every { context.filesDir } returns File("/nonexistent-font-test")
        val scope = CoroutineScope(SupervisorJob() + TerminalDispatchers.inputOutput)
        val manager = FontManager(
            runtime = runtime,
            settingsRepository = settingsRepository,
            context = context,
            scope = scope,
            messages = TransientMessageChannel(),
            writeQueue = SettingsWriteQueue(),
        )
        try {
            manager.applyStoredFontSettings()
            assertTrue("首次应用未开始", firstStarted.await(5, TimeUnit.SECONDS))
            family.value = "New"
            manager.applyStoredFontSettings()
            Thread.sleep(200)
            releaseFirst.countDown()
            assertTrue("新字族未应用", secondApplied.await(5, TimeUnit.SECONDS))
            assertEquals(listOf("Old", "New"), applied.toList())
        } finally {
            releaseFirst.countDown()
            scope.cancel()
        }
    }

    /** 同一 bridge 上同字族重复请求只真正应用一次；换 bridge（新会话）才重应用。 */
    @Test
    fun `stored font application is deduplicated per bridge and family`() = runBlocking {
        val applied = CopyOnWriteArrayList<String>()
        val firstBridge = mockk<Bridge>(relaxed = true)
        val secondBridge = mockk<Bridge>(relaxed = true)
        every { firstBridge.setFontFamily(any()) } answers {
            applied += "first:" + firstArg<String>()
            true
        }
        every { secondBridge.setFontFamily(any()) } answers {
            applied += "second:" + firstArg<String>()
            true
        }
        val runtime = mockk<TerminalRuntime>(relaxed = true)
        every { runtime.bridge() } returns firstBridge
        val settingsRepository = mockk<SettingsRepository>(relaxed = true)
        every { settingsRepository.fontFamily } returns MutableStateFlow("Family")
        val context = mockk<Context>(relaxed = true)
        every { context.filesDir } returns File("/nonexistent-font-test")
        val scope = CoroutineScope(SupervisorJob() + TerminalDispatchers.inputOutput)
        val manager = FontManager(
            runtime = runtime,
            settingsRepository = settingsRepository,
            context = context,
            scope = scope,
            messages = TransientMessageChannel(),
            writeQueue = SettingsWriteQueue(),
        )
        try {
            repeat(5) { manager.applyStoredFontSettings() }
            awaitApplied(applied, 1)
            Thread.sleep(200)
            assertEquals(listOf("first:Family"), applied.toList())

            every { runtime.bridge() } returns secondBridge
            manager.applyStoredFontSettings()
            awaitApplied(applied, 2)
            assertEquals(listOf("first:Family", "second:Family"), applied.toList())
        } finally {
            scope.cancel()
        }
    }

    /** 在途期间的多次请求 conflated：只补跑一轮，且跑的是最新字族，中间值不逐个应用。 */
    @Test
    fun `stored font requests conflate to the latest family`() = runBlocking {
        val firstStarted = CountDownLatch(1)
        val releaseFirst = CountDownLatch(1)
        val applied = CopyOnWriteArrayList<String>()
        val family = MutableStateFlow("First")
        val bridge = mockk<Bridge>(relaxed = true)
        every { bridge.setFontFamily(any()) } answers {
            val requested = firstArg<String>()
            applied += requested
            if (requested == "First") {
                firstStarted.countDown()
                releaseFirst.await(5, TimeUnit.SECONDS)
            }
            true
        }
        val runtime = mockk<TerminalRuntime>(relaxed = true)
        every { runtime.bridge() } returns bridge
        val settingsRepository = mockk<SettingsRepository>(relaxed = true)
        every { settingsRepository.fontFamily } returns family
        val context = mockk<Context>(relaxed = true)
        every { context.filesDir } returns File("/nonexistent-font-test")
        val scope = CoroutineScope(SupervisorJob() + TerminalDispatchers.inputOutput)
        val manager = FontManager(
            runtime = runtime,
            settingsRepository = settingsRepository,
            context = context,
            scope = scope,
            messages = TransientMessageChannel(),
            writeQueue = SettingsWriteQueue(),
        )
        try {
            manager.applyStoredFontSettings()
            assertTrue("首次应用未开始", firstStarted.await(5, TimeUnit.SECONDS))
            family.value = "Middle"
            manager.applyStoredFontSettings()
            family.value = "Latest"
            manager.applyStoredFontSettings()
            manager.applyStoredFontSettings()
            releaseFirst.countDown()
            awaitApplied(applied, 2)
            Thread.sleep(200)
            assertEquals(listOf("First", "Latest"), applied.toList())
        } finally {
            releaseFirst.countDown()
            scope.cancel()
        }
    }

    private fun awaitApplied(applied: List<String>, count: Int) {
        val deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(5)
        while (applied.size < count && System.nanoTime() < deadline) Thread.sleep(10)
        assertTrue("字体应用未在 5 秒内达到 $count 次，实际 $applied", applied.size >= count)
    }

    private companion object {
        const val FIRST_SIZE = 20f
        const val SECOND_SIZE = 30f
    }
}
