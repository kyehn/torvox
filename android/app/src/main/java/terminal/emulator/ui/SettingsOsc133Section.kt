package terminal.emulator.ui

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import terminal.emulator.R

/** OSC 133 语义提示开关分区与上一条/下一条/回到底部三个独立跳转按钮开关。 */
@Composable
internal fun Osc133SemanticPromptSection(
    enabled: Boolean,
    onEnabledChange: (Boolean) -> Unit,
    previousButton: Boolean,
    onPreviousButtonChange: (Boolean) -> Unit,
    nextButton: Boolean,
    onNextButtonChange: (Boolean) -> Unit,
    backToBottomButton: Boolean,
    onBackToBottomButtonChange: (Boolean) -> Unit,
) {
    Column {
        SettingsSectionHeader(stringResource(R.string.osc133_section))
        SettingsSwitchRow(
            title = stringResource(R.string.osc133_semantic_prompt),
            supportingText = stringResource(R.string.osc133_semantic_prompt_desc),
            checked = enabled,
            onCheckedChange = onEnabledChange,
            modifier = Modifier.testTag("Osc133SemanticPromptSwitch"),
        )
        SettingsSwitchRow(
            title = stringResource(R.string.osc133_previous_button),
            checked = previousButton,
            onCheckedChange = onPreviousButtonChange,
            enabled = enabled,
            modifier = Modifier.testTag("Osc133PreviousButtonSwitch"),
        )
        SettingsSwitchRow(
            title = stringResource(R.string.osc133_next_button),
            checked = nextButton,
            onCheckedChange = onNextButtonChange,
            enabled = enabled,
            modifier = Modifier.testTag("Osc133NextButtonSwitch"),
        )
        SettingsSwitchRow(
            title = stringResource(R.string.osc133_back_to_bottom_button),
            checked = backToBottomButton,
            onCheckedChange = onBackToBottomButtonChange,
            enabled = enabled,
            modifier = Modifier.testTag("Osc133BackToBottomButtonSwitch"),
        )
        Text(
            text =
            stringResource(
                if (enabled) R.string.osc133_navigation_buttons_desc else R.string.osc133_dependency_hint,
            ),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 8.dp),
        )
    }
}
