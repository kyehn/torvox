package terminal.emulator.ui

import android.content.Context
import android.os.Looper
import android.os.SystemClock
import android.view.MotionEvent
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import java.util.concurrent.TimeUnit

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class SurfaceInputRobolectricTest {
    private fun surface() = TerminalSurface(ApplicationProvider.getApplicationContext<Context>())

    private fun dispatch(surface: TerminalSurface, action: Int, touchX: Float, touchY: Float) {
        val now = SystemClock.uptimeMillis()
        val event = MotionEvent.obtain(now, now, action, touchX, touchY, 0)
        surface.onTouchEvent(event)
        event.recycle()
    }

    @Test
    fun `disabled surface does not start a gesture`() {
        val surface = surface()
        surface.touchEnabled = false

        dispatch(surface, MotionEvent.ACTION_DOWN, 100f, 100f)
        dispatch(surface, MotionEvent.ACTION_MOVE, 100f, 240f)

        assertFalse("禁用后手势检测器不得启动滚动", surface.isScrolling)
    }

    @Test
    fun `cancellation clears the pending long press callback`() {
        val surface = surface()
        val input = SurfaceInput(surface)
        val now = SystemClock.uptimeMillis()
        val down = MotionEvent.obtain(now, now, MotionEvent.ACTION_DOWN, 100f, 100f, 0)
        input.onTouchEvent(down)
        down.recycle()

        input.cancelGestures()
        shadowOf(Looper.getMainLooper()).idleFor(1, TimeUnit.SECONDS)

        assertFalse("取消后排队的长按照旧不得触发", input.isAfterLongPress)
    }

    @Test
    fun `disabling input settles the active gesture`() {
        val surface = surface()
        dispatch(surface, MotionEvent.ACTION_DOWN, 100f, 100f)
        dispatch(surface, MotionEvent.ACTION_MOVE, 100f, 240f)
        assertTrue("前置条件：滚动已启动", surface.isScrolling)

        surface.touchEnabled = false
        assertFalse("禁用输入必须立即收尾滚动", surface.isScrolling)

        dispatch(surface, MotionEvent.ACTION_MOVE, 100f, 360f)
        assertFalse("禁用后的后续事件不得重新启动滚动", surface.isScrolling)
    }
}
