package terminal.emulator

import android.app.Application
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Path
import androidx.core.graphics.PathParser
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.w3c.dom.Document
import org.w3c.dom.Element
import java.io.File
import javax.xml.parsers.DocumentBuilderFactory
import kotlin.math.hypot

/**
 * nix 变种的启动屏几何与名称覆盖。
 *
 * 变种没有自己的单元测试任务（只有 debug 变种跑单测），但源集里的资源是普通文件：
 * 这里直接按 nix 源集的文件渲染并按同一几何判据断言，补上 `SplashIconRobolectricTest`
 * 在变种下覆盖不到的部分（该测试只跑 debug 变种，看到的是主包资源）。
 */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w360dp-h640dp-160dpi")
class NixVariantSplashTest {
    private val application: Application = ApplicationProvider.getApplicationContext()

    /** Gradle 单测的工作目录是模块目录（android/app）。 */
    private val nixRes = File("src/nix/res")

    private fun parse(file: File): Document = DocumentBuilderFactory.newInstance().newDocumentBuilder().parse(file)

    private fun androidAttribute(element: Element, name: String): String? {
        val namespaced = element.getAttributeNS("http://schemas.android.com/apk/res/android", name)
        return namespaced.ifEmpty { element.getAttribute("android:$name") }.ifEmpty { null }
    }

    @Test
    fun `the splash wraps the Nix icon at a size inside the mask band`() {
        val frame = parse(File(nixRes, "drawable/splash_frame.xml"))
        val item = (frame.getElementsByTagName("item").item(0) as Element)
        assertEquals(
            "启动屏必须与变种的桌面图标同源",
            "@drawable/ic_foreground_nix",
            androidAttribute(item, "drawable"),
        )
        val wrapperDp = requireNotNull(androidAttribute(item, "width")).removeSuffix("dp").toFloat()
        assertEquals(
            "包装必须是正方形的固定尺寸",
            wrapperDp,
            requireNotNull(androidAttribute(item, "height")).removeSuffix("dp").toFloat(),
            0f,
        )

        // 变种的图标文件是自包含矢量：逐个 path 画到启动单元上（不依赖资源表里
        // 有没有这个 drawable——debug 变种看不到 nix 源集）。
        val iconFile = File(nixRes, "drawable/ic_foreground_nix.xml")
        val icon = parse(iconFile).documentElement
        val viewport =
            requireNotNull(androidAttribute(icon, "viewportWidth")).toFloat()
        val cell = Bitmap.createBitmap(SPLASH_CELL_DP, SPLASH_CELL_DP, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(cell)
        val paint = Paint().apply {
            color = Color.WHITE
            style = Paint.Style.FILL
            isAntiAlias = true
        }
        val size = wrapperDp
        val origin = (SPLASH_CELL_DP - size) / 2f
        canvas.save()
        canvas.translate(origin, origin)
        canvas.scale(size / viewport, size / viewport)
        val paths = icon.getElementsByTagName("path")
        for (index in 0 until paths.length) {
            val element = paths.item(index) as Element
            val path =
                PathParser.createPathFromPathData(
                    requireNotNull(androidAttribute(element, "pathData")),
                )
            if (androidAttribute(element, "fillType") == "evenOdd") {
                path.fillType = Path.FillType.EVEN_ODD
            }
            canvas.drawPath(path, paint)
        }
        canvas.restore()

        val ratio = inkRadius(cell) / MASK_RADIUS_DP
        assertTrue(
            "墨迹半径必须落在蒙版安全半径的 40%..65%，实际 $ratio",
            ratio in MIN_RATIO..MAX_RATIO,
        )
    }

    @Test
    fun `every translated app name is overridden for the Nix variant`() {
        val mainLocales = appNameOverrides(File("src/main/res"))
        val nixLocales = appNameOverrides(nixRes)
        assertEquals("默认值必须覆盖", "Nix", nixLocales[""])
        for ((locale, name) in mainLocales) {
            if (locale in nixLocales) continue
            assertEquals(
                "主包在 $locale 下把应用名改成了 $name，变种必须有同名覆盖，否则共存图标无法区分",
                "Nix",
                name,
            )
        }
    }

    /** `values-<locale>/strings.xml` 里的 `app_name`：locale → 取值（默认 values 为 ""）。 */
    private fun appNameOverrides(resDir: File): Map<String, String> {
        val overrides = mutableMapOf<String, String>()
        for (directory in resDir.listFiles().orEmpty()) {
            if (!directory.isDirectory || !directory.name.startsWith("values")) continue
            val strings = File(directory, "strings.xml")
            if (!strings.isFile) continue
            val elements = parse(strings).getElementsByTagName("string")
            for (index in 0 until elements.length) {
                val element = elements.item(index) as Element
                if (element.getAttribute("name") == "app_name") {
                    overrides[directory.name.removePrefix("values").removePrefix("-")] = element.textContent
                }
            }
        }
        return overrides
    }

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

    private companion object {
        const val SPLASH_CELL_DP = 192
        const val VIEWPORT_UNITS = 108f
        const val MASK_RADIUS_DP: Float = SPLASH_CELL_DP * 50f / VIEWPORT_UNITS
        const val MIN_RATIO = 0.40f
        const val MAX_RATIO = 0.65f
        const val ALPHA_FLOOR = 8
    }
}
