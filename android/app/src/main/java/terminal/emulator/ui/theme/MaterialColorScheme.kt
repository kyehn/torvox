package terminal.emulator.ui.theme

import androidx.compose.material3.ColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.ui.platform.LocalContext
import terminal.emulator.theme.AppThemeMode
import terminal.emulator.theme.resolveAppDarkMode

/** 完整采用系统动态配色（Material You），深浅只由 [resolveAppDarkMode] 决定。 */
@Composable
@ReadOnlyComposable
fun resolveMaterialColorScheme(appThemeMode: String, systemDark: Boolean): ColorScheme {
    val context = LocalContext.current
    val dark = resolveAppDarkMode(AppThemeMode.normalize(appThemeMode), systemDark)
    return if (dark) dynamicDarkColorScheme(context) else dynamicLightColorScheme(context)
}
