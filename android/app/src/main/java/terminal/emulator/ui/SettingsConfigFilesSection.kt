package terminal.emulator.ui

import android.content.ActivityNotFoundException
import android.widget.Toast
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import terminal.emulator.ConfigFileEditor
import terminal.emulator.R
import terminal.emulator.TerminalConfigFile

/** 配置文件入口：经外部编辑器编辑 `termux.properties` 与 `colors.properties`。 */
@Composable
internal fun ConfigFilesSection(
    textColor: Color,
    secondaryText: Color,
    cardBackground: Color,
    sectionTitleColor: Color,
    termuxPropertiesPath: String? = null,
    colorsPropertiesPath: String? = null,
) {
    val context = LocalContext.current
    val failureTemplate = stringResource(R.string.config_edit_failed)
    val unavailable = stringResource(R.string.config_edit_unavailable)
    val open: (TerminalConfigFile) -> Unit = { config ->
        // 编辑实际生效的那一份（可能在家目录的次路径），否则空的主路径会遮蔽原配置。
        val existingPath =
            when (config) {
                TerminalConfigFile.TERMUX_PROPERTIES -> termuxPropertiesPath
                TerminalConfigFile.COLORS_PROPERTIES -> colorsPropertiesPath
            }
        try {
            context.startActivity(ConfigFileEditor.editIntent(context, config, existingPath))
        } catch (error: ActivityNotFoundException) {
            Toast.makeText(context, unavailable, Toast.LENGTH_LONG).show()
        } catch (error: Exception) {
            Toast.makeText(context, failureTemplate.format(error.message ?: "unknown error"), Toast.LENGTH_LONG).show()
        }
    }
    Column {
        SectionHeader(stringResource(R.string.config_files), sectionTitleColor)
        SettingsCard(cardBackground) {
            Text(
                text = stringResource(R.string.config_files_desc),
                style = MaterialTheme.typography.bodySmall,
                color = secondaryText,
            )
            ConfigFileRow(
                title = stringResource(R.string.config_termux_properties),
                textColor = textColor,
                testTag = "EditTermuxProperties",
                onEdit = { open(TerminalConfigFile.TERMUX_PROPERTIES) },
            )
            ConfigFileRow(
                title = stringResource(R.string.config_colors_properties),
                textColor = textColor,
                testTag = "EditColorsProperties",
                onEdit = { open(TerminalConfigFile.COLORS_PROPERTIES) },
            )
        }
    }
}

@Composable
private fun ConfigFileRow(title: String, textColor: Color, testTag: String, onEdit: () -> Unit) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = title,
            style = MaterialTheme.typography.bodyLarge,
            color = textColor,
            modifier = Modifier.weight(1f),
        )
        TextButton(onClick = onEdit, modifier = Modifier.testTag(testTag)) {
            Text(stringResource(R.string.config_edit), color = MaterialTheme.colorScheme.primary)
        }
    }
}
