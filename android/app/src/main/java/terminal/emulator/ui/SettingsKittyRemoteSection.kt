package terminal.emulator.ui

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.height
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import terminal.emulator.R

/** kitty Remote Control 开关分区：开关默认关闭，关闭时不监听任何 socket。 */
@Composable
internal fun KittyRemoteSection(
    enabled: Boolean,
    onEnabledChange: (Boolean) -> Unit,
    textColor: Color,
    cardBackground: Color,
    sectionTitleColor: Color,
) {
    Column {
        SectionHeader(stringResource(R.string.kitty_remote_control), sectionTitleColor)
        SettingsCard(cardBackground) {
            SettingsSwitchRow(
                label = stringResource(R.string.kitty_remote_control),
                checked = enabled,
                onCheckedChange = onEnabledChange,
                colors = SettingsColors(textColor, textColor.copy(alpha = 0.6f), sectionTitleColor, cardBackground),
                testTag = "KittyRemoteControlSwitch",
            )
            Spacer(modifier = Modifier.height(8.dp))
            Text(
                text = stringResource(R.string.kitty_remote_control_desc),
                style = MaterialTheme.typography.bodySmall,
                color = textColor.copy(alpha = 0.6f),
            )
        }
    }
}
