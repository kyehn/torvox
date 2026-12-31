package terminal.emulator.runtime

import android.content.Context
import android.graphics.SurfaceTexture
import android.view.Surface
import androidx.test.core.app.ApplicationProvider
import io.mockk.every
import io.mockk.mockk
import io.mockk.mockkStatic
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.flowOf
import terminal.emulator.TransientMessageChannel
import terminal.emulator.bridge.Bridge
import terminal.emulator.bridge.rasterScaleRange
import terminal.emulator.settings.SettingsRepository
import terminal.emulator.settings.TermuxConfiguration
import terminal.emulator.settings.TermuxPropertiesRepository

/**
 * 运行期夹具：带桩设置仓库的真实 [TerminalRuntime]。
 *
 * 网格重算与字体下发都要读设置，故设置仓库给**真实值**而不是宽松桩：宽松桩的零值
 * 会让重算抛异常，用例的判别力被异常吃掉而不是被断言吃掉。
 *
 * `rasterScaleRange` 是顶层属性，单元测试里没有原生库，取不到真实范围，故一并钉住。
 * 调用方须在用例结束时 `unmockkStatic("terminal.emulator.bridge.RenderContractKt")`。
 */
internal fun createRuntimeWithStubbedSettings(): TerminalRuntime {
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
    every { settingsRepository.shell } returns flowOf("")
    every { settingsRepository.osc133SemanticPrompt } returns flowOf(false)
    val termuxProperties = mockk<TermuxPropertiesRepository>(relaxed = true)
    every { termuxProperties.configuration } returns MutableStateFlow(TermuxConfiguration())
    return TerminalRuntime(
        context = ApplicationProvider.getApplicationContext<Context>(),
        settingsRepository = settingsRepository,
        termuxProperties = termuxProperties,
        transientMessages = TransientMessageChannel(),
    )
}

/**
 * 把 [runtime] 置为切后台暂停态：会话接替/切换用例据此跳过真实渲染线程的启动
 * ——桩 bridge 的 waitOutput 立即返回，真实渲染循环会在测试 JVM 里空转。
 */
internal fun forceBackgroundPause(runtime: TerminalRuntime) {
    val backgroundPause =
        TerminalRuntime::class.java.getDeclaredField("backgroundRenderPause").apply {
            isAccessible = true
        }.get(runtime)
    BackgroundRenderPause::class.java.getDeclaredField("pauseToken").apply {
        isAccessible = true
    }.set(backgroundPause, 0L)
}

/**
 * 带桩 bridge 的会话条目：原生激活开关可控，渲染/度量/网格查询给确定桩值，
 * 其余走宽松桩。bridge 供用例 verify 绑定与唤醒调用。
 */
internal fun sessionEntry(sessionId: Long, activates: Boolean): SessionEntry {
    val bridge = mockk<Bridge>(relaxed = true)
    every { bridge.activateNativeSession(any()) } returns activates
    every { bridge.render() } returns 0
    every { bridge.cellSize() } returns Pair(10f, 20f)
    every { bridge.getGridRowsColsPacked() } returns 0L
    return SessionEntry(sessionId, bridge, renderThreadRef = null, running = false)
}

/** JVM 测试可用的 Surface：Robolectric 下 `isValid` 为真，能通过挂载判据。 */
internal fun testSurface(): Surface = Surface(SurfaceTexture(0))
