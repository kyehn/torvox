package terminal.emulator.ui.theme

import androidx.compose.material3.ColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.ui.platform.LocalContext
import terminal.emulator.theme.AppThemeMode
import terminal.emulator.theme.resolveAppDarkMode

/**
 * 由应用主题模式解析 Material 3 配色方案。
 *
 * minSdk 为 31，动态取色（Material You）在全部受支持设备上可用：无论「跟随系统」
 * 还是显式日间/夜间，都取壁纸派生的同一套色板，深浅只由 [resolveAppDarkMode] 决定。
 * 显式模式只强制明暗，不丢弃用户的壁纸配色。
 */
@Composable
@ReadOnlyComposable
fun resolveMaterialColorScheme(appThemeMode: String, systemDark: Boolean): ColorScheme {
    val context = LocalContext.current
    val dark = resolveAppDarkMode(AppThemeMode.normalize(appThemeMode), systemDark)
    return if (dark) dynamicDarkColorScheme(context) else dynamicLightColorScheme(context)
}
