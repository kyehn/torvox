package terminal.emulator

import android.content.Context
import android.os.Looper
import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.emptyPreferences
import androidx.test.core.app.ApplicationProvider
import io.mockk.every
import io.mockk.mockk
import io.mockk.mockkObject
import io.mockk.unmockkObject
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import terminal.emulator.runtime.ThemeRepository
import terminal.emulator.settings.SettingsDataStoreProvider
import terminal.emulator.settings.SettingsRepository
import terminal.emulator.settings.SettingsWriteQueue
import java.util.Collections

/**
 * 设置读取不得由主线程发起。
 *
 * DataStore 的首次读取会在**调用方**协程里持有它内部的初始化锁：读本身在 IO 上做完，
 * 锁却要等调用方在自己的调度器上恢复才释放。调用方是主线程时，主线程一旦被占用
 * （启动期、Robolectric 的 `runBlocking`、ANR），这把锁就迟迟不释放——其它线程的设置
 * 读取与整条设置写入队列随之停滞，用户看到的是「设置没保存」。
 *
 * 本用例直接观测「设置流在哪个线程上被收集」：主线程发起的读取一旦发生，
 * 断言即失败。
 */
@RunWith(RobolectricTestRunner::class)
class SettingsReadThreadTest {
    private lateinit var dataStore: ThreadRecordingDataStore
    private lateinit var repository: SettingsRepository
    private lateinit var queue: SettingsWriteQueue

    @Before
    fun setUp() {
        mockkObject(ThemeRepository)
        every { ThemeRepository.defaultDarkName() } returns TEST_DARK_THEME
        every { ThemeRepository.defaultLightName() } returns TEST_LIGHT_THEME
        dataStore = ThreadRecordingDataStore()
        val provider = mockk<SettingsDataStoreProvider>()
        every { provider.dataStore } returns dataStore
        every { provider.screenWidthDp } returns 360f
        queue = SettingsWriteQueue()
        repository = SettingsRepository(provider, queue)
    }

    @After
    fun tearDown() {
        unmockkObject(ThemeRepository)
    }

    @Test
    fun `设置读取不得发生在主线程`() = runBlocking {
        val viewModel =
            createViewModelWithSettings(
                context = ApplicationProvider.getApplicationContext(),
                settingsRepository = repository,
                settingsWriteQueue = queue,
                transientMessages = TransientMessageChannel(),
            )

        // 订阅设置快照：快照流的上游也要真的读一次，读的线程同样是断言对象。
        // 初值的主题名为空，故这条等待会等到上游那一份快照到达。
        try {
            withTimeout(READ_TIMEOUT_MILLIS) {
                viewModel.settings.first { it.themeName.isNotEmpty() }
            }

            val mainThread = Looper.getMainLooper().thread
            val mainThreadReads = dataStore.readThreads.filter { it === mainThread }
            assertTrue(
                "设置读取不得由主线程发起，实际有 ${mainThreadReads.size} 次读发生在主线程",
                mainThreadReads.isEmpty(),
            )
        } finally {
            viewModel.clearForTest()
        }
    }

    /**
     * 记录每次设置流被收集的线程的假 DataStore。
     *
     * 只观测「谁在收」：真实 DataStore 的内部初始化锁不可见，而线程正是那一层事实的
     * 外在表现——读取在哪个线程发起，决定了初始化锁由谁跨挂起持有。
     */
    private class ThreadRecordingDataStore : DataStore<Preferences> {
        val readThreads: MutableList<Thread> = Collections.synchronizedList(mutableListOf())

        override val data: Flow<Preferences> =
            flow {
                readThreads.add(Thread.currentThread())
                emit(emptyPreferences())
            }

        override suspend fun updateData(transform: suspend (Preferences) -> Preferences): Preferences =
            transform(emptyPreferences())
    }

    private companion object {
        const val TEST_DARK_THEME = "test-default-dark"
        const val TEST_LIGHT_THEME = "test-default-light"
        const val READ_TIMEOUT_MILLIS = 10_000L
    }
}
