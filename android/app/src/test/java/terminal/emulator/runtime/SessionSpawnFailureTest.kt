package terminal.emulator.runtime

import android.graphics.SurfaceTexture
import android.view.Surface
import io.mockk.every
import io.mockk.mockkObject
import io.mockk.unmockkObject
import io.mockk.unmockkStatic
import kotlinx.coroutines.test.runTest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import terminal.emulator.bridge.NativeBridge

/**
 * 建会话事务失败时的两条约定。
 *
 * 建会话序列（配置 → 桥 → spawn → 渲染设置）收进 [TerminalRuntime.spawnSession] 后，
 * 「失败」只有一种形态：抛出并由调用方回滚。此处钉住它的两条外部可见后果：
 *
 * 1. 原生库缺失时如实报告失败（-1），不得让 `UnsatisfiedLinkError` 逃出去把应用带崩——
 *    `UnsatisfiedLinkError` 是 `Error` 而非 `Exception`，不经软失败闸就会击穿所有 catch。
 * 2. 失败不得消费应急请求：应急会话是「引导损坏时仍能开出一个可用终端」的最后手段，
 *    一次失败的建会话把它吃掉，下一次尝试就会退回普通 prefix shell——正是 failsafe 要防的结果。
 */
@RunWith(RobolectricTestRunner::class)
class SessionSpawnFailureTest {

    private val runtime: TerminalRuntime by lazy { createRuntimeWithStubbedSettings() }

    @Before
    fun setUp() {
        // 原生库是否装载由测试进程的历史决定（同一 JVM 里的 JNI 冒烟用例会加载它），
        // 这里钉住「未装载」这一条路径，使用例不依赖执行顺序。
        mockkObject(NativeBridge)
        every { NativeBridge.isNativeLoaded() } returns false
    }

    @After
    fun tearDown() {
        unmockkObject(NativeBridge)
        unmockkStatic("terminal.emulator.bridge.RenderContractKt")
    }

    @Test
    fun `a spawn without the native library reports failure instead of crashing`() = runTest {
        val sessionId = runtime.createSession(surface(), SURFACE_WIDTH, SURFACE_HEIGHT)
        assertEquals("原生库缺失时建会话必须如实报告失败", -1L, sessionId)
    }

    @Test
    fun `a failed spawn keeps the failsafe request for the next attempt`() = runTest {
        runtime.requestFailsafeSession()
        runtime.createSession(surface(), SURFACE_WIDTH, SURFACE_HEIGHT)
        assertTrue("建会话失败不得消费应急请求", runtime.failsafeRequested)
    }

    private fun surface(): Surface = Surface(SurfaceTexture(0))

    private companion object {
        const val SURFACE_WIDTH = 1080
        const val SURFACE_HEIGHT = 2209
    }
}
