package terminal.emulator.runtime

import android.content.Context
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/**
 * 前台服务控制器的运行标志与失败处理。
 *
 * 标志与实际服务状态一旦漂移，存活会话就失去常驻通知（后台随时可能被杀），
 * 而症状只在切到后台后出现。服务调用在此以假实现替换：本类要验的是
 * 「什么时候发起服务调用」与「失败后标志是否仍可重试」，不是系统服务本身。
 */
@RunWith(RobolectricTestRunner::class)
class ForegroundServiceControllerTest {
    private val context = ApplicationProvider.getApplicationContext<Context>()

    /**
     * 记录服务调用序列的假实现：可指定哪一次调用抛错。
     */
    private class FakeService(private val failStartAt: Int? = null, private val failCountAt: Int? = null) {
        val calls = mutableListOf<String>()

        fun start(context: Context) {
            calls += "start"
            if (calls.size == failStartAt) throw IllegalStateException("start denied")
        }

        fun stop(context: Context): Boolean {
            calls += "stop"
            return true
        }

        fun sendSessionCount(context: Context, count: Int): Boolean {
            calls += "count:$count"
            if (calls.size == failCountAt) throw IllegalStateException("count denied")
            return true
        }
    }

    private fun controller(fake: FakeService) = ForegroundServiceController(
        context = context,
        startService = fake::start,
        stopService = fake::stop,
        sendSessionCount = fake::sendSessionCount,
    )

    @Test
    fun `the service starts once and the session count follows`() {
        val fake = FakeService()
        val controller = controller(fake)

        controller.startForSession(sessionId = 7L, sessionCount = 1)

        assertEquals(listOf("start", "count:1"), fake.calls)

        // 第二个会话不再重复拉起服务，只刷新计数。
        controller.startForSession(sessionId = 8L, sessionCount = 2)

        assertEquals(listOf("start", "count:1", "count:2"), fake.calls)
    }

    @Test
    fun `a failed start leaves the service retryable`() {
        // 第一次拉起抛错（后台启动限制），标志不得停在真：
        // 否则后续会话永远跳过重启，存活会话没有常驻通知。
        val fake = FakeService(failStartAt = 1)
        val controller = controller(fake)

        controller.startForSession(sessionId = 7L, sessionCount = 1)

        assertEquals(listOf("start"), fake.calls)

        controller.startForSession(sessionId = 8L, sessionCount = 1)

        assertEquals(listOf("start", "start", "count:1"), fake.calls)
    }

    @Test
    fun `a rejected session count clears the running flag`() {
        val fake = FakeService(failCountAt = 2)
        val controller = controller(fake)

        controller.startForSession(sessionId = 7L, sessionCount = 1)

        assertEquals(listOf("start", "count:1"), fake.calls)

        // 计数更新被拒后标志必须清掉：下一次建会话要重新拉起服务。
        controller.startForSession(sessionId = 8L, sessionCount = 2)

        assertEquals(listOf("start", "count:1", "start", "count:2"), fake.calls)
    }

    @Test
    fun `no sessions stops the service and later sessions start it again`() {
        val fake = FakeService()
        val controller = controller(fake)

        controller.startForSession(sessionId = 7L, sessionCount = 1)
        controller.stopWhenNoSessions(sessionCount = 0)

        assertEquals(listOf("start", "count:1", "stop"), fake.calls)

        // 服务已停，标志必须随之清掉：下次建会话要重新拉起。
        controller.startForSession(sessionId = 8L, sessionCount = 1)

        assertEquals(listOf("start", "count:1", "stop", "start", "count:1"), fake.calls)
    }

    @Test
    fun `live sessions refresh the count instead of stopping the service`() {
        val fake = FakeService()
        val controller = controller(fake)

        controller.startForSession(sessionId = 7L, sessionCount = 1)
        controller.stopWhenNoSessions(sessionCount = 1)

        assertEquals(listOf("start", "count:1", "count:1"), fake.calls)
        assertTrue("the service must stay up while a session lives", fake.calls.none { it == "stop" })
    }
}
