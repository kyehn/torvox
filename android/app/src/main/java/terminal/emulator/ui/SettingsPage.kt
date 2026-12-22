package terminal.emulator.ui

import androidx.annotation.StringRes
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.DarkMode
import androidx.compose.material.icons.filled.Download
import androidx.compose.material.icons.filled.Palette
import androidx.compose.material.icons.filled.Terminal
import androidx.compose.ui.graphics.vector.ImageVector
import terminal.emulator.R

/**
 * 设置总览里的分类页：标题、摘要、行标签与前置图标。
 *
 * 摘要不是装饰：`settings-ui` 要求总览分类项带摘要，否则四个分类看起来一样，
 * 用户只能逐个点开才知道内容。
 */
internal enum class SettingsPage(
    @param:StringRes val titleRes: Int,
    @param:StringRes val summaryRes: Int,
    val rowTag: String,
    val icon: ImageVector,
) {
    APPEARANCE(R.string.appearance, R.string.appearance_summary, "SettingsRow_Appearance", Icons.Default.Palette),
    THEME(R.string.theme_settings, R.string.theme_summary, "SettingsRow_Theme", Icons.Default.DarkMode),
    TERMINAL(R.string.terminal, R.string.terminal_summary, "SettingsRow_Terminal", Icons.Default.Terminal),
    BOOTSTRAP(R.string.bootstrap, R.string.bootstrap_summary, "SettingsRow_Bootstrap", Icons.Default.Download),
}
