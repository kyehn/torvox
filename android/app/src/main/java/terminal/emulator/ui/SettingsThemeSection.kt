package terminal.emulator.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import kotlinx.collections.immutable.ImmutableList
import terminal.emulator.R
import terminal.emulator.runtime.ThemeRepository
import terminal.emulator.theme.AppThemeMode
import terminal.emulator.theme.TerminalTheme
import terminal.emulator.theme.TerminalThemeMode

/** 软件主题（日间/夜间/跟随系统）：当前值作为摘要，点开单选对话框设置。 */
@Composable
internal fun AppThemeSection(appThemeMode: String, onAppThemeModeSelected: (String) -> Unit) {
    var showDialog by rememberSaveable { mutableStateOf(false) }
    val options =
        listOf(
            AppThemeMode.DAY to stringResource(R.string.day),
            AppThemeMode.NIGHT to stringResource(R.string.night),
            AppThemeMode.FOLLOW_SYSTEM to stringResource(R.string.follow_system),
        )
    val currentLabel = options.firstOrNull { it.first == appThemeMode }?.second ?: options.last().second

    SettingsNavigationRow(
        title = stringResource(R.string.software_theme),
        supportingText = currentLabel,
        onClick = { showDialog = true },
        modifier = Modifier.testTag("AppThemeSelector"),
    )

    if (showDialog) {
        SettingsSingleChoiceDialog(
            title = stringResource(R.string.software_theme),
            options = options,
            selectedKey = appThemeMode,
            onSelected = { mode ->
                onAppThemeModeSelected(mode)
                showDialog = false
            },
            onDismiss = { showDialog = false },
            testTag = "AppThemeDialog",
            optionTestTagPrefix = "AppTheme_",
        )
    }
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
        SettingsSectionHeader(stringResource(R.string.theme))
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
        Spacer(modifier = Modifier.height(4.dp))
        if (TerminalThemeMode.normalize(themeMode) == TerminalThemeMode.DAY_NIGHT) {
            Column(
                modifier = Modifier.testTag("DayNightThemeSection"),
                verticalArrangement = Arrangement.spacedBy(8.dp),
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
        Spacer(modifier = Modifier.height(12.dp))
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
    Column(modifier = Modifier.testTag("ThemeSelector")) {
        if (label.isNotEmpty()) {
            Text(
                text = label,
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(horizontal = 16.dp),
            )
            Spacer(modifier = Modifier.height(4.dp))
        }
        LazyRow(
            modifier = Modifier.testTag("ThemeList"),
            horizontalArrangement = Arrangement.spacedBy(if (isSmallScreen) 6.dp else 8.dp),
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
    isSmallScreen: Boolean = false,
) {
    val previewWidth = if (isSmallScreen) 72.dp else 88.dp
    val previewHeight = if (isSmallScreen) 24.dp else 28.dp
    val dotSize = if (isSmallScreen) 6.dp else 8.dp
    val padding = if (isSmallScreen) 4.dp else 6.dp
    val previewShape = RoundedCornerShape(8.dp)
    Column(
        horizontalAlignment = Alignment.CenterHorizontally,
        modifier =
        Modifier
            .testTag("theme_preview_${theme.name}")
            .width(previewWidth)
            .heightIn(min = 48.dp)
            .selectable(selected = isSelected, role = Role.RadioButton, onClick = onClick),
    ) {
        val previewBackground = Color(theme.background)
        Box(
            modifier =
            Modifier
                .fillMaxWidth()
                .height(previewHeight)
                .clip(previewShape)
                .background(previewBackground)
                .border(
                    width = if (isSelected) 2.dp else 1.dp,
                    color =
                    if (isSelected) {
                        MaterialTheme.colorScheme.primary
                    } else {
                        MaterialTheme.colorScheme.outlineVariant
                    },
                    shape = previewShape,
                )
                .testTag("theme_preview_frame_${theme.name}"),
        ) {
            Row(
                modifier = Modifier.padding(padding),
                horizontalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                theme.ansi.take(8).forEach { color ->
                    Box(modifier = Modifier.size(dotSize).clip(RoundedCornerShape(2.dp)).background(Color(color)))
                }
            }
            if (isSelected) {
                // 选中指示必须一眼可辨：仅边框变色在深色预览底上不够明显，
                // 内部叠加遮罩并加对勾徽标，由语义给出选中描述。
                Box(
                    modifier =
                    Modifier
                        .matchParentSize()
                        .background(MaterialTheme.colorScheme.scrim.copy(alpha = 0.32f)),
                )
                Box(
                    modifier =
                    Modifier
                        .align(Alignment.TopEnd)
                        .padding(2.dp)
                        .size(16.dp)
                        .clip(CircleShape)
                        .background(MaterialTheme.colorScheme.primary)
                        .testTag("theme_preview_check_${theme.name}"),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        imageVector = Icons.Default.Check,
                        contentDescription = stringResource(R.string.theme_selected),
                        tint = MaterialTheme.colorScheme.onPrimary,
                        modifier = Modifier.size(12.dp),
                    )
                }
            }
        }
        Spacer(modifier = Modifier.height(4.dp))
        // 主题名位于预览框下方，长名称必须完整可读（DESIGN 终端主题节），不截断。
        Text(
            text = theme.name,
            style = MaterialTheme.typography.labelSmall,
            color =
            if (isSelected) {
                MaterialTheme.colorScheme.onSurface
            } else {
                MaterialTheme.colorScheme.onSurfaceVariant
            },
            textAlign = TextAlign.Center,
            modifier = Modifier.fillMaxWidth(),
        )
    }
}
