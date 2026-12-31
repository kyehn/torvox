package terminal.emulator.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.selection.selectable
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlinx.collections.immutable.ImmutableList
import terminal.emulator.R
import terminal.emulator.runtime.ThemeRepository
import terminal.emulator.theme.AppThemeMode
import terminal.emulator.theme.TerminalTheme
import terminal.emulator.theme.TerminalThemeMode

/** 软件主题（日间/夜间/跟随系统）：ComposePreference 单选行，当前值作摘要。 */
@Composable
internal fun AppThemeSection(appThemeMode: String, onAppThemeModeSelected: (String) -> Unit) {
    val options =
        listOf(
            AppThemeMode.DAY to stringResource(R.string.day),
            AppThemeMode.NIGHT to stringResource(R.string.night),
            AppThemeMode.FOLLOW_SYSTEM to stringResource(R.string.follow_system),
        )
    SettingsListRow(
        title = stringResource(R.string.software_theme),
        options = options,
        selectedKey = appThemeMode,
        onSelected = onAppThemeModeSelected,
        modifier = Modifier.testTag("AppThemeSelector"),
        optionTestTagPrefix = "AppTheme_",
    )
}

/** 终端主题分区：日夜切换开关与主题预览列表。 */
@Composable
internal fun TerminalThemeSection(
    themeMode: String,
    dayThemeName: String,
    nightThemeName: String,
    themeName: String,
    onThemeModeSelected: (String) -> Unit,
    onDayThemeSelected: (String) -> Unit,
    onNightThemeSelected: (String) -> Unit,
    onFixedThemeSelected: (String) -> Unit,
) {
    // 主题单源在 Rust 侧，经仓库取回；自定义主题为禁止实现。取进程内缓存而非
    // `remember`：本组合在 LazyColumn 列表项内，滚出再滚回会重跑整轮 JNI。
    val allThemes = ThemeRepository.allCached

    Column {
        SettingsSectionHeader(stringResource(R.string.theme), subheading = true)
        Column(modifier = Modifier.testTag("TerminalThemeModeSelector")) {
            SettingsSwitchRow(
                title = stringResource(R.string.day_night_switch),
                checked = TerminalThemeMode.normalize(themeMode) == TerminalThemeMode.DAY_NIGHT,
                onCheckedChange = { checked ->
                    onThemeModeSelected(if (checked) TerminalThemeMode.DAY_NIGHT else TerminalThemeMode.FIXED)
                },
                modifier = Modifier.testTag("TerminalThemeDayNightSwitch"),
            )
        }
        Spacer(modifier = Modifier.height(2.dp))
        if (TerminalThemeMode.normalize(themeMode) == TerminalThemeMode.DAY_NIGHT) {
            Column(
                modifier = Modifier.testTag("DayNightThemeSection"),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                ThemeSelector(
                    label = stringResource(R.string.day_theme),
                    selectedTheme = dayThemeName,
                    themes = allThemes,
                    onThemeSelected = { onDayThemeSelected(it) },
                )
                ThemeSelector(
                    label = stringResource(R.string.night_theme),
                    selectedTheme = nightThemeName,
                    themes = allThemes,
                    onThemeSelected = { onNightThemeSelected(it) },
                )
            }
        } else {
            ThemeSelector(
                label = "",
                selectedTheme = themeName,
                themes = allThemes,
                onThemeSelected = { onFixedThemeSelected(it) },
            )
        }
        Spacer(modifier = Modifier.height(4.dp))
    }
}

