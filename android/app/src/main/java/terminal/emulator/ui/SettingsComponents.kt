package terminal.emulator.ui

// 设置界面的共享构件：Material 3 列表项（开关行、导航行、滑块行）、分区标题与单选对话框。

import android.annotation.SuppressLint
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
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
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.RadioButton
import androidx.compose.material3.RadioButtonDefaults
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberSliderState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.key
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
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

/** 设置分区标题；卡片内分组用 [subheading] 以更紧凑的留白区分层级。 */
@Composable
internal fun SettingsSectionHeader(title: String, modifier: Modifier = Modifier, subheading: Boolean = false) {
    Text(
        text = title,
        style = MaterialTheme.typography.titleSmall,
        fontWeight = FontWeight.SemiBold,
        color = if (subheading) MaterialTheme.colorScheme.onSurface else MaterialTheme.colorScheme.primary,
        modifier =
        modifier
            .fillMaxWidth()
            .padding(
                start = 16.dp,
                end = 16.dp,
                top = if (subheading) 8.dp else 12.dp,
                bottom = if (subheading) 2.dp else 5.dp,
            ),
    )
}

/** 设置分组卡片：M3 Expressive 大圆角容器，把同一分区的行聚成可扫读的整体。 */
@Composable
internal fun SettingsSectionCard(content: @Composable ColumnScope.() -> Unit) {
    Surface(
        shape = MaterialTheme.shapes.extraLarge,
        color = MaterialTheme.colorScheme.surfaceContainer,
        modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 3.dp),
    ) {
        Column(content = content)
    }
}

/**
 * 滑块行：标题 + 格式化数值 + 滑块。[enabled] 为假时滑块置灰且忽略改动。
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
    Column(modifier = modifier.padding(horizontal = 16.dp, vertical = 8.dp)) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = title,
                style = MaterialTheme.typography.bodyLarge,
                color = MaterialTheme.colorScheme.onSurface.copy(alpha = if (enabled) 1f else 0.38f),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f, fill = false),
            )
            Spacer(modifier = Modifier.width(8.dp))
            Surface(
                shape = CircleShape,
                color =
                if (enabled) {
                    MaterialTheme.colorScheme.secondaryContainer
                } else {
                    MaterialTheme.colorScheme.surfaceContainerHighest
                },
            ) {
                Text(
                    text = valueFormatter(value),
                    style = MaterialTheme.typography.labelLarge,
                    color =
                    if (enabled) {
                        MaterialTheme.colorScheme.onSecondaryContainer
                    } else {
                        MaterialTheme.colorScheme.onSurface.copy(alpha = 0.38f)
                    },
                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 4.dp),
                )
            }
        }
        // 新版 Material3 的滑块以状态承载刻度与区间：外部值（拖动结果、设置改写）
        // 必须写回状态，否则拇指停在旧值。区间或步数变化时重建状态——状态只在首次
        // 组合时记下刻度与区间，屏幕尺寸变化改了上界后旧区间会继续生效。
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
            colors =
            SliderDefaults.colors(
                thumbColor = MaterialTheme.colorScheme.primary,
                activeTrackColor = MaterialTheme.colorScheme.primary,
            ),
        )
    }
}

/**
 * 开关行：标题（可带说明）+ 开关。整行可点击切换，避免把点击区限制在右侧小控件上；
 * 开关本身不接收点击，避免重复语义与双击切换。
 */
@Composable
internal fun SettingsSwitchRow(
    title: String,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
    modifier: Modifier = Modifier,
    supportingText: String? = null,
    enabled: Boolean = true,
) {
    ListItem(
        supportingContent = supportingText?.takeIf { it.isNotEmpty() }?.let { { Text(it) } },
        trailingContent = { Switch(checked = checked, onCheckedChange = null, enabled = enabled) },
        colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        modifier =
        modifier
            .fillMaxWidth()
            .toggleable(value = checked, enabled = enabled, role = Role.Switch, onValueChange = onCheckedChange),
    ) { Text(title) }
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
    ListItem(
        supportingContent =
        supportingText?.takeIf { it.isNotEmpty() }?.let {
            {
                Text(
                    text = it,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        },
        leadingContent =
        leadingIcon?.let {
            {
                Icon(
                    imageVector = it,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        },
        trailingContent = {
            Icon(
                imageVector = Icons.AutoMirrored.Filled.KeyboardArrowRight,
                contentDescription = null,
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        },
        colors =
        ListItemDefaults.colors(
            containerColor =
            if (selected == true) {
                MaterialTheme.colorScheme.secondaryContainer
            } else {
                Color.Transparent
            },
        ),
        modifier = modifier.fillMaxWidth().then(interaction),
    ) { Text(title) }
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
        containerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
        titleContentColor = MaterialTheme.colorScheme.onSurface,
        textContentColor = MaterialTheme.colorScheme.onSurfaceVariant,
        title = { Text(title, style = MaterialTheme.typography.titleLarge) },
        text = {
            LazyColumn(
                modifier = Modifier.testTag(testTag).heightIn(max = 360.dp),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                if (!description.isNullOrEmpty()) {
                    item {
                        Text(
                            text = description,
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp),
                        )
                    }
                }
                items(options, key = { it.first }) { (key, label) ->
                    val isSelected = key == selectedKey
                    val contentColor =
                        if (isSelected) {
                            MaterialTheme.colorScheme.onSecondaryContainer
                        } else {
                            MaterialTheme.colorScheme.onSurface
                        }
                    Row(
                        modifier =
                        Modifier
                            .fillMaxWidth()
                            .heightIn(min = 48.dp)
                            .clip(MaterialTheme.shapes.medium)
                            .background(
                                if (isSelected) {
                                    MaterialTheme.colorScheme.secondaryContainer
                                } else {
                                    Color.Transparent
                                },
                            )
                            .then(
                                if (optionTestTagPrefix != null) {
                                    Modifier.testTag("$optionTestTagPrefix$key")
                                } else {
                                    Modifier
                                },
                            )
                            .selectable(selected = isSelected, role = Role.RadioButton) { onSelected(key) }
                            .padding(horizontal = 8.dp, vertical = 4.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        RadioButton(
                            selected = isSelected,
                            onClick = null,
                            colors =
                            RadioButtonDefaults.colors(
                                selectedColor =
                                if (isSelected) {
                                    MaterialTheme.colorScheme.onSecondaryContainer
                                } else {
                                    MaterialTheme.colorScheme.primary
                                },
                                unselectedColor = MaterialTheme.colorScheme.onSurfaceVariant,
                            ),
                        )
                        Spacer(modifier = Modifier.width(10.dp))
                        Text(
                            text = label,
                            style = MaterialTheme.typography.bodyLarge,
                            fontWeight = if (isSelected) FontWeight.Medium else FontWeight.Normal,
                            color = contentColor,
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
