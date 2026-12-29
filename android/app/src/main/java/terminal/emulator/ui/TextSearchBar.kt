package terminal.emulator.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldDecorator
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.foundation.text.input.setTextAndPlaceCursorAtEnd
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material.icons.filled.Search
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.platform.SoftwareKeyboardController
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.flow.drop
import terminal.emulator.R

/** 低分辨率屏幕的判定阈值：输入框、计数与按钮无法在单行内保持可读宽度。 */
private val COMPACT_SEARCH_BAR_WIDTH = 480.dp

@Composable
fun TextSearchBar(
    query: String,
    onQueryChange: (String) -> Unit,
    resultCount: Int,
    currentResultIndex: Int?,
    onPrevious: () -> Unit,
    onNext: () -> Unit,
    onClose: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val focusRequester = remember { FocusRequester() }
    val keyboardController = LocalSoftwareKeyboardController.current
    val escapeHandler: (KeyEvent) -> Boolean = {
        if (it.type == KeyEventType.KeyUp && it.key == Key.Escape) {
            keyboardController?.hide()
            onClose()
            true
        } else {
            false
        }
    }

    LaunchedEffect(Unit) { focusRequester.requestFocus() }

    BoxWithConstraints(
        modifier =
        modifier
            .fillMaxWidth()
            .background(MaterialTheme.colorScheme.surfaceContainerHigh)
            .onPreviewKeyEvent(escapeHandler),
    ) {
        if (maxWidth < COMPACT_SEARCH_BAR_WIDTH) {
            // 窄屏分两行：搜索框保留完整可读宽度，按钮保持 48dp 触摸目标。
            Column(
                modifier = Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 2.dp),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    SearchTextField(
                        query = query,
                        onQueryChange = onQueryChange,
                        focusRequester = focusRequester,
                        onNext = onNext,
                        modifier = Modifier.weight(1f),
                    )
                    SearchCloseButton(onClose, keyboardController)
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    if (query.isEmpty()) {
                        Spacer(modifier = Modifier.weight(1f))
                    } else {
                        SearchResultCounter(
                            query = query,
                            resultCount = resultCount,
                            currentResultIndex = currentResultIndex,
                            modifier = Modifier.weight(1f).padding(start = 8.dp),
                        )
                    }
                    SearchNavButtons(resultCount, onPrevious, onNext)
                }
            }
        } else {
            Row(
                modifier = Modifier.fillMaxWidth().height(56.dp).padding(horizontal = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                SearchTextField(
                    query = query,
                    onQueryChange = onQueryChange,
                    focusRequester = focusRequester,
                    onNext = onNext,
                    modifier = Modifier.weight(1f),
                )
                SearchResultCounter(
                    query = query,
                    resultCount = resultCount,
                    currentResultIndex = currentResultIndex,
                    modifier = Modifier.padding(start = 4.dp),
                )
                SearchNavButtons(resultCount, onPrevious, onNext)
                SearchCloseButton(onClose, keyboardController)
            }
        }
    }
}

@Composable
private fun SearchResultCounter(
    query: String,
    resultCount: Int,
    currentResultIndex: Int?,
    modifier: Modifier = Modifier,
) {
    // 没有查询词时整块不发射：否则会在按钮前留下一个空节点。
    if (query.isEmpty()) return
    Text(
        text =
        if (resultCount == 0) {
            stringResource(R.string.search_no_results)
        } else if (currentResultIndex == null) {
            // 还没按过上一个/下一个：上游此刻没有选中命中，报「第 1 个」是假话。
            stringResource(R.string.search_results_total, resultCount)
        } else {
            stringResource(R.string.search_result_of, currentResultIndex + 1, resultCount)
        },
        style = MaterialTheme.typography.labelMedium,
        color =
        if (resultCount == 0) {
            MaterialTheme.colorScheme.error
        } else {
            MaterialTheme.colorScheme.onSurfaceVariant
        },
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
        modifier = modifier.testTag("SearchResultCount"),
    )
}

