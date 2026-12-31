package terminal.emulator.ui

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.addPathNodes
import androidx.compose.ui.unit.dp

/**
 * material-icons-core 未收录的两个 Material 图标。
 *
 * 上游 material-icons-extended 已停止更新且体积巨大，仅为了 2 个图标不保留该依赖；
 * 路径取自 Material Icons（Apache 2.0），与 core 图标同尺寸、同 tint 语义。
 */
internal object LocalMaterialIcons {
    val Keyboard: ImageVector =
        materialIcon(
            name = "Keyboard",
            pathData =
            "M20,5H4c-1.1,0 -1.99,0.9 -1.99,2L2,17c0,1.1 0.9,2 2,2h16c1.1,0 2,-0.9 2,-2V7c0,-1.1 " +
                "-0.9,-2 -2,-2zM11,8h2v2h-2V8zM11,11h2v2h-2v-2zM8,8h2v2H8V8zM8,11h2v2H8v-2z" +
                "M7,13H5v-2h2v2zM7,10H5V8h2v2zM16,17H8v-2h8v2zM16,13h-2v-2h2v2z" +
                "M16,10h-2V8h2v2zM19,13h-2v-2h2v2zM19,10h-2V8h2v2z",
        )

    val VerticalAlignBottom: ImageVector =
        materialIcon(
            name = "VerticalAlignBottom",
            pathData = "M16,13h-3V3h-2v10H8l4,4 4,-4zM4,19v2h16v-2H4z",
        )
}

private fun materialIcon(name: String, pathData: String): ImageVector = ImageVector.Builder(
    name = name,
    defaultWidth = 24.dp,
    defaultHeight = 24.dp,
    viewportWidth = 24f,
    viewportHeight = 24f,
).addPath(
    pathData = addPathNodes(pathData),
    fill = SolidColor(Color.Black),
).build()
