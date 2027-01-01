package terminal.emulator.ui.theme

import androidx.compose.material3.ColorScheme
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.MaterialExpressiveTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.MotionScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance

/**
 * Material 3 Expressive 令牌子集：只取 expressive 形状与动效方案，配色仍是
 * 系统动态配色（见 [resolveMaterialColorScheme]），不引入 expressive 默认配色，
 * 也不改字体排印——终端界面以可读性优先，形状与动效是可安全采用的部分。
 */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
fun TerminalExpressiveTheme(colorScheme: ColorScheme, content: @Composable () -> Unit) {
    MaterialExpressiveTheme(
        colorScheme = colorScheme,
        motionScheme = MotionScheme.expressive(),
        content = content,
    )
}

/**
 * 警告色：M3 配色方案没有警告 / 成功令牌，故按当前表面明暗取固定色相。
 *
 * 明暗判据用表面亮度而非系统深色标志：软件主题可强制日间 / 夜间，
 * 与系统标志不一致时以实际呈现的表面为准。
 */
@Composable
fun warningColor(): Color =
    if (MaterialTheme.colorScheme.surface.luminance() < DARK_SURFACE_LUMINANCE) {
        Color(0xFFFFB74D)
    } else {
        Color(0xFFB26A00)
    }

/** 成功色：口径同 [warningColor]。 */
@Composable
fun successColor(): Color =
    if (MaterialTheme.colorScheme.surface.luminance() < DARK_SURFACE_LUMINANCE) {
        Color(0xFF81C784)
    } else {
        Color(0xFF2E7D32)
    }

/** 表面亮度低于此值视为深色表面（相对亮度 0..1）。 */
private const val DARK_SURFACE_LUMINANCE = 0.5f
