package terminal.emulator.ui

import android.content.ActivityNotFoundException
import android.widget.Toast
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import terminal.emulator.ConfigFileEditor
import terminal.emulator.R
import terminal.emulator.TerminalConfigFile
import java.io.IOException

/** 配置文件入口：经外部编辑器编辑 `termux.properties` 与 `colors.properties`。 */
@Composable
internal fun ConfigFilesSection() {
    val context = LocalContext.current
    val failureTemplate = stringResource(R.string.config_edit_failed)
    val unavailable = stringResource(R.string.config_edit_unavailable)
    val open: (TerminalConfigFile) -> Unit = { config ->
        // 点击当下重新探测解析路径，不用启动时的旧缓存（避免遮蔽运行中写入的次路径配置）。
        try {
            context.startActivity(ConfigFileEditor.editIntent(context, config))
        } catch (error: ActivityNotFoundException) {
            Toast.makeText(context, unavailable, Toast.LENGTH_LONG).show()
        } catch (error: IOException) {
            // editIntent 的文件探测 / 创建失败（符号链接、越界、建文件失败）。
            Toast.makeText(context, failureTemplate.format(error.message ?: "unknown error"), Toast.LENGTH_LONG).show()
        } catch (error: SecurityException) {
            Toast.makeText(context, failureTemplate.format(error.message ?: "unknown error"), Toast.LENGTH_LONG).show()
        }
    }
    Column {
        SettingsSectionHeader(stringResource(R.string.config_files), subheading = true)
        Text(
            text = stringResource(R.string.config_files_desc),
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(start = 16.dp, end = 16.dp, bottom = 2.dp),
        )
        SettingsNavigationRow(
            title = stringResource(R.string.config_termux_properties),
            onClick = { open(TerminalConfigFile.TERMUX_PROPERTIES) },
            modifier = Modifier.testTag("EditTermuxProperties"),
        )
        SettingsNavigationRow(
            title = stringResource(R.string.config_colors_properties),
            onClick = { open(TerminalConfigFile.COLORS_PROPERTIES) },
            modifier = Modifier.testTag("EditColorsProperties"),
        )
    }
}
