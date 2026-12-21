package terminal.emulator.ui

import org.junit.Assert.assertEquals
import org.junit.Test

/**
 * 输入法位移显出量的上界：有回滚行程时不得越过回到底部的行程（偏移 0 必须归零，
 * 提示符不被键盘吞掉）；无回滚行程时越界上滑是显出顶部内容的唯一途径。
 */
class ImeRevealBoundTest {
    private val cellHeightPx = 45f
    private val capacityPx = 400

    @Test
    fun `no scrollback allows revealing the whole shift`() {
        assertEquals(
            capacityPx.toFloat(),
            imeRevealUpperBoundPx(capacityPx, scrollOffset = 0, cellHeightPx, scrollbackLength = 0),
            0f,
        )
    }

    @Test
    fun `at the bottom with scrollback the shift stays applied`() {
        assertEquals(
            0f,
            imeRevealUpperBoundPx(capacityPx, scrollOffset = 0, cellHeightPx, scrollbackLength = 120),
            0f,
        )
    }

    @Test
    fun `reveal is bounded by the travel back to the bottom`() {
        assertEquals(
            3 * cellHeightPx,
            imeRevealUpperBoundPx(capacityPx, scrollOffset = 3, cellHeightPx, scrollbackLength = 120),
            0f,
        )
    }

    @Test
    fun `at the scrollback top the whole shift can be revealed`() {
        assertEquals(
            capacityPx.toFloat(),
            imeRevealUpperBoundPx(capacityPx, scrollOffset = 120, cellHeightPx, scrollbackLength = 120),
            0f,
        )
    }

    @Test
    fun `capacity caps the reveal even with plenty of travel`() {
        assertEquals(
            capacityPx.toFloat(),
            imeRevealUpperBoundPx(capacityPx, scrollOffset = 500, cellHeightPx, scrollbackLength = 120),
            0f,
        )
    }

    @Test
    fun `no shift means no reveal`() {
        assertEquals(
            0f,
            imeRevealUpperBoundPx(capacityPx = 0, scrollOffset = 0, cellHeightPx, scrollbackLength = 0),
            0f,
        )
    }
}
