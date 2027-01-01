package terminal.emulator.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.flow.drop
import terminal.emulator.R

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
    textColor: Color = MaterialTheme.colorScheme.onSurface,
    backgroundColor: Color = MaterialTheme.colorScheme.surface,
    barHeight: Dp = 72.dp,
) {
    val focusRequester = remember { FocusRequester() }
    val keyboardController = LocalSoftwareKeyboardController.current
    val escapeHandler: (KeyEvent) -> Boolean = {
        if (it.type == KeyEventType.KeyUp && it.key == Key.Escape) {
            onClose()
            true
        } else {
            false
        }
    }

    LaunchedEffect(Unit) {
        focusRequester.requestFocus()
        keyboardController?.show()
    }

    // 单行布局，高度与修饰键栏一致（DESIGN 文本搜索节）：计数在输入框外，
    // 窄屏也不分行。栏高由调用方钳到 56–72dp，内部尺寸恒定：
    // 输入框 44dp、按钮 48dp 触摸目标，同行居中、不重叠不错位。
    val buttonSize = 48.dp
    val fieldHeight = 44.dp
    BoxWithConstraints(
        modifier =
        modifier
            .fillMaxWidth()
            .height(barHeight)
            .background(backgroundColor)
            .onPreviewKeyEvent(escapeHandler)
            .padding(horizontal = 8.dp),
    ) {
        // 计数封顶 104dp，但必须先保住输入框图标与清除按钮的最小宽度，
        // 并扣除计数自身起始边距，否则窄屏上计数会把输入框挤没、
        // 清除按钮溢出或与导航按钮重叠。（Box 的两侧边距已体现在 maxWidth 内，
        // 勿重复扣除。）
        val counterMaxWidth =
            (maxWidth - buttonSize * 3 - SEARCH_FIELD_MIN_WIDTH - 8.dp).coerceIn(0.dp, 104.dp)
        Row(modifier = Modifier.fillMaxSize(), verticalAlignment = Alignment.CenterVertically) {
            SearchTextField(
                query = query,
                onQueryChange = onQueryChange,
                focusRequester = focusRequester,
                onNext = onNext,
                textColor = textColor,
                fieldHeight = fieldHeight,
                modifier = Modifier.weight(1f),
            )
            // 计数在输入框外（DESIGN 文本搜索栏节），位于输入框与导航按钮之间。
            SearchResultCounter(
                query = query,
                resultCount = resultCount,
                currentResultIndex = currentResultIndex,
                textColor = textColor,
                maxWidth = counterMaxWidth,
            )
            SearchNavButtons(resultCount, onPrevious, onNext, textColor, buttonSize)
            SearchCloseButton(onClose, textColor, buttonSize)
        }
    }
}

/** 输入框内图标、间距与清除按钮所需的最小宽度。 */
private val SEARCH_FIELD_MIN_WIDTH = 56.dp

@Composable
private fun SearchResultCounter(
    query: String,
    resultCount: Int,
    currentResultIndex: Int?,
    textColor: Color,
    maxWidth: Dp,
) {
    // 没有查询词时整块不发射：否则会在按钮前留下一个空节点。
    if (query.isEmpty()) return
    Text(
        text =
        if (resultCount == 0) {
            stringResource(R.string.search_no_results)
        } else if (currentResultIndex == null) {
            // 还没按过上一个/下一个：上游此刻没有选中命中，报「第 1 个」是假话。
            pluralStringResource(R.plurals.search_results_total, resultCount, resultCount)
        } else {
            stringResource(R.string.search_result_of, currentResultIndex + 1, resultCount)
        },
        style = MaterialTheme.typography.labelMedium,
        color =
        if (resultCount == 0) {
            MaterialTheme.colorScheme.error
        } else {
            textColor.copy(alpha = 0.72f)
        },
        maxLines = 1,
        softWrap = false,
        overflow = TextOverflow.Ellipsis,
        // 计数封顶宽度：长计数（第 123 个，共 456 个）只省略自身，
        // 不挤压输入区、不与清除按钮重叠。
        modifier = Modifier.widthIn(max = maxWidth).padding(start = 8.dp).testTag("SearchResultCount"),
    )
}

