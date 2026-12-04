package terminal.emulator.ui

import android.view.MotionEvent
import org.junit.Assert.assertEquals
import org.junit.Test

/** 鼠标应用手势的键号解析：抬起以 actionButton 为准，拖动与取消沿用按下键。 */
class MouseGestureButtonTest {
    @Test
    fun `press and release use the action button even when button state is clear`() {
        assertEquals(
            MotionEvent.BUTTON_SECONDARY,
            mouseAppGestureButton(
                MotionEvent.ACTION_DOWN,
                MotionEvent.BUTTON_SECONDARY,
                lastMouseButton = 0,
            ),
        )
        assertEquals(
            MotionEvent.BUTTON_SECONDARY,
            mouseAppGestureButton(
                MotionEvent.ACTION_UP,
                MotionEvent.BUTTON_SECONDARY,
                lastMouseButton = 0,
            ),
        )
    }

    @Test
    fun `move and cancel retain the button recorded at press`() {
        for (action in listOf(MotionEvent.ACTION_MOVE, MotionEvent.ACTION_CANCEL)) {
            assertEquals(
                MotionEvent.BUTTON_SECONDARY,
                mouseAppGestureButton(action, actionButton = 0, lastMouseButton = 1),
            )
            assertEquals(
                MotionEvent.BUTTON_TERTIARY,
                mouseAppGestureButton(action, actionButton = 0, lastMouseButton = 2),
            )
        }
    }

    @Test
    fun `primary button remains available for ordinary gestures`() {
        assertEquals(
            MotionEvent.BUTTON_PRIMARY,
            mouseAppGestureButton(MotionEvent.ACTION_MOVE, actionButton = 0, lastMouseButton = 0),
        )
    }
}
