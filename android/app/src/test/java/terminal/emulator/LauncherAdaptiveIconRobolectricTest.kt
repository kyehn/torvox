package terminal.emulator

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.drawable.AdaptiveIconDrawable
import android.graphics.drawable.Drawable
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import kotlin.math.hypot

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w360dp-h640dp-160dpi")
class LauncherAdaptiveIconRobolectricTest {
    @Test
    fun `adaptive icon keeps the whole artwork inside the mask circle`() {
        for (iconSizeDp in intArrayOf(LAUNCHER_ICON_SIZE_DP, CANONICAL_ICON_SIZE_DP, LARGE_ICON_SIZE_DP)) {
            val ratio = foregroundInkRatio(iconSizeDp)
            assertTrue(
                "图标 ${iconSizeDp}dp 下墨迹占比 $ratio 必须清晰且不超过蒙版",
                ratio in MIN_ARTWORK_RATIO..MASK_CIRCLE_RATIO,
            )
        }
    }

    @Test
    fun `the monochrome layer also stays inside the mask circle`() {
        val context = ApplicationProvider.getApplicationContext<Context>()
        val monochrome =
            requireNotNull(context.resources.getDrawable(R.drawable.launcher_monochrome, null))
        val layerRegion = (CANONICAL_ICON_SIZE_DP * LAYER_REGION_SCALE).toInt()
        val ratio = inkRadius(monochrome, layerRegion) / layerRegion
        assertTrue(
            "单色层墨迹占图层区域 $ratio，必须清晰且不超过裁切圆 $MASK_CIRCLE_RATIO",
            ratio in MIN_ARTWORK_RATIO..MASK_CIRCLE_RATIO,
        )
    }

    private fun adaptiveIcon(): AdaptiveIconDrawable {
        val context = ApplicationProvider.getApplicationContext<Context>()
        val drawable = requireNotNull(context.resources.getDrawable(R.mipmap.ic_launcher, null))
        return drawable as? AdaptiveIconDrawable
            ?: error("ic_launcher 必须是自适应图标，实际 ${drawable.javaClass.simpleName}")
    }

    private fun foregroundInkRatio(iconSizeDp: Int): Float {
        val foreground = requireNotNull(adaptiveIcon().foreground) { "自适应图标缺少前景层" }
        val layerRegion = (iconSizeDp * LAYER_REGION_SCALE).toInt()
        return inkRadius(foreground, layerRegion) / layerRegion
    }

    private fun inkRadius(drawable: Drawable, size: Int): Float {
        val bitmap = Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888)
        drawable.setBounds(0, 0, size, size)
        drawable.draw(Canvas(bitmap))
        val centerX = (size - 1) / 2f
        val centerY = (size - 1) / 2f
        var maxRadius = 0f
        for (pixelY in 0 until bitmap.height) {
            for (pixelX in 0 until bitmap.width) {
                if ((bitmap.getPixel(pixelX, pixelY) ushr 24) < SOLID_ALPHA_FLOOR) continue
                val distance = hypot(pixelX + 0.5f - centerX, pixelY + 0.5f - centerY)
                if (distance > maxRadius) maxRadius = distance
            }
        }
        return maxRadius
    }

    private companion object {
        const val LAUNCHER_ICON_SIZE_DP = 48
        const val CANONICAL_ICON_SIZE_DP = 108
        const val LARGE_ICON_SIZE_DP = 216
        const val LAYER_REGION_SCALE = 1.5f
        const val MASK_CIRCLE_RATIO = 1f / 3f
        const val MIN_ARTWORK_RATIO = 0.10f
        const val SOLID_ALPHA_FLOOR = 0xF0
    }
}
