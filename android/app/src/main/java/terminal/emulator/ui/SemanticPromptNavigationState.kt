package terminal.emulator.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material.icons.filled.VerticalAlignBottom
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.Icon
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import terminal.emulator.R

/** 上一条/下一条/回到底部语义提示跳转按钮的显示与可用状态。 */
internal data class SemanticPromptNavigationState(
    val visible: Boolean = false,
    val canNavigateBackward: Boolean = false,
    val canNavigateForward: Boolean = false,
)

/** 视口顶行之前最近的提示行（上一条）。 */
internal fun previousSemanticPromptRow(rows: List<Int>, viewportTop: Int): Int? = rows.lastOrNull { it < viewportTop }

/** 视口顶行之后最近的提示行（下一条）。 */
internal fun nextSemanticPromptRow(rows: List<Int>, viewportTop: Int): Int? = rows.firstOrNull { it > viewportTop }

/** 「有标记且有上滑动作」：仅当视口离开底边且存在提示标记时显示跳转按钮。 */
internal fun semanticPromptNavigationState(
    rows: List<Int>,
    viewportTop: Int,
    scrollOffset: Int,
): SemanticPromptNavigationState {
    if (scrollOffset <= 0 || rows.isEmpty()) return SemanticPromptNavigationState()
    return SemanticPromptNavigationState(
        visible = true,
        canNavigateBackward = previousSemanticPromptRow(rows, viewportTop) != null,
        canNavigateForward = nextSemanticPromptRow(rows, viewportTop) != null,
    )
}

@Composable
internal fun SemanticPromptJumpButtons(
    navigation: SemanticPromptNavigationState,
    showPrevious: Boolean,
    showNext: Boolean,
    showBackToBottom: Boolean,
    onPrevious: () -> Unit,
    onNext: () -> Unit,
    onBackToBottom: () -> Unit,
    modifier: Modifier = Modifier,
) {
    if (!navigation.visible || !(showPrevious || showNext || showBackToBottom)) return
    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (showPrevious) {
            FilledTonalIconButton(
                onClick = onPrevious,
                enabled = navigation.canNavigateBackward,
                modifier = Modifier.size(44.dp).testTag("SemanticPromptPrevious"),
            ) {
                Icon(
                    imageVector = Icons.Filled.KeyboardArrowUp,
                    contentDescription = stringResource(R.string.semantic_prompt_previous),
                )
            }
        }
        if (showNext) {
            FilledTonalIconButton(
                onClick = onNext,
                enabled = navigation.canNavigateForward,
                modifier = Modifier.size(44.dp).testTag("SemanticPromptNext"),
            ) {
                Icon(
                    imageVector = Icons.Filled.KeyboardArrowDown,
                    contentDescription = stringResource(R.string.semantic_prompt_next),
                )
            }
        }
        if (showBackToBottom) {
            FilledTonalIconButton(
                onClick = onBackToBottom,
                modifier = Modifier.size(44.dp).testTag("SemanticPromptBackToBottom"),
            ) {
                Icon(
                    imageVector = Icons.Filled.VerticalAlignBottom,
                    contentDescription = stringResource(R.string.semantic_prompt_back_to_bottom),
                )
            }
        }
    }
}
