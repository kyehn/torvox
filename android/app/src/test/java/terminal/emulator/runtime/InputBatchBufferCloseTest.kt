package terminal.emulator.runtime

import android.util.Log
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.shadows.ShadowLog
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger

/**
 * `close()` 与写入线程的交界。
 *
 * 两条契约：关闭前落进来的字节必须随关闭排空送达；关闭后的写入必须有警告——
 * 两者都不能无声消失。执行器会把未捕获异常吞掉（任务包装成 FutureTask，异常只进
 * Future），detach 前最后一击键丢失若连日志都没有，是最难查的故障。
 */
@RunWith(RobolectricTestRunner::class)
class InputBatchBufferCloseTest {
    @Test
    fun `close reports the final flush failure`() {
        val buffer =
            InputBatchBuffer.forTest(
                flushSink = { _, _ -> throw IllegalStateException("PTY 写入失败") },
                capacity = 128,
            )
        // 100 字节驻留缓冲（超过组合提交直发上限），只在 close 时刷写。
        buffer.write(ByteArray(100) { 7 })
        buffer.close()

        val deadline = System.currentTimeMillis() + 2_000
        var failures = 0
        while (failures == 0 && System.currentTimeMillis() < deadline) {
            failures = errorLogs().size
            if (failures == 0) Thread.sleep(5)
        }
        assertTrue("close 的最终刷写失败必须记错误日志，实际日志：${errorLogs()}", failures > 0)
    }

    /**
     * 关闭后的写入必须当场记警告，不得留在缓冲里。
     *
     * 判别力：缺关闭判定时，100 字节走批缓冲分支驻留；测试态关闭帧调度，驻留字节
     * 既等不到回调也没有兜底冲刷——既不送达也不记日志，输入无声消失。
     */
    @Test
    fun `write after close is warned instead of buffered`() {
        val delivered = CopyOnWriteArrayList<ByteArray>()
        val buffer =
            InputBatchBuffer.forTest(
                flushSink = { _, data -> delivered.add(data) },
                capacity = 128,
            )
        buffer.close()

        buffer.write(ByteArray(100) { 7 })

        val deadline = System.currentTimeMillis() + 2_000
        while (warnLogs().isEmpty() && System.currentTimeMillis() < deadline) Thread.sleep(5)
        assertEquals("关闭后的写入必须记警告，实际日志：${allLogs()}", 1, warnLogs().size)
        assertTrue("关闭后的写入不得再送达 PTY", delivered.isEmpty())
    }

    /**
     * 与 close 竞态的写入要么随关闭排空送达，要么记警告，绝不允许无声丢弃。
     *
     * 判别力：关闭的「排空」若与「摘回调 + 复位 scheduled」分处两个临界区，写线程
     * 落在两段之间时，字节进了缓冲而回调随后被摘——既不再送达也无日志。此处让写
     * 线程与关闭持续争锁，逐轮用唯一会话号对账「送达 + 警告 = 写入」。
     */
    @Test
    fun `writes racing close are delivered or warned, never silently dropped`() {
        repeat(RACE_ROUNDS) { round ->
            val baselineWarnings = warnLogs().size
            val deliveredBytes = AtomicInteger()
            val attempted = AtomicInteger()
            val stop = AtomicBoolean(false)
            val buffer =
                InputBatchBuffer.forTest(
                    // 批缓冲会把多次写入合并进一个 sink 调用，按「送达的字节」对账；
                    // 按调用次数对账会漏掉合法的合并，测试本身产生假失败。
                    flushSink = { _, data -> deliveredBytes.addAndGet(data.size) },
                    capacity = RACE_BATCH_CAPACITY,
                )
            val writer =
                Thread {
                    var sessionId = 1L
                    while (!stop.get()) {
                        // 超过直发上限，走批缓冲分支——旧实现的丢失窗口正在这里。
                        buffer.write(ByteArray(RACE_WRITE_BYTES) { 7 }, sessionId = sessionId)
                        sessionId++
                        attempted.incrementAndGet()
                    }
                }
            writer.start()
            // 等首笔进入缓冲，再在写线程持续争锁时关闭。
            val firstWriteDeadline = System.currentTimeMillis() + 2_000
            while (attempted.get() == 0 && System.currentTimeMillis() < firstWriteDeadline) Thread.yield()

            buffer.close()
            stop.set(true)
            writer.join(5_000)
            assertFalse("第 $round 轮：写入线程未在关闭后退出", writer.isAlive)

            val totalBytes = attempted.get() * RACE_WRITE_BYTES
            val settledDeadline = System.currentTimeMillis() + 15_000
            while (deliveredBytes.get() + (warnLogs().size - baselineWarnings) * RACE_WRITE_BYTES != totalBytes &&
                System.currentTimeMillis() < settledDeadline
            ) {
                Thread.sleep(1)
            }
            val warned = warnLogs().size - baselineWarnings
            assertEquals(
                "第 $round 轮：写入 ${attempted.get()} 笔，送达 ${deliveredBytes.get()} 字节，" +
                    "警告 $warned 条——存在既不送达也不记日志的字节",
                totalBytes,
                deliveredBytes.get() + warned * RACE_WRITE_BYTES,
            )
        }
    }

    /** 批缓冲的错误级日志。 */
    private fun errorLogs(): List<String> = ShadowLog.getLogsForTag(TAG).filter { it.type == Log.ERROR }.map { it.msg }

    /** 批缓冲的警告级日志。 */
    private fun warnLogs(): List<String> = ShadowLog.getLogsForTag(TAG).filter { it.type == Log.WARN }.map { it.msg }

    private fun allLogs(): List<String> = ShadowLog.getLogsForTag(TAG).map { it.msg }

    private companion object {
        const val TAG = "InputBatchBuffer"
        const val RACE_ROUNDS = 64
        const val RACE_BATCH_CAPACITY = 128
        const val RACE_WRITE_BYTES = 100
    }
}
