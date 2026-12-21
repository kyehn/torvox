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
    textColor: Color,
    cardBackground: Color,
    sectionTitleColor: Color,
) {
    Column {
        SectionHeader(stringResource(R.string.osc133_semantic_prompt), sectionTitleColor)
        SettingsCard(cardBackground) {
            val switchColors =
                SettingsColors(textColor, textColor.copy(alpha = 0.6f), sectionTitleColor, cardBackground)
            SettingsSwitchRow(
                label = stringResource(R.string.osc133_semantic_prompt),
                checked = enabled,
                onCheckedChange = onEnabledChange,
                colors = switchColors,
                testTag = "Osc133SemanticPromptSwitch",
            )
            Spacer(modifier = Modifier.height(8.dp))
            Text(
                text = stringResource(R.string.osc133_semantic_prompt_desc),
                style = MaterialTheme.typography.bodySmall,
                color = textColor.copy(alpha = 0.6f),
            )
            Spacer(modifier = Modifier.height(16.dp))
            SettingsSwitchRow(
                label = stringResource(R.string.osc133_previous_button),
                checked = previousButton,
                onCheckedChange = onPreviousButtonChange,
                colors = switchColors,
                testTag = "Osc133PreviousButtonSwitch",
            )
            SettingsSwitchRow(
                label = stringResource(R.string.osc133_next_button),
                checked = nextButton,
                onCheckedChange = onNextButtonChange,
                colors = switchColors,
                testTag = "Osc133NextButtonSwitch",
            )
            SettingsSwitchRow(
                label = stringResource(R.string.osc133_back_to_bottom_button),
                checked = backToBottomButton,
                onCheckedChange = onBackToBottomButtonChange,
                colors = switchColors,
                testTag = "Osc133BackToBottomButtonSwitch",
            )
            Spacer(modifier = Modifier.height(8.dp))
            Text(
                text = stringResource(R.string.osc133_navigation_buttons_desc),
                style = MaterialTheme.typography.bodySmall,
                color = textColor.copy(alpha = 0.6f),
            )
        }
    }
}
