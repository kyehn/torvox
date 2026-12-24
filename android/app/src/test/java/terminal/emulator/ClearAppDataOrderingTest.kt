package terminal.emulator

import android.content.Context
import androidx.datastore.core.DataStore
import androidx.datastore.core.handlers.ReplaceFileCorruptionHandler
import androidx.datastore.preferences.core.PreferenceDataStoreFactory
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.emptyPreferences
import androidx.test.core.app.ApplicationProvider
import io.mockk.coEvery
import io.mockk.every
import io.mockk.mockk
import io.mockk.mockkObject
import io.mockk.unmockkObject
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import terminal.emulator.runtime.TerminalRuntime
import terminal.emulator.runtime.ThemeRepository
import terminal.emulator.settings.SettingsDataStoreProvider
import terminal.emulator.settings.SettingsRepository
import terminal.emulator.settings.SettingsWriteQueue
import java.io.File
import java.util.concurrent.atomic.AtomicInteger

/**
 * 清除应用数据与设置写入的先后。
 *
 * 清除 MUST 与其它设置变更串行：清除前提交的写入若落在清除之后，DataStore 的内存态
 * 会把清除前的值重新写回新文件——「已清除」的提示遂成假话，用户刚清掉的设置又回来了。
 */
@RunWith(RobolectricTestRunner::class)
class ClearAppDataOrderingTest {
    private lateinit var prefsDir: File
    private lateinit var repository: SettingsRepository
    private lateinit var queue: SettingsWriteQueue

    @Before
    fun setUp() {
        mockkObject(ThemeRepository)
        every { ThemeRepository.defaultDarkName() } returns TEST_DARK_THEME
        every { ThemeRepository.defaultLightName() } returns TEST_LIGHT_THEME
        val context = ApplicationProvider.getApplicationContext<Context>()
        // 放在 filesDir：清除应用数据会删掉 cacheDir 的内容，测试的存储不能在那里。
        prefsDir = File(context.filesDir, "clear_order_test_${System.nanoTime()}")
        prefsDir.mkdirs()
        val dataStore: DataStore<Preferences> =
            PreferenceDataStoreFactory.create(
                corruptionHandler = ReplaceFileCorruptionHandler { emptyPreferences() },
            ) {
                File(prefsDir, "settings.preferences_pb")
            }
        val provider = mockk<SettingsDataStoreProvider>()
        every { provider.dataStore } returns dataStore
        every { provider.screenWidthDp } returns 360f
        // 仓库与 ViewModel 共用同一个队列：生产里两者拿的是同一个单例，
        // 测试里各给一个就等于凭空造出一条与生产不同的写入路径。
        queue = SettingsWriteQueue()
        repository = SettingsRepository(provider, queue)
    }

    @After
    fun tearDown() {
        unmockkObject(ThemeRepository)
        prefsDir.deleteRecursively()
    }

    @Test
    fun `a write submitted before the clear must not land after it`() = runBlocking {
        val messages = TransientMessageChannel()
        val viewModel =
            createViewModelWithSettings(
                context = ApplicationProvider.getApplicationContext(),
                settingsRepository = repository,
                settingsWriteQueue = queue,
                transientMessages = messages,
            )

        val clearReported = CompletableDeferred<String>()
        val collector = collectClearReported(this, messages, clearReported)
        try {
            // 占住队列消费者，让待写的设置变更停在队列里；清除此刻发起。
            val gate = CompletableDeferred<Unit>()
            queue.submit { gate.await() }
            queue.submit { repository.setThemeName(STALE_THEME) }
            viewModel.clearAppData()
            gate.complete(Unit)

            // 队列排空：哨兵任务完成即表示其前的任务都已完成。
            val drained = CompletableDeferred<Unit>()
            queue.submit { drained.complete(Unit) }
            withTimeout(10_000) { drained.await() }
            withTimeout(10_000) { clearReported.await() }
            collector.cancel()

            assertEquals(
                "清除前的写入不得在清除之后落盘",
                TEST_DARK_THEME,
                repository.settings.first().themeName,
            )
        } finally {
            collector.cancel()
            viewModel.clearForTest()
        }
    }

