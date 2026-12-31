package terminal.emulator.ui.theme

import androidx.compose.material3.ColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import terminal.emulator.theme.AppThemeMode
import terminal.emulator.theme.resolveAppDarkMode

/**
 * 强调色取自系统（动态取色），表面保持中性两层：底色与容器色。
 *
 * 层级靠字重、间距与选中态表达，不靠五档明度差；强调色只用于
 * 选中、焦点与危险操作。深浅只由 [resolveAppDarkMode] 决定。
 */
@Composable
@ReadOnlyComposable
fun resolveMaterialColorScheme(appThemeMode: String, systemDark: Boolean): ColorScheme {
    val context = LocalContext.current
    val dark = resolveAppDarkMode(AppThemeMode.normalize(appThemeMode), systemDark)
    return if (dark) {
        dynamicDarkColorScheme(context).copy(
            background = Color(0xFF101214),
            onBackground = Color(0xFFF2F3F4),
            surface = Color(0xFF101214),
            onSurface = Color(0xFFF2F3F4),
            surfaceVariant = Color(0xFF1C1F22),
            onSurfaceVariant = Color(0xFFB4BAC0),
            outline = Color(0xFF767E86),
            outlineVariant = Color(0xFF363B40),
            surfaceContainerLowest = Color(0xFF1C1F22),
            surfaceContainerLow = Color(0xFF1C1F22),
            surfaceContainer = Color(0xFF1C1F22),
            surfaceContainerHigh = Color(0xFF1C1F22),
            surfaceContainerHighest = Color(0xFF1C1F22),
            surfaceDim = Color(0xFF101214),
            surfaceBright = Color(0xFF1C1F22),
        )
    } else {
        dynamicLightColorScheme(context).copy(
            background = Color(0xFFFAFAF8),
            onBackground = Color(0xFF16181A),
            surface = Color(0xFFFAFAF8),
            onSurface = Color(0xFF16181A),
            surfaceVariant = Color(0xFFF0F0EC),
            onSurfaceVariant = Color(0xFF4E545A),
            outline = Color(0xFF8A9096),
            outlineVariant = Color(0xFFD8DBD6),
            surfaceContainerLowest = Color(0xFFF0F0EC),
            surfaceContainerLow = Color(0xFFF0F0EC),
            surfaceContainer = Color(0xFFF0F0EC),
            surfaceContainerHigh = Color(0xFFF0F0EC),
            surfaceContainerHighest = Color(0xFFF0F0EC),
            surfaceDim = Color(0xFFF0F0EC),
            surfaceBright = Color(0xFFFAFAF8),
        )
    }
}
