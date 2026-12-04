package terminal.emulator

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.drawable.Drawable
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.xmlpull.v1.XmlPullParser

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w360dp-h640dp-160dpi")
class TermuxIconResourceTest {
    private val context = ApplicationProvider.getApplicationContext<Context>()

    @Test
    fun launcherAndNotificationUseOfficialTermuxGeometry() {
        assertEquals(TERMUX_LAUNCHER_PATHS, pathData(R.drawable.logo_art))
        assertEquals(TERMUX_NOTIFICATION_PATHS, pathData(R.drawable.ic_notification))
    }

    @Test
    fun monochromeSharesLauncherArtwork() {
        val artwork = requireNotNull(context.getDrawable(R.drawable.logo_art))
        val monochrome = requireNotNull(context.getDrawable(R.drawable.launcher_monochrome))
        val artworkPixels = renderBits(artwork)
        assertTrue(artworkPixels.contentEquals(renderBits(monochrome)))
        assertTrue(
            "monochrome 只能包含白色墨迹",
            artworkPixels.all { pixel -> pixel ushr 24 == 0 || pixel and 0x00FFFFFF == 0x00FFFFFF },
        )
    }

    @Test
    fun launcherBackgroundIsTermuxBlack() {
        val background = requireNotNull(context.getDrawable(R.drawable.ic_launcher_background))
        val bitmap = Bitmap.createBitmap(1, 1, Bitmap.Config.ARGB_8888)
        background.setBounds(0, 0, 1, 1)
        background.draw(Canvas(bitmap))
        assertEquals("Termux 桌面图标背景必须是黑色", Color.BLACK, bitmap.getPixel(0, 0))
    }

    private fun pathData(resourceId: Int): List<String> {
        val parser = context.resources.getXml(resourceId)
        val paths = mutableListOf<String>()
        while (parser.next() != XmlPullParser.END_DOCUMENT) {
            if (parser.eventType == XmlPullParser.START_TAG && parser.name == "path") {
                parser.getAttributeValue(ANDROID_NAMESPACE, "pathData")
                    ?.filterNot(Char::isWhitespace)
                    ?.let(paths::add)
            }
        }
        return paths
    }

    private fun renderBits(drawable: Drawable): IntArray {
        val bitmap = Bitmap.createBitmap(ART_SIZE, ART_SIZE, Bitmap.Config.ARGB_8888)
        drawable.setBounds(0, 0, ART_SIZE, ART_SIZE)
        drawable.draw(Canvas(bitmap))
        val pixels = IntArray(ART_SIZE * ART_SIZE)
        bitmap.getPixels(pixels, 0, ART_SIZE, 0, 0, ART_SIZE, ART_SIZE)
        return pixels
    }

    private companion object {
        const val ANDROID_NAMESPACE = "http://schemas.android.com/apk/res/android"
        const val ART_SIZE = 108
        val TERMUX_LAUNCHER_PATHS = listOf(
            "M34,38h6l12,16l-12,16h-6l12,-16",
            "M56,66h18v4h-18z",
        )
        val TERMUX_NOTIFICATION_PATHS = listOf(
            "M5,4H2L8,12L2,20H5L11,12L5,4Z",
            "M13,18H22V20H13V18Z",
        )
    }
}
