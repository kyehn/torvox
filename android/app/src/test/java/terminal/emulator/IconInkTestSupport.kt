package terminal.emulator

import android.graphics.Bitmap
import kotlin.math.hypot

internal const val SPLASH_CELL_DP = 192
internal const val ICON_VIEWPORT_UNITS = 108f
internal const val ICON_MASK_RADIUS_DP: Float = SPLASH_CELL_DP * 50f / ICON_VIEWPORT_UNITS

/** 不透明像素到图像中心的最大半径，用于核对图标墨迹是否落在蒙版安全区内。 */
internal fun iconInkRadius(bitmap: Bitmap, alphaFloor: Int): Float {
    val centerX = (bitmap.width - 1) / 2f
    val centerY = (bitmap.height - 1) / 2f
    var maxRadius = 0f
    for (pixelY in 0 until bitmap.height) {
        for (pixelX in 0 until bitmap.width) {
            if ((bitmap.getPixel(pixelX, pixelY) ushr 24) < alphaFloor) continue
            val distance = hypot(pixelX + 0.5f - centerX, pixelY + 0.5f - centerY)
            if (distance > maxRadius) maxRadius = distance
        }
    }
    return maxRadius
}
