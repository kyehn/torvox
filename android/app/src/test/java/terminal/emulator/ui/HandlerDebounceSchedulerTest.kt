package terminal.emulator.ui

import android.os.Handler
import android.os.Looper
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import java.time.Duration

/**
 * 主线程调度器的替换语义。
 *
 * 判别力：不摘掉旧动作时两个 runnable 都会执行（`["first", "second"]`），
 * 接口契约要求的是「替换」——只有最后一个动作运行。
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class HandlerDebounceSchedulerTest {
    @Test
    fun `posting again replaces the pending action`() {
        val scheduler = HandlerDebounceScheduler(Handler(Looper.getMainLooper()))
        val ran = mutableListOf<String>()
        scheduler.postDelayed(100) { ran += "first" }
        scheduler.postDelayed(100) { ran += "second" }
        shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(200))
        assertEquals(listOf("second"), ran)
    }

    @Test
    fun `cancelPending drops the scheduled action`() {
        val scheduler = HandlerDebounceScheduler(Handler(Looper.getMainLooper()))
        val ran = mutableListOf<String>()
        scheduler.postDelayed(100) { ran += "first" }
        scheduler.cancelPending()
        shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(200))
        assertEquals(emptyList<String>(), ran)
    }
}
