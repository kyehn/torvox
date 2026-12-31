package terminal.emulator.ui

// 设置界面的共享构件：基于 ComposePreference 的统一偏好行、分区标题、滑块行与单选对话框。

import android.annotation.SuppressLint
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.selection.selectable
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.RadioButton
import androidx.compose.material3.RadioButtonDefaults
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberSliderState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import me.zhanghai.compose.preference.Preference
import me.zhanghai.compose.preference.PreferenceCategory
import me.zhanghai.compose.preference.ProvidePreferenceTheme
import me.zhanghai.compose.preference.SwitchPreference
import me.zhanghai.compose.preference.preferenceTheme
import terminal.emulator.R
import terminal.emulator.bridge.CjkState
import terminal.emulator.bridge.FontInfo
import java.util.Locale

/** 设置界面进入紧凑模式的屏幕宽度阈值。 */
val SMALL_SCREEN_WIDTH_DP = 400.dp

/** 便捷方法：当前屏幕是否偏窄（紧凑布局）。 */
@Composable
@ReadOnlyComposable
fun rememberIsSmallScreen(): Boolean {
    val screenWidthDp =
        with(LocalDensity.current) {
            LocalWindowInfo.current.containerSize.width
                .toDp()
        }
    return screenWidthDp < SMALL_SCREEN_WIDTH_DP
}

/** 统一的 ComposePreference 主题：扁平列表、克制的留白与标准 Material 排版。 */
@Composable
internal fun SettingsPreferenceTheme(content: @Composable () -> Unit) {
    ProvidePreferenceTheme(
        theme =
        preferenceTheme(
            categoryPadding = PaddingValues(start = 16.dp, top = 24.dp, end = 16.dp, bottom = 8.dp),
            categoryColor = MaterialTheme.colorScheme.primary,
            categoryTextStyle = MaterialTheme.typography.titleSmall,
            padding = PaddingValues(horizontal = 16.dp, vertical = 12.dp),
            horizontalSpacing = 8.dp,
            verticalSpacing = 4.dp,
            iconContainerMinWidth = 32.dp,
            titleColor = MaterialTheme.colorScheme.onSurface,
            titleTextStyle = MaterialTheme.typography.bodyLarge.copy(fontWeight = FontWeight.Medium),
            summaryColor = MaterialTheme.colorScheme.onSurfaceVariant,
            summaryTextStyle = MaterialTheme.typography.bodySmall,
            dividerHeight = 8.dp,
        ),
        content = content,
    )
}

/**
 * 设置分区标题；同一分区内的子标题用 [subheading] 区分层级。
 *
 * 使用 ComposePreference 的 [PreferenceCategory] 统一分区间距与排版。
 */
@Composable
internal fun SettingsSectionHeader(title: String, modifier: Modifier = Modifier, subheading: Boolean = false) {
    SettingsPreferenceTheme {
        PreferenceCategory(
            title = {
                Text(
                    text = title,
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.SemiBold,
                    color =
                    if (subheading) {
                        MaterialTheme.colorScheme.onSurfaceVariant
                    } else {
                        MaterialTheme.colorScheme.primary
                    },
                )
            },
            modifier = modifier.fillMaxWidth(),
        )
    }
}

/** 设置分区：扁平纵向列表，分组只靠留白与标题表达，不套卡片或分隔线。 */
@Composable
internal fun SettingsSection(content: @Composable ColumnScope.() -> Unit) {
    Column(modifier = Modifier.fillMaxWidth()) {
        content()
    }
}

/**
 * 滑块行：标题 + 格式化数值 + 带刻度的滑块，与原版一致。
 * [enabled] 为假时滑块置灰且忽略改动。
 * lint 按函数名标记弃用，实际调用的 SliderState 重载并未弃用（Kotlin 编译器无告警）。
 */
