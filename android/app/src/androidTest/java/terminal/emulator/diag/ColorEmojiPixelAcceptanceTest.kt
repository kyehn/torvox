package terminal.emulator.diag

import android.graphics.Bitmap
import android.graphics.Color
import android.util.Log
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import terminal.emulator.ComposeTerminalLogcatTest
import terminal.emulator.UxTestUtils
import terminal.emulator.awaitBridge
import terminal.emulator.awaitTerminalReady

/** 设备端彩色 emoji 验收：原生光栅、图集上传与 Surface 呈现后仍须保留彩色像素。 */
class ColorEmojiPixelAcceptanceTest : ComposeTerminalLogcatTest() {
    @Before
    fun setUp() {
        composeTestRule.awaitTerminalReady()
    }

    private fun countYellowPixels(bitmap: Bitmap): Int {
        var count = 0
        for (pixelY in 0 until bitmap.height step SAMPLE_STEP_PX) {
            for (pixelX in 0 until bitmap.width step SAMPLE_STEP_PX) {
                val pixel = bitmap.getPixel(pixelX, pixelY)
                if (Color.red(pixel) > 140 && Color.green(pixel) > 100 && Color.blue(pixel) < 100) {
                    count++
                }
            }
        }
        return count
    }

    @Test
    fun colorEmojiProducesYellowFacePixels() {
        val bridge = composeTestRule.awaitBridge()
        assertTrue(
            "清屏序列送显失败",
            bridge.feedTerminal("\u001B[0m\u001B[2J\u001B[H".toByteArray(Charsets.UTF_8)),
        )
        val clearBaseline = bridge.presentedFrameSeq()
        UxTestUtils.pollUntilTrue(timeoutMs = 15_000, intervalMs = 50) {
            bridge.presentedFrameSeq() > clearBaseline
        }
        val plain = device.takeScreenshot() ?: throw AssertionError("截图失败")
        val plainYellow = countYellowPixels(plain)

        assertTrue(
            "彩色 emoji 送显失败",
            bridge.feedTerminal("😀".toByteArray(Charsets.UTF_8)),
        )
        var yellowGain = 0
        val rendered =
            UxTestUtils.pollUntilTrue(timeoutMs = 15_000, intervalMs = 250) {
                val shot = device.takeScreenshot() ?: return@pollUntilTrue false
                yellowGain = countYellowPixels(shot) - plainYellow
                yellowGain > MIN_YELLOW_PIXEL_GAIN
            }
        assertNotNull(
            "彩色 emoji 必须产生黄色面部像素（增量=$yellowGain，基线=$plainYellow，font=${bridge.getFontInfo()}）",
            rendered,
        )
        if (rendered == null) {
            Log.e("ColorEmoji", "font=${bridge.getFontInfo()}")
        }
        assertTrue(yellowGain > MIN_YELLOW_PIXEL_GAIN)
    }

    companion object {
        private const val SAMPLE_STEP_PX = 3
        private const val MIN_YELLOW_PIXEL_GAIN = 10
    }
}
