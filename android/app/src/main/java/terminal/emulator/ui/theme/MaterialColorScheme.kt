package terminal.emulator.ui.theme

import androidx.compose.material3.ColorScheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.ui.platform.LocalContext
import terminal.emulator.theme.AppThemeMode
import terminal.emulator.theme.resolveAppDarkMode

/**
 * 由应用主题模式设置解析 Material 3 配色方案。
 *
 * 动态取色仅在跟随系统时生效（平台只在系统深浅色下给出动态色板）。
 * 深色裁决复用 [resolveAppDarkMode]，调用方不必自己算一遍再传进来。
 */
@Composable
@ReadOnlyComposable
fun resolveMaterialColorScheme(appThemeMode: String, systemDark: Boolean): ColorScheme {
    val context = LocalContext.current
    val mode = AppThemeMode.normalize(appThemeMode)
    val dark = resolveAppDarkMode(mode, systemDark)
    return when {
        mode == AppThemeMode.FOLLOW_SYSTEM ->
            if (dark) dynamicDarkColorScheme(context) else dynamicLightColorScheme(context)

        dark -> darkColorScheme()

        else -> lightColorScheme()
    }
}