@Composable
@SuppressLint("DeprecatedCall")
fun SettingsSliderRow(
    title: String,
    value: Float,
    valueRange: ClosedFloatingPointRange<Float>,
    steps: Int,
    onValueChange: (Float) -> Unit,
    modifier: Modifier = Modifier,
    valueFormatter: (Float) -> String = { "%.0f".format(Locale.US, it) },
    enabled: Boolean = true,
    onValueChangeFinished: () -> Unit = {},
) {
    SettingsPreferenceTheme {
        Column(modifier = modifier.fillMaxWidth()) {
            Preference(
                title = {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = title,
                            style = MaterialTheme.typography.bodyLarge,
                            color =
                            MaterialTheme.colorScheme.onSurface.copy(alpha = if (enabled) 1f else 0.38f),
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f, fill = false),
                        )
                        Spacer(modifier = Modifier.width(8.dp))
                        Text(
                            text = valueFormatter(value),
                            style = MaterialTheme.typography.labelLarge,
                            fontWeight = FontWeight.SemiBold,
                            color =
                            if (enabled) {
                                MaterialTheme.colorScheme.primary
                            } else {
                                MaterialTheme.colorScheme.onSurface.copy(alpha = 0.38f)
                            },
                        )
                    }
                },
                enabled = enabled,
            )
            // 新版 Material3 的滑块以状态承载刻度与区间：外部值（拖动结果、设置改写）
            // 必须写回状态，否则拇指停在旧值。区间或步数变化时重建状态。
            val sliderState =
                key(valueRange, steps) {
                    rememberSliderState(value = value, steps = steps, trackRange = valueRange)
                }
            LaunchedEffect(value) { sliderState.value = value }
            Slider(
                sliderState,
                onValueChange = { newValue: Float ->
                    if (enabled) {
                        sliderState.value = newValue
                        onValueChange(newValue)
                    }
                },
                onValueChangeFinished = { if (enabled) onValueChangeFinished() },
                enabled = enabled,
                modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
                colors =
                SliderDefaults.colors(
                    thumbColor = MaterialTheme.colorScheme.primary,
                    activeTrackColor = MaterialTheme.colorScheme.primary,
                    inactiveTrackColor = MaterialTheme.colorScheme.surfaceContainerHighest,
                ),
            )
        }
    }
}

/**
 * 单选行：当前值作摘要，点开单选对话框。
 * 选项是 (键, 标签) 对，键用于回调，标签是显示文本。
 * 对话框复用 [SettingsSingleChoiceDialog]，与字体选择等弹窗保持一致的边距与样式。
 */
@Composable
internal fun SettingsListRow(
    title: String,
    options: List<Pair<String, String>>,
    selectedKey: String,
    onSelected: (String) -> Unit,
    modifier: Modifier = Modifier,
    summary: String? = null,
    optionTestTagPrefix: String? = null,
) {
    val labels = options.toMap()
    var showDialog by rememberSaveable { mutableStateOf(false) }
    SettingsNavigationRow(
        title = title,
        supportingText = summary ?: labels[selectedKey].orEmpty(),
        onClick = { showDialog = true },
        modifier = modifier,
    )
    if (showDialog) {
        SettingsSingleChoiceDialog(
            title = title,
            options = options,
            selectedKey = selectedKey,
            onSelected = {
                showDialog = false
                onSelected(it)
            },
            onDismiss = { showDialog = false },
            testTag = "SettingsListRowDialog",
            optionTestTagPrefix = optionTestTagPrefix,
        )
    }
}

