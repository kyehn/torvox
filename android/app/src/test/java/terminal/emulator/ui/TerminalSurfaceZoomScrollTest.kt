package terminal.emulator.ui

import android.content.Context
import android.os.SystemClock
import android.view.InputDevice
import android.view.MotionEvent
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertFalse
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/**
 * 双指缩放手势不得顺带滚动终端。
 *
 * 判别力：两指移动的**平均焦点**同样驱动 `GestureDetector` 的 onScroll/onFling；
 * 没有缩放序列守卫时，下面这串事件会把 `isScrolling` 置真（本地滚动接管），
 * 有守卫则保持为假。
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class TerminalSurfaceZoomScrollTest {
    private fun obtain(action: Int, eventTime: Long, points: List<Pair<Int, Float>>): MotionEvent {
        val properties =
            points.map { (id, _) ->
                MotionEvent.PointerProperties().apply {
                    this.id = id
                    toolType = MotionEvent.TOOL_TYPE_FINGER
                }
            }.toTypedArray()
        val coords =
            points.map { (_, x) ->
                MotionEvent.PointerCoords().apply {
                    this.x = x
                    y = 500f
                    pressure = 1f
                    size = 1f
                }
            }.toTypedArray()
        return MotionEvent.obtain(
            0L,
            eventTime,
            action,
            points.size,
            properties,
            coords,
            0,
            0,
            1f,
            1f,
            0,
            0,
            InputDevice.SOURCE_TOUCHSCREEN,
            0,
        )
    }

    @Test
    fun `pinch does not start a local scroll`() {
        val surface = TerminalSurface(ApplicationProvider.getApplicationContext<Context>())
        val start = SystemClock.uptimeMillis()
        val pointerDown = MotionEvent.ACTION_POINTER_DOWN or (1 shl MotionEvent.ACTION_POINTER_INDEX_SHIFT)
        val pointerUp = MotionEvent.ACTION_POINTER_UP or (1 shl MotionEvent.ACTION_POINTER_INDEX_SHIFT)

        surface.onTouchEvent(obtain(MotionEvent.ACTION_DOWN, start, listOf(0 to 200f)))
        surface.onTouchEvent(obtain(pointerDown, start + 16, listOf(0 to 200f, 1 to 300f)))
        // 两指分开（触发 onScaleBegin），再整体右移（平均焦点位移 → onScroll）。
        surface.onTouchEvent(obtain(MotionEvent.ACTION_MOVE, start + 32, listOf(0 to 150f, 1 to 350f)))
        surface.onTouchEvent(obtain(MotionEvent.ACTION_MOVE, start + 48, listOf(0 to 170f, 1 to 370f)))

        assertFalse("缩放期间不得进入本地滚动", surface.isScrolling)

        surface.onTouchEvent(obtain(pointerUp, start + 64, listOf(0 to 170f, 1 to 370f)))
        surface.onTouchEvent(obtain(MotionEvent.ACTION_UP, start + 80, listOf(0 to 170f)))
    }
}