@Composable
private fun SearchNavButtons(resultCount: Int, onPrevious: () -> Unit, onNext: () -> Unit) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        SearchNavButton(
            imageVector = Icons.Filled.KeyboardArrowUp,
            description = stringResource(R.string.search_previous),
            resultCount = resultCount,
            onClick = onPrevious,
            testTag = "SearchPrevious",
        )
        SearchNavButton(
            imageVector = Icons.Filled.KeyboardArrowDown,
            description = stringResource(R.string.search_next),
            resultCount = resultCount,
            onClick = onNext,
            testTag = "SearchNext",
        )
    }
}

/** 搜索栏的步进箭头按钮；无结果时置灰。 */
@Composable
private fun SearchNavButton(
    imageVector: ImageVector,
    description: String,
    resultCount: Int,
    onClick: () -> Unit,
    testTag: String,
) {
    IconButton(
        onClick = onClick,
        enabled = resultCount > 0,
        modifier = Modifier.size(48.dp).testTag(testTag),
    ) {
        Icon(
            imageVector = imageVector,
            contentDescription = description,
            tint =
            if (resultCount > 0) {
                MaterialTheme.colorScheme.onSurface
            } else {
                MaterialTheme.colorScheme.onSurface.copy(alpha = 0.38f)
            },
            modifier = Modifier.size(22.dp),
        )
    }
}

@Composable
private fun SearchTextField(
    query: String,
    onQueryChange: (String) -> Unit,
    focusRequester: FocusRequester,
    onNext: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val state = rememberTextFieldState(initialText = query)
    val interactionSource = remember { MutableInteractionSource() }
    val focused by interactionSource.collectIsFocusedAsState()

    // 外部改写 query（清空、恢复等）同步进内部状态；用户输入经 snapshotFlow 回传。
    LaunchedEffect(query) {
        if (state.text.toString() != query) {
            state.setTextAndPlaceCursorAtEnd(query)
        }
    }
    LaunchedEffect(state) {
        snapshotFlow { state.text.toString() }.drop(1).collect(onQueryChange)
    }

    BasicTextField(
        state = state,
        modifier =
        modifier
            .height(48.dp)
            .focusRequester(focusRequester)
            .testTag("SearchTextField"),
        textStyle = MaterialTheme.typography.bodyMedium.copy(color = MaterialTheme.colorScheme.onSurface),
        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Next),
        onKeyboardAction = { onNext() },
        lineLimits = TextFieldLineLimits.SingleLine,
        interactionSource = interactionSource,
        cursorBrush = SolidColor(MaterialTheme.colorScheme.primary),
        decorator = TextFieldDecorator { innerTextField ->
            Row(
                modifier =
                Modifier
                    .fillMaxSize()
                    .clip(CircleShape)
                    .background(MaterialTheme.colorScheme.surfaceContainerLowest)
                    .border(
                        width = if (focused) 2.dp else 1.dp,
                        color =
                        if (focused) {
                            MaterialTheme.colorScheme.primary
                        } else {
                            MaterialTheme.colorScheme.outlineVariant
                        },
                        shape = CircleShape,
                    )
                    .padding(horizontal = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(
                    imageVector = Icons.Default.Search,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.size(18.dp),
                )
                Spacer(modifier = Modifier.width(8.dp))
                Box(modifier = Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
                    if (query.isEmpty()) {
                        Text(
                            text = stringResource(R.string.search_placeholder),
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    innerTextField()
                }
            }
        },
    )
}

@Composable
private fun SearchCloseButton(onClose: () -> Unit, keyboardController: SoftwareKeyboardController?) {
    IconButton(
        onClick = {
            keyboardController?.hide()
            onClose()
        },
        modifier = Modifier.size(48.dp).testTag("SearchClose"),
    ) {
        Icon(
            imageVector = Icons.Default.Close,
            contentDescription = stringResource(R.string.search_close),
            tint = MaterialTheme.colorScheme.onSurface,
            modifier = Modifier.size(22.dp),
        )
    }
}
