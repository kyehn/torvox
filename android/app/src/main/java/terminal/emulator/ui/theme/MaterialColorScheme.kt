package terminal.emulator.ui.theme

import androidx.compose.material3.ColorScheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.ui.graphics.Color
import terminal.emulator.theme.AppThemeMode
import terminal.emulator.theme.resolveAppDarkMode

/**
 * 固定中性配色：不取壁纸色，界面颜色不随壁纸变化，与黑白图标和终端主题保持一致。
 *
 * 全部 `surfaceContainer*` 压成同一档容器色，界面只有底色与容器色两层；
 * 层级靠字重、间距与选中态表达，不靠五档明度差。强调色只用于选中、焦点与危险。
 */
private val LightColorScheme =
    lightColorScheme(
        primary = Color(0xFF0B6E4F),
        onPrimary = Color(0xFFFFFFFF),
        primaryContainer = Color(0xFFD9EDE3),
        onPrimaryContainer = Color(0xFF073B2A),
        secondary = Color(0xFF4A5560),
        onSecondary = Color(0xFFFFFFFF),
        secondaryContainer = Color(0xFFE3E7EA),
        onSecondaryContainer = Color(0xFF1B2229),
        tertiary = Color(0xFF0B6E4F),
        onTertiary = Color(0xFFFFFFFF),
        tertiaryContainer = Color(0xFFD9EDE3),
        onTertiaryContainer = Color(0xFF073B2A),
        error = Color(0xFFB3261E),
        onError = Color(0xFFFFFFFF),
        errorContainer = Color(0xFFF9DEDC),
        onErrorContainer = Color(0xFF410E0B),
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

private val DarkColorScheme =
    darkColorScheme(
        primary = Color(0xFF7FD1AE),
        onPrimary = Color(0xFF06301F),
        primaryContainer = Color(0xFF17402E),
        onPrimaryContainer = Color(0xFFC9EDDC),
        secondary = Color(0xFFB9C2CB),
        onSecondary = Color(0xFF232A31),
        secondaryContainer = Color(0xFF2A3138),
        onSecondaryContainer = Color(0xFFDCE3E9),
        tertiary = Color(0xFF7FD1AE),
        onTertiary = Color(0xFF06301F),
        tertiaryContainer = Color(0xFF17402E),
        onTertiaryContainer = Color(0xFFC9EDDC),
        error = Color(0xFFF2B8B5),
        onError = Color(0xFF601410),
        errorContainer = Color(0xFF8C1D18),
        onErrorContainer = Color(0xFFF9DEDC),
        background = Color(0xFF101214),
        onBackground = Color(0xFFF2F3F4),
        surface = Color(0xFF101214),
        onSurface = Color(0xFFF2F3F4),
        surfaceVariant = Color(0xFF1A1D20),
        onSurfaceVariant = Color(0xFFAEB4BA),
        outline = Color(0xFF6E757C),
        outlineVariant = Color(0xFF34383D),
        surfaceContainerLowest = Color(0xFF1A1D20),
        surfaceContainerLow = Color(0xFF1A1D20),
        surfaceContainer = Color(0xFF1A1D20),
        surfaceContainerHigh = Color(0xFF1A1D20),
        surfaceContainerHighest = Color(0xFF1A1D20),
        surfaceDim = Color(0xFF101214),
        surfaceBright = Color(0xFF1A1D20),
    )

/** 由应用主题模式解析配色方案；深浅只由 [resolveAppDarkMode] 决定。 */
@Composable
@ReadOnlyComposable
fun resolveMaterialColorScheme(appThemeMode: String, systemDark: Boolean): ColorScheme {
    val dark = resolveAppDarkMode(AppThemeMode.normalize(appThemeMode), systemDark)
    return if (dark) DarkColorScheme else LightColorScheme
}
