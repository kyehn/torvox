package terminal.emulator

import android.content.Context
import androidx.lifecycle.ViewModelStore
import io.mockk.coEvery
import io.mockk.every
import io.mockk.mockk
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.flowOf
import terminal.emulator.runtime.RuntimeState
import terminal.emulator.runtime.TerminalRuntime
import terminal.emulator.settings.SettingsRepository
import terminal.emulator.settings.SettingsWriteQueue
import terminal.emulator.settings.TermuxConfiguration
import terminal.emulator.settings.TermuxPropertiesRepository
import java.util.concurrent.CountDownLatch

private const val TEST_ACCENT_COLOR: Int = 0xFF111111.toInt()

/**
 * 构造运行期假件：只有「是否已在运行」与「有哪些会话」对被测行为有影响。
 *
 * 两处用例（外部 Failsafe Intent 处置、桌面通知点击切会话）各自抄了一份，
 * 字段一改就分叉：会话表构造口径不一致时，同一「已有会话」前提在两处
 * 意味着不同的运行期状态，断言便各自为政。
 */
internal fun createTestRuntime(sessionIds: List<Long>): TerminalRuntime {
    val runtime = mockk<TerminalRuntime>(relaxed = true)
    every { runtime.state } returns
        MutableStateFlow(
            RuntimeState(isRunning = sessionIds.isNotEmpty(), sessionIds = sessionIds),
        )
    every { runtime.accentColor } returns MutableStateFlow(TEST_ACCENT_COLOR)
    every { runtime.sessionProgress } returns MutableStateFlow(emptyMap())
    return runtime
}

/**
 * 构造带假设置仓库的 [TerminalViewModel]：字号与主题对被测行为无影响，只需是合法值。
 *
 * 与 [createTestRuntime] 同理——设置字段一改（新增设置项），两处抄本必须同步改，
 * 漏改的那处会在 relaxed mock 上拿到零值而把断言带偏。
 *
 * [context] 默认取 relaxed mock：它对 [Context.getString] 返回空串，故断言文案本身
 * 的用例须传入真实上下文（Robolectric），否则拿不到可断言的字符串。
 */
internal fun createTestViewModel(
    runtime: TerminalRuntime,
    context: Context = mockk(relaxed = true),
): TerminalViewModel {
    val settingsRepository = mockk<SettingsRepository>(relaxed = true)
    every { settingsRepository.settings } returns
        flowOf(
            SettingsRepository.SettingsState(
                fontSize = 14f,
                themeName = "",
                dayThemeName = "",
                nightThemeName = "",
            ),
        )
    every { settingsRepository.defaultFontSize } returns 14f
    val termuxProperties = mockk<TermuxPropertiesRepository>(relaxed = true)
    every { termuxProperties.configuration } returns MutableStateFlow(TermuxConfiguration())
    return TerminalViewModel(
        context = context,
        settingsRepository = settingsRepository,
        termuxProperties = termuxProperties,
        settingsWriteQueue = SettingsWriteQueue(),
        runtime = runtime,
        transientMessages = TransientMessageChannel(),
    )
}

/**
 * 构造被测的 ViewModel：真实的设置仓库与共享的写入队列，运行期与 termux 配置是假件。
 *
 * 清除顺序与设置读取线程两条用例各自抄了一份搭建：字段一改就分叉——漏改的那处会在
 * relaxed mock 上拿到零值而把断言带偏。两条用例的设置仓库与写入队列不同（一条用真实
 * 文件存储、一条用记录读取线程的假存储），故这两项由调用方传入。
 */
internal fun createViewModelWithSettings(
    context: Context,
    settingsRepository: SettingsRepository,
    settingsWriteQueue: SettingsWriteQueue,
    transientMessages: TransientMessageChannel,
    runtime: TerminalRuntime = mockk(relaxed = true),
): TerminalViewModel {
    every { runtime.state } returns MutableStateFlow(RuntimeState())
    // 强调色流必须是真流：relaxed mock 给的是「永不返回也不抛」的挂起函数替身，
    // ViewModel 的收集协程会在启动瞬间抛出 KotlinNothingValueException，
    // 那条异常无人认领，被 kotlinx-coroutines-test 记到下一个用例头上——
    // 用例顺序一变，红的就不是出问题的那个。
    every { runtime.accentColor } returns MutableStateFlow(TEST_ACCENT_COLOR)
    every { runtime.sessionProgress } returns MutableStateFlow(emptyMap())
    val termuxProperties = mockk<TermuxPropertiesRepository>(relaxed = true)
    every { termuxProperties.configuration } returns MutableStateFlow(TermuxConfiguration())
    return TerminalViewModel(
        context = context,
        settingsRepository = settingsRepository,
        termuxProperties = termuxProperties,
        settingsWriteQueue = settingsWriteQueue,
        runtime = runtime,
        transientMessages = transientMessages,
    )
}

/**
 * 结束测试用 ViewModel 的生命周期，取消其 `viewModelScope` 下的设置读取、字体、
 * 主题与引导协程。不清理时 IO 协程会活到测试结束之后，把 JNI/模拟对象异常抛进
 * 后续用例的 `runTest`，表现为与失败原因无关的 `UncaughtExceptionsBeforeTest`。
 */
internal fun TerminalViewModel.clearForTest() {
    val store = ViewModelStore()
    store.put("terminalViewModel", this)
    store.clear()
}

/**
 * 记录会话切换调用的运行期假件：返回假件与「已切换」信号。
 *
 * 「切换是否发生」是通知点击用例的唯一判据，两条用例各自抄了一份「装 mock + 挂信号」
 * 的搭建，信号口径一旦分叉（谁在何时 countDown），断言就会等一个不会来的信号。
 */
internal fun createSwitchRecordingRuntime(): Pair<TerminalRuntime, CountDownLatch> {
    val runtime = createTestRuntime(sessionIds = listOf(SWITCH_TARGET_SESSION_ID))
    val switched = CountDownLatch(1)
    coEvery { runtime.switchSession(any(), any(), any(), any()) } coAnswers {
        switched.countDown()
        true
    }
    return runtime to switched
}

/** 通知点击用例的目标会话号：假件与断言共用一份，避免两处各写一个 7L。 */
internal const val SWITCH_TARGET_SESSION_ID = 7L
