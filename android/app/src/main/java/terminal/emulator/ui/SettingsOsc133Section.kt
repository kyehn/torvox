package terminal.emulator.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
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
    textColor: Color,
    cardBackground: Color,
    sectionTitleColor: Color,
) {
    Column {
        SectionHeader(stringResource(R.string.osc133_semantic_prompt), sectionTitleColor)
        SettingsCard(cardBackground) {
            SettingSwitchRow(
                label = stringResource(R.string.osc133_semantic_prompt),
                checked = enabled,
                onCheckedChange = onEnabledChange,
                testTag = "Osc133SemanticPromptSwitch",
                textColor = textColor,
                cardBackground = cardBackground,
                sectionTitleColor = sectionTitleColor,
            )
            Spacer(modifier = Modifier.height(8.dp))
            Text(
                text = stringResource(R.string.osc133_semantic_prompt_desc),
                style = MaterialTheme.typography.bodySmall,
                color = textColor.copy(alpha = 0.6f),
            )
            Spacer(modifier = Modifier.height(16.dp))
            SettingSwitchRow(
                label = stringResource(R.string.osc133_previous_button),
                checked = previousButton,
                onCheckedChange = onPreviousButtonChange,
                testTag = "Osc133PreviousButtonSwitch",
                textColor = textColor,
                cardBackground = cardBackground,
                sectionTitleColor = sectionTitleColor,
            )
            SettingSwitchRow(
                label = stringResource(R.string.osc133_next_button),
                checked = nextButton,
                onCheckedChange = onNextButtonChange,
                testTag = "Osc133NextButtonSwitch",
                textColor = textColor,
                cardBackground = cardBackground,
                sectionTitleColor = sectionTitleColor,
            )
            SettingSwitchRow(
                label = stringResource(R.string.osc133_back_to_bottom_button),
                checked = backToBottomButton,
                onCheckedChange = onBackToBottomButtonChange,
                testTag = "Osc133BackToBottomButtonSwitch",
                textColor = textColor,
                cardBackground = cardBackground,
                sectionTitleColor = sectionTitleColor,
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

@Composable
private fun SettingSwitchRow(
    label: String,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
    testTag: String,
    textColor: Color,
    cardBackground: Color,
    sectionTitleColor: Color,
) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.bodyLarge,
            color = textColor,
            modifier = Modifier.weight(1f),
        )
        Switch(
            checked = checked,
            onCheckedChange = onCheckedChange,
            modifier = Modifier.testTag(testTag),
            colors =
            SwitchDefaults.colors(
                checkedThumbColor = Color.White,
                checkedTrackColor = sectionTitleColor,
                uncheckedThumbColor = textColor.copy(alpha = 0.6f),
                uncheckedTrackColor = cardBackground,
            ),
        )
    }
}