    @Test
    fun `a url edited after the clear was requested still lands`() = runBlocking {
        // 清除动作之后的引导 URL 编辑 MUST 落盘：清除边界由用户的操作顺序决定，
        // 不是由清除任务的执行时刻决定。边界划晚一步，用户在清除之后编辑的
        // URL 就会随清除一起消失，重启后 URL 变空而用户毫无察觉。
        val messages = TransientMessageChannel()
        val viewModel =
            createViewModelWithSettings(
                context = ApplicationProvider.getApplicationContext(),
                settingsRepository = repository,
                settingsWriteQueue = queue,
                transientMessages = messages,
            )

        val clearReported = CompletableDeferred<String>()
        val collector = collectClearReported(this, messages, clearReported)
        try {
            // 占住队列消费者，让清除停在队列里（清除尚未执行）。
            val gate = CompletableDeferred<Unit>()
            queue.submit { gate.await() }
            viewModel.clearAppData()
            // 清除已发起、尚未执行时用户又编辑了 URL。
            repository.recordBootstrapUrlEdit(EDITED_URL)
            gate.complete(Unit)

            withTimeout(10_000) { clearReported.await() }
            collector.cancel()

            assertEquals(
                "清除动作之后的 URL 编辑必须落盘",
                EDITED_URL,
                withTimeout(10_000) { repository.bootstrapUrl.first { it == EDITED_URL } },
            )
        } finally {
            collector.cancel()
            viewModel.clearForTest()
        }
    }

    @Test
    fun `clearing app data reapplies default settings to native sessions`() = runBlocking {
        val messages = TransientMessageChannel()
        val runtime = mockk<TerminalRuntime>(relaxed = true)
        val reapplied = AtomicInteger()
        coEvery { runtime.applySettings() } coAnswers { reapplied.incrementAndGet() }
        val viewModel =
            createViewModelWithSettings(
                context = ApplicationProvider.getApplicationContext(),
                settingsRepository = repository,
                settingsWriteQueue = queue,
                transientMessages = messages,
                runtime = runtime,
            )
        val clearReported = CompletableDeferred<String>()
        val collector = collectClearReported(this, messages, clearReported)
        try {
            viewModel.clearAppData()
            withTimeout(10_000) { clearReported.await() }
            collector.cancel()
            assertTrue("清除设置后未重新下发原生设置", reapplied.get() >= 1)
        } finally {
            collector.cancel()
            viewModel.clearForTest()
        }
    }

    /**
     * 订阅清除提示。
     *
     * 订阅 MUST 同步完成（[CoroutineStart.UNDISPATCHED]）：默认的 [CoroutineStart.DEFAULT]
     * 只把协程排进 `runBlocking` 的事件循环，订阅者要到主线程挂起时才开始订阅。清除任务
     * 在另一个线程上跑，主线程一旦被调度器抢占，清除提示就会在订阅者上线前发出——
     * `TransientMessageChannel` 的共享流没有回放，没有订阅者的消息直接丢弃，用例遂在
     * 等提示处超时。该窗口已实测存在（并发会话上把提示发在订阅者上线前，消息即丢失）。
     */
    private fun collectClearReported(
        scope: CoroutineScope,
        messages: TransientMessageChannel,
        clearReported: CompletableDeferred<String>,
    ): Job = scope.launch(start = CoroutineStart.UNDISPATCHED) { messages.flow.collect { clearReported.complete(it) } }

    private companion object {
        const val TEST_DARK_THEME = "test-default-dark"
        const val TEST_LIGHT_THEME = "test-default-light"
        const val STALE_THEME = "stale-theme"
        const val EDITED_URL = "https://example.invalid/edited-after-clear.zip"
    }
}
