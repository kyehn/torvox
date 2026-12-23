package terminal.emulator.settings

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.IOException
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/**
 * 设置变更队列的执行顺序必须等于提交顺序。
 *
 * 互斥锁只保证「不并发」，不保证「按提交顺序」：锁按协程实际到达锁的顺序授予，
 * 而每次变更各自启一个 IO 协程时，到达顺序不由调用顺序决定。本用例把第一次变更
 * 挂起，逼出第二次变更的抢跑——串行化必须由提交顺序决定。
 */
class SettingsWriteQueueTest {
    @Test
    fun `changes run in submission order`() {
        val order = CopyOnWriteArrayList<Int>()
        val firstStarted = CountDownLatch(1)
        val releaseFirst = CountDownLatch(1)
        val secondDone = CountDownLatch(1)
        val queue = SettingsWriteQueue()
        queue.submit {
            firstStarted.countDown()
            releaseFirst.await(5, TimeUnit.SECONDS)
            order += 1
        }
        queue.submit {
            order += 2
            secondDone.countDown()
        }
        assertTrue("第一次变更未开始", firstStarted.await(5, TimeUnit.SECONDS))
        // 第二次变更不得越过仍在执行的第一次。
        assertFalse("后一次变更越过了前一次", secondDone.await(300, TimeUnit.MILLISECONDS))
        releaseFirst.countDown()
        assertTrue("第二次变更未执行", secondDone.await(5, TimeUnit.SECONDS))
        assertEquals(listOf(1, 2), order.toList())
    }

    /** 单次写入失败不得连坐：不隔离时异常终止消费者并关闭队列，后续变更永不执行。 */
    @Test
    fun `a failing change does not close the queue`() {
        val laterDone = CountDownLatch(1)
        val queue = SettingsWriteQueue()
        queue.submit { throw IOException("disk full") }
        queue.submit { laterDone.countDown() }

        assertTrue("失败的任务之后队列必须继续消费", laterDone.await(5, TimeUnit.SECONDS))
    }

    /** 任务自身的取消同样不得连坐：否则此后所有设置变更都静默不落盘。 */
    @Test
    fun `a cancelled change does not close the queue`() {
        val laterDone = CountDownLatch(1)
        val queue = SettingsWriteQueue()
        queue.submit { throw kotlinx.coroutines.CancellationException("task cancelled") }
        queue.submit { laterDone.countDown() }

        assertTrue("被取消的任务之后队列必须继续消费", laterDone.await(5, TimeUnit.SECONDS))
    }

    /** 非 Exception 的 Error 同样不得连坐：消费者一死，后续设置静默不落盘。 */
    @Test
    fun `an error thrown by a change does not close the queue`() {
        val laterDone = CountDownLatch(1)
        val queue = SettingsWriteQueue()
        queue.submit { throw AssertionError("boom") }
        queue.submit { laterDone.countDown() }

        assertTrue("Error 之后队列必须继续消费", laterDone.await(5, TimeUnit.SECONDS))
    }
}