@Composable
private fun ThemeSelector(
    label: String,
    selectedTheme: String,
    themes: ImmutableList<TerminalTheme>,
    onThemeSelected: (String) -> Unit,
) {
    val isSmallScreen = rememberIsSmallScreen()
    val itemWidth = if (isSmallScreen) 80.dp else 88.dp
    // 每个主题名称的可用区域必须等高：按最长名称在本项宽度下测出的高度铺到每一项，
    // 名称换行不会让横向滚动中的列表高度变化，下方控件也不会被顶动。
    // 名称区是选中态用 SemiBold，且占据项全宽（不再预留左右内边距），必须按最宽样式和
    // 实际可用宽度测量，否则最长名称在选中或窄屏换行后会超出预留高度。
    val nameStyle = MaterialTheme.typography.labelSmall.copy(fontWeight = FontWeight.SemiBold)
    val textMeasurer = rememberTextMeasurer()
    val density = LocalDensity.current
    val nameAreaHeight =
        remember(themes, itemWidth, nameStyle, density) {
            val actualTextWidth = itemWidth
            val maxWidthPx = with(density) { actualTextWidth.roundToPx() }
            with(density) {
                themes
                    .maxOf { theme ->
                        textMeasurer.measure(
                            text = theme.name,
                            style = nameStyle,
                            constraints = Constraints(maxWidth = maxWidthPx),
                        ).size.height
                    }.toDp()
            }
        }
    Column(modifier = Modifier.testTag("ThemeSelector")) {
        if (label.isNotEmpty()) {
            Text(
                text = label,
                style = MaterialTheme.typography.labelMedium,
                fontWeight = FontWeight.SemiBold,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(horizontal = 16.dp, vertical = 2.dp),
            )
        }
        LazyRow(
            modifier = Modifier.testTag("ThemeList"),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            contentPadding = PaddingValues(horizontal = 16.dp),
        ) {
            items(themes, key = { it.name }) { theme ->
                ThemePreview(
                    theme = theme,
                    // `selectedTheme` 始终是主题名；此处只做字符串相等比较，
                    // 绝不要回退成默认主题——否则选中任一未知主题时
                    // 都会高亮默认那张卡片。
                    isSelected = theme.name == selectedTheme,
                    onClick = { onThemeSelected(theme.name) },
                    itemWidth = itemWidth,
                    nameAreaHeight = nameAreaHeight,
                    isSmallScreen = isSmallScreen,
                )
            }
        }
    }
}

@Composable
internal fun ThemePreview(
    theme: TerminalTheme,
    isSelected: Boolean,
    onClick: () -> Unit,
    itemWidth: Dp = 88.dp,
    nameAreaHeight: Dp = 32.dp,
    isSmallScreen: Boolean = false,
) {
    // 预览框是缩小的终端窗口：主题背景上放前景示例与 ANSI 色段，
    // 一眼能看出实际对比度，而不是一排色点。
    val previewHeight = if (isSmallScreen) 48.dp else 54.dp
    Column(
        horizontalAlignment = Alignment.CenterHorizontally,
        modifier =
        Modifier
            .testTag("theme_preview_${theme.name}")
            .width(itemWidth)
            .clip(MaterialTheme.shapes.medium)
            .background(
                if (isSelected) {
                    MaterialTheme.colorScheme.primaryContainer
                } else {
                    Color.Transparent
                },
            )
            .selectable(selected = isSelected, role = Role.RadioButton, onClick = onClick)
            .padding(6.dp)
    ) {
        Column(
            modifier =
            Modifier
                .fillMaxWidth()
                .height(previewHeight)
                .clip(MaterialTheme.shapes.small)
                .background(Color(theme.background))
                .testTag("theme_preview_frame_${theme.name}")
                .padding(horizontal = 7.dp, vertical = 6.dp),
            verticalArrangement = Arrangement.SpaceBetween,
        ) {
            Text(
                text = "$ ls",
                color = Color(theme.foreground),
                style = MaterialTheme.typography.labelSmall,
                maxLines = 1,
            )
            Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(3.dp)) {
                theme.ansi.take(6).forEach { color ->
                    Box(
                        modifier =
                        Modifier
                            .weight(1f)
                            .height(5.dp)
                            .clip(MaterialTheme.shapes.extraSmall)
                            .background(Color(color)),
                    )
                }
            }
            Box(
                modifier =
                Modifier
                    .width(7.dp)
                    .height(10.dp)
                    .background(Color(theme.foreground)),
            )
        }
        Spacer(modifier = Modifier.height(4.dp))
        // 主题名位于预览框下方，长名称必须完整可读（DESIGN 终端主题节），不截断。
        Box(
            modifier = Modifier.fillMaxWidth().height(nameAreaHeight),
            contentAlignment = Alignment.TopCenter,
        ) {
            Text(
                text = theme.name,
                style = MaterialTheme.typography.labelSmall,
                fontWeight = if (isSelected) FontWeight.SemiBold else FontWeight.Normal,
                color =
                if (isSelected) {
                    MaterialTheme.colorScheme.onPrimaryContainer
                } else {
                    MaterialTheme.colorScheme.onSurfaceVariant
                },
                textAlign = TextAlign.Center,
                modifier = Modifier.fillMaxWidth(),
            )
        }
    }
}
