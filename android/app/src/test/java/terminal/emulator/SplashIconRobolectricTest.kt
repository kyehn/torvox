package terminal.emulator

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.drawable.AdaptiveIconDrawable
import android.graphics.drawable.AnimationDrawable
import android.graphics.drawable.Drawable
import android.graphics.drawable.LayerDrawable
import android.util.TypedValue
import android.view.ContextThemeWrapper
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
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
class SplashIconRobolectricTest {
    @Test
    fun splashIconWrapsSharedArtworkInsideMaskCircle() {
        val themed = themedContext()
        val splashValue = TypedValue()
        assertTrue(
            "启动屏主题必须能解析出 windowSplashScreenAnimatedIcon",
            themed.theme.resolveAttribute(
                android.R.attr.windowSplashScreenAnimatedIcon,
                splashValue,
                true,
            ),
        )
        assertEquals(R.drawable.splash_icon, splashValue.resourceId)
        val splashIcon =
            requireNotNull(themed.getDrawable(splashValue.resourceId)) {
                "windowSplashScreenAnimatedIcon 指向的 drawable 必须存在"
            }
        assertFalse(
            "启动屏图标不得是自适应图标，实际 ${splashIcon.javaClass.simpleName}",
            splashIcon is AdaptiveIconDrawable,
        )
        assertTrue(
            "启动屏图标必须是 Animatable，否则平台会先光栅化再放大，实际 ${splashIcon.javaClass.simpleName}",
            splashIcon is AnimationDrawable,
        )
        val splashAnimation = splashIcon as AnimationDrawable
        assertEquals("启动屏不得播放多帧动画", 1, splashAnimation.numberOfFrames)

        val iconBackground = TypedValue()
        themed.theme.resolveAttribute(
            android.R.attr.windowSplashScreenIconBackgroundColor,
            iconBackground,
            true,
        )
        val backgroundAlpha =
            when {
                iconBackground.type in TypedValue.TYPE_FIRST_COLOR_INT..TypedValue.TYPE_LAST_COLOR_INT -> {
                    iconBackground.data ushr 24
                }

                iconBackground.type == TypedValue.TYPE_REFERENCE -> {
                    themed.resources.getColor(iconBackground.resourceId, themed.theme) ushr 24
                }

                else -> 0
            }
        assertEquals("图标后不得垫圆形底板", 0, backgroundAlpha)

        val splashFrame = requireNotNull(splashAnimation.getFrame(0)) { "启动屏唯一帧必须存在" }
        val splashChild =
            (splashFrame as LayerDrawable).getDrawable(0)
                ?: error("splash_frame 必须引用 logo_art")
        val launcherIcon =
            requireNotNull(themed.resources.getDrawable(R.drawable.launcher_foreground, themed.theme))
        val launcherChild =
            (launcherIcon as LayerDrawable).getDrawable(0)
                ?: error("launcher_foreground 必须引用 logo_art")
        val artPx = splashChild.intrinsicWidth
        assertTrue(
            "启动屏与桌面必须共享同一份图案",
            renderBits(splashChild, artPx).contentEquals(renderBits(launcherChild, artPx)),
        )

        val cell = Bitmap.createBitmap(SPLASH_CELL_DP, SPLASH_CELL_DP, Bitmap.Config.ARGB_8888)
        splashIcon.setBounds(0, 0, SPLASH_CELL_DP, SPLASH_CELL_DP)
        splashIcon.draw(Canvas(cell))
        val splashInkOnCell = inkRadius(cell) / MASK_RADIUS_DP
        assertTrue(
            "启动屏墨迹半径必须是蒙版的 ${SPLASH_ART_MIN_RATIO}..${SPLASH_ART_MAX_RATIO}，实际 $splashInkOnCell",
            splashInkOnCell in SPLASH_ART_MIN_RATIO..SPLASH_ART_MAX_RATIO,
        )
    }

    private fun themedContext(): ContextThemeWrapper = ContextThemeWrapper(
        ApplicationProvider.getApplicationContext<Context>(),
        R.style.Theme_Terminal_Splash,
    )

    private fun inkRadius(bitmap: Bitmap): Float {
        val centerX = (bitmap.width - 1) / 2f
        val centerY = (bitmap.height - 1) / 2f
        var maxRadius = 0f
        for (pixelY in 0 until bitmap.height) {
            for (pixelX in 0 until bitmap.width) {
                if ((bitmap.getPixel(pixelX, pixelY) ushr 24) < ALPHA_FLOOR) continue
                val distance = hypot(pixelX + 0.5f - centerX, pixelY + 0.5f - centerY)
                if (distance > maxRadius) maxRadius = distance
            }
        }
        return maxRadius
    }

    private fun renderBits(drawable: Drawable, sizePx: Int): IntArray {
        val bitmap = Bitmap.createBitmap(sizePx, sizePx, Bitmap.Config.ARGB_8888)
        drawable.setBounds(0, 0, sizePx, sizePx)
        drawable.draw(Canvas(bitmap))
        val bits = IntArray(sizePx * sizePx)
        bitmap.getPixels(bits, 0, sizePx, 0, 0, sizePx, sizePx)
        return bits
    }

    private companion object {
        const val VIEWPORT_UNITS = 108
        const val SPLASH_CELL_DP = 192
        const val MASK_RADIUS_DP: Float = SPLASH_CELL_DP * 50f / VIEWPORT_UNITS
        const val SPLASH_ART_MIN_RATIO = 0.40f
        const val SPLASH_ART_MAX_RATIO = 0.65f
        const val ALPHA_FLOOR = 0x70
    }
}