@Composable
private fun SearchNavButtons(
    resultCount: Int,
    onPrevious: () -> Unit,
    onNext: () -> Unit,
    textColor: Color,
    buttonSize: Dp,
) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        SearchNavButton(
            imageVector = Icons.Filled.KeyboardArrowUp,
            description = stringResource(R.string.search_previous),
            resultCount = resultCount,
            onClick = onPrevious,
            testTag = "SearchPrevious",
            textColor = textColor,
            buttonSize = buttonSize,
        )
        SearchNavButton(
            imageVector = Icons.Filled.KeyboardArrowDown,
            description = stringResource(R.string.search_next),
            resultCount = resultCount,
            onClick = onNext,
            testTag = "SearchNext",
            textColor = textColor,
            buttonSize = buttonSize,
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
    textColor: Color,
    buttonSize: Dp,
) {
    IconButton(
        onClick = onClick,
        enabled = resultCount > 0,
        modifier = Modifier.size(buttonSize).testTag(testTag),
    ) {
        Icon(
            imageVector = imageVector,
            contentDescription = description,
            tint = textColor.copy(alpha = if (resultCount > 0) 0.85f else 0.38f),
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
    textColor: Color,
    fieldHeight: Dp,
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
            .height(fieldHeight)
            .focusRequester(focusRequester)
            .testTag("SearchTextField"),
        textStyle = MaterialTheme.typography.bodyMedium.copy(color = textColor),
        keyboardOptions = KeyboardOptions(
            // 查询串原样进原生搜索：关自动纠错/首字母大写，避免搜的不是打的。
            capitalization = KeyboardCapitalization.None,
            autoCorrectEnabled = false,
            imeAction = ImeAction.Next,
        ),
        onKeyboardAction = { onNext() },
        lineLimits = TextFieldLineLimits.SingleLine,
        interactionSource = interactionSource,
        cursorBrush = SolidColor(textColor),
        decorator = TextFieldDecorator { innerTextField ->
            val shape = MaterialTheme.shapes.small
            Row(
                modifier =
                Modifier
                    .fillMaxSize()
                    .clip(shape)
                    .background(textColor.copy(alpha = 0.08f))
                    .then(
                        if (focused) {
                            Modifier.border(2.dp, MaterialTheme.colorScheme.primary, shape)
                        } else {
                            Modifier
                        },
                    )
                    .padding(start = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(
                    imageVector = Icons.Default.Search,
                    contentDescription = null,
                    tint = textColor.copy(alpha = 0.72f),
                    modifier = Modifier.size(16.dp),
                )
                Spacer(modifier = Modifier.width(4.dp))
                Box(modifier = Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
                    innerTextField()
                }
                if (query.isNotEmpty()) {
                    IconButton(
                        onClick = { onQueryChange("") },
                        modifier = Modifier.size(fieldHeight - 16.dp).testTag("SearchClear"),
                    ) {
                        Icon(
                            imageVector = Icons.Default.Close,
                            contentDescription = stringResource(R.string.search_clear),
                            tint = textColor.copy(alpha = 0.72f),
                            modifier = Modifier.size(16.dp),
                        )
                    }
                }
            }
        },
    )
}

@Composable
private fun SearchCloseButton(onClose: () -> Unit, textColor: Color, buttonSize: Dp) {
    IconButton(
        onClick = onClose,
        modifier = Modifier.size(buttonSize).testTag("SearchClose"),
    ) {
        Icon(
            imageVector = Icons.Default.Close,
            contentDescription = stringResource(R.string.search_close),
            tint = textColor,
            modifier = Modifier.size(22.dp),
        )
    }
}
