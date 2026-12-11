package terminal.emulator.runtime

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Test

/**
 * 桌面通知轮询：幂等启动、按节拍排空、前台判定取投递时刻。
 *
 * 判别力在取用次数：启动两次只允许一条循环消费队列；前台标志在两次投递之间翻转时，
 * 第二条必须走新值——两处都只有计数/结果能证明，输出相同不足以证明没有重复消费。
 */
@OptIn(ExperimentalCoroutinesApi::class)
class DesktopNotificationPumpTest {
    private fun notificationJson(body: String): String =
        """{"event":"desktop_notification","session_id":1,"title":"","body":"$body"}"""

    @Test
    fun `start is idempotent and delivery reads foreground at dispatch time`() = runTest {
        val queue = ArrayDeque(listOf(notificationJson("first"), null, notificationJson("second"), null))
        var pollCount = 0
        var foreground = true
        val delivered = mutableListOf<Pair<String, Boolean>>()
        val pump =
            DesktopNotificationPump(
                scope = backgroundScope,
                state = MutableStateFlow(RuntimeState(sessionIds = listOf(1L))),
                pollEvent = {
                    pollCount += 1
                    queue.removeFirstOrNull()
                },
                sessionLabel = { "会话 $it" },
                deliver = { notification, isForeground -> delivered += notification.body to isForeground },
                foreground = { foreground },
            )

        pump.start()
        pump.start()
        advanceTimeBy(1)
        assertEquals("启动两次只能有一条轮询循环", 2, pollCount)
        assertEquals(listOf("first" to true), delivered)

        foreground = false
        advanceTimeBy(100)
        assertEquals(listOf("first" to true, "second" to false), delivered)
    }

    @Test
    fun `single poll failure does not stop the polling loop`() = runTest {
        val queue = ArrayDeque(listOf(notificationJson("after failure"), null))
        var failNextPoll = true
        val delivered = mutableListOf<String>()
        val pump =
            DesktopNotificationPump(
                scope = backgroundScope,
                state = MutableStateFlow(RuntimeState(sessionIds = listOf(1L))),
                pollEvent = {
                    if (failNextPoll) {
                        failNextPoll = false
                        throw IllegalStateException("native poll failed")
                    }
                    queue.removeFirstOrNull()
                },
                sessionLabel = { "" },
                deliver = { notification, _ -> delivered += notification.body },
                foreground = { true },
            )

        pump.start()
        advanceTimeBy(1)
        assertEquals("失败的一轮不得投递", emptyList<String>(), delivered)

        advanceTimeBy(100)
        assertEquals(listOf("after failure"), delivered)
    }

    @Test
    fun `cancellation from a poll propagates instead of being swallowed`() = runTest {
        var polls = 0
        val pump =
            DesktopNotificationPump(
                scope = backgroundScope,
                state = MutableStateFlow(RuntimeState(sessionIds = listOf(1L))),
                pollEvent = {
                    polls += 1
                    throw CancellationException("cancelled")
                },
                sessionLabel = { "" },
                deliver = { _, _ -> throw AssertionError("取消后不得投递") },
                foreground = { true },
            )

        pump.start()
        advanceTimeBy(1)
        advanceTimeBy(100)
        assertEquals("取消后轮询循环必须结束，而不是被当作单轮失败继续", 1, polls)
    }

    /**
     * 无会话时挂起等待，最后一个会话关闭后不再调用原生接口。
     *
     * 判别力在取用次数：空状态下的等待若只是 `delay` 空转，计数会随时间增长；
     * 关闭后若只等下一个节拍再检查，关闭边界还会多出一次原生调用。
     */
    @Test
    fun `polling waits for a session and stops when the last one closes`() = runTest {
        val state = MutableStateFlow(RuntimeState())
        var polls = 0
        val pump =
            DesktopNotificationPump(
                scope = backgroundScope,
                state = state,
                pollEvent = {
                    polls += 1
                    null
                },
                sessionLabel = { "" },
                deliver = { _, _ -> throw AssertionError("空队列时不得投递") },
                foreground = { true },
            )

        pump.start()
        advanceTimeBy(1_000)
        assertEquals("无会话期间不得调用原生接口", 0, polls)

        state.value = RuntimeState(sessionIds = listOf(1L))
        advanceTimeBy(1)
        assertEquals("会话出现后立即恢复轮询", 1, polls)
        advanceTimeBy(100)
        assertEquals(2, polls)

        state.value = RuntimeState()
        advanceTimeBy(500)
        assertEquals("最后一个会话关闭后不得再调用原生接口", 2, polls)

        state.value = RuntimeState(sessionIds = listOf(2L))
        advanceTimeBy(1)
        assertEquals("无会话后新建会话必须自动恢复", 3, polls)
    }
}
