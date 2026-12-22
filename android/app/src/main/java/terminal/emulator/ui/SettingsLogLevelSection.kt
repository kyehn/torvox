package terminal.emulator.ui

import androidx.compose.foundation.layout.Column
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import terminal.emulator.R
import terminal.emulator.runtime.LogLevel

/**
 * 日志等级行。
 *
 * 等级列表按构建类型区分（`logcat-hygiene` 规范「Debug 与 Release 的可选等级列表
 * MUST 不同」）：Release 构建里 Kotlin 侧的调试级调用点已被 R8 剥离（见
 * `proguard-rules.pro`），选中「调试」不会有任何调试日志出现——列出它只会让用户
 * 选中一个**不生效**的档位。
 */
@Composable
internal fun LogLevelSection(logLevel: Int, onLogLevelSelected: (LogLevel) -> Unit) {
    val levels = LogLevel.availableLevels
    val selected = LogLevel.fromOrdinal(logLevel)
    var showPicker by rememberSaveable { mutableStateOf(false) }

    Column {
        SettingsNavigationRow(
            title = stringResource(R.string.log_level),
            supportingText = logLevelLabel(selected),
            onClick = { showPicker = true },
            modifier = Modifier.testTag("LogLevelSelector"),
        )
    }

    if (showPicker) {
        SettingsSingleChoiceDialog(
            title = stringResource(R.string.log_level),
            options = levels.map { it.name to logLevelLabel(it) },
            selectedKey = selected.name,
            onSelected = { key ->
                levels.firstOrNull { it.name == key }?.let(onLogLevelSelected)
                showPicker = false
            },
            onDismiss = { showPicker = false },
            testTag = "LogLevelDialog",
            description = stringResource(R.string.log_level_desc),
        )
    }
}

/**
 * 等级的显示名：直接用原始等级名（OFF/ERROR/WARN/INFO/DEBUG/VERBOSE）。
 *
 * DESIGN 日志节：「`INFO` 和 `DEBUG` 等无需语言翻译和转换，显示原始信息」——
 * 等级名是约定俗成的缩写，翻译成「信息及以上」反而对不上 logcat 里看到的级别。
 */
private fun logLevelLabel(level: LogLevel): String = level.name
