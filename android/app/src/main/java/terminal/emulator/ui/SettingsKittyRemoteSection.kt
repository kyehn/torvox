package terminal.emulator.ui

import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import terminal.emulator.R

/** kitty Remote Control 开关：默认关闭，关闭时不监听任何 socket。 */
@Composable
internal fun KittyRemoteSection(enabled: Boolean, onEnabledChange: (Boolean) -> Unit) {
    SettingsSwitchRow(
        title = stringResource(R.string.kitty_remote_control),
        supportingText = stringResource(R.string.kitty_remote_control_desc),
        checked = enabled,
        onCheckedChange = onEnabledChange,
        modifier = Modifier.testTag("KittyRemoteControlSwitch"),
    )
}