/** 开关行：整行可切换，使用 ComposePreference 的 [SwitchPreference] 统一交互与无障碍语义。 */
@Composable
internal fun SettingsSwitchRow(
    title: String,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
    modifier: Modifier = Modifier,
    supportingText: String? = null,
    enabled: Boolean = true,
) {
    SettingsPreferenceTheme {
        SwitchPreference(
            value = checked,
            onValueChange = onCheckedChange,
            title = {
                Text(
                    text = title,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            },
            summary =
            supportingText?.takeIf { it.isNotEmpty() }?.let {
                {
                    Text(
                        text = it,
                        maxLines = 3,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            },
            enabled = enabled,
            modifier = modifier.fillMaxWidth().heightIn(min = 48.dp),
        )
    }
}

/** 可点击的导航/选择行：图标 + 标题 + 状态摘要 + 右箭头。 */
@Composable
internal fun SettingsNavigationRow(
    title: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    supportingText: String? = null,
    leadingIcon: ImageVector? = null,
    selected: Boolean? = null,
) {
    val interaction =
        if (selected != null) {
            Modifier.selectable(selected = selected, role = Role.Button, onClick = onClick)
        } else {
            Modifier.clickable(role = Role.Button, onClick = onClick)
        }
    SettingsPreferenceTheme {
        Preference(
            title = {
                Text(
                    text = title,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            },
            summary =
            supportingText?.takeIf { it.isNotEmpty() }?.let {
                {
                    Text(
                        text = it,
                        maxLines = 3,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            },
            icon =
            leadingIcon?.let {
                {
                    Icon(
                        imageVector = it,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            },
            widgetContainer = {
                Icon(
                    imageVector = Icons.AutoMirrored.Filled.KeyboardArrowRight,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(start = 8.dp),
                )
            },
            modifier = modifier.fillMaxWidth().heightIn(min = 48.dp).then(interaction),
        )
    }
}

/**
 * 单选对话框：标题 + 一列单选项（Material 3 建议多选设置在对话框/子页用单选按钮）。
 *
 * 选项是 (键, 标签) 对：键用于回调（字体族名、主题模式、日志等级名），标签是显示文本。
 */
@Composable
internal fun SettingsSingleChoiceDialog(
    title: String,
    options: List<Pair<String, String>>,
    selectedKey: String,
    onSelected: (String) -> Unit,
    onDismiss: () -> Unit,
    testTag: String,
    description: String? = null,
    optionTestTagPrefix: String? = null,
) {
    AlertDialog(
        onDismissRequest = onDismiss,
        shape = MaterialTheme.shapes.extraLarge,
        containerColor = MaterialTheme.colorScheme.surface,
        titleContentColor = MaterialTheme.colorScheme.onSurface,
        textContentColor = MaterialTheme.colorScheme.onSurfaceVariant,
        title = { Text(title, style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.SemiBold) },
        text = {
            LazyColumn(
                modifier = Modifier.testTag(testTag).heightIn(max = 360.dp),
            ) {
                if (!description.isNullOrEmpty()) {
                    item {
                        Text(
                            text = description,
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.padding(bottom = 8.dp),
                        )
                    }
                }
                items(options, key = { it.first }) { (key, label) ->
                    val isSelected = key == selectedKey
                    Row(
                        modifier =
                        Modifier
                            .fillMaxWidth()
                            .heightIn(min = 48.dp)
                            .then(
                                if (optionTestTagPrefix != null) {
                                    Modifier.testTag("$optionTestTagPrefix$key")
                                } else {
                                    Modifier
                                },
                            )
                            .selectable(selected = isSelected, role = Role.RadioButton) { onSelected(key) }
                            .padding(horizontal = 8.dp, vertical = 2.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        RadioButton(
                            selected = isSelected,
                            onClick = null,
                            colors =
                            RadioButtonDefaults.colors(
                                unselectedColor = MaterialTheme.colorScheme.onSurfaceVariant,
                            ),
                        )
                        Spacer(modifier = Modifier.width(8.dp))
                        Text(
                            text = label,
                            style = MaterialTheme.typography.bodyLarge,
                            fontWeight = if (isSelected) FontWeight.SemiBold else FontWeight.Normal,
                            color = MaterialTheme.colorScheme.onSurface,
                        )
                    }
                }
            }
        },
        confirmButton = {
            TextButton(onClick = onDismiss) { Text(stringResource(R.string.cancel)) }
        },
    )
}

/**
 * 字体缺 CJK 回退的警告行。「无任何 CJK 回退」与「有回退但不覆盖当前字体」共用同一句提示。
 *
 * 两块内容必须挂在同一个 [Column] 下：本函数要作为**单一发射源**被重组跟踪
 * （compose-lints 的 `ComposeMultipleContentEmitters`），顶层散开发射会让
 * 调用处的重组粒度变粗。Column 默认 wrap 内容，故列入父容器后的测量结果不变。
 */
@Composable
internal fun CjkFallbackMissingWarning() {
    Column {
        Spacer(modifier = Modifier.height(4.dp))
        Text(
            text = stringResource(R.string.cjk_fallback_missing_warning),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.error,
        )
    }
}

/**
 * CJK 回退状态的**唯一**呈现：状态行 + 缺失警告。
 *
 * 状态与提示必须出自同一处：同一事实发两次（字体选择卡一处、字体信息区一处）
 * 会让人以为是两个问题；而「按设计跳过」与「确实缺失」混为一谈，则会把正常状态
 * 报成故障。判定规则见 [terminal.emulator.bridge.FontInfo.isCjkFallbackMissing]。
 */
@Composable
internal fun CjkFallbackStatusLine(fontInfo: FontInfo) {
    val cjkText = fontInfo.cjkFallbackText()
    // 缺失判定、文字颜色与警告行必须同源：三者若各判一次，「按状态判缺失」与
    // 「按族名判缺失」的差异就会让界面自相矛盾（黑字写着「未检测到」、却不给警告）。
    val missing = fontInfo.isCjkFallbackMissing
    val statusLine =
        if (cjkText != null) {
            stringResource(R.string.font_info_cjk_fallback, cjkText)
        } else {
            when (fontInfo.cjkState) {
                CjkState.SKIPPED_PRIMARY_COVERS -> stringResource(R.string.font_info_cjk_skipped)
                CjkState.SKIPPED_NON_CJK_LOCALE -> stringResource(R.string.font_info_cjk_skipped_non_cjk_locale)
                CjkState.SKIPPED_LOCALE_UNKNOWN -> stringResource(R.string.font_info_cjk_skipped_locale_unknown)
                CjkState.NOT_REPORTED -> stringResource(R.string.font_info_cjk_not_reported)
                else -> stringResource(R.string.font_info_cjk_none)
            }
        }
    Text(
        text = statusLine,
        style = MaterialTheme.typography.bodySmall,
        color = if (missing) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.testTag("CjkFallbackStatusLine"),
    )
    if (missing) {
        CjkFallbackMissingWarning()
    }
}
