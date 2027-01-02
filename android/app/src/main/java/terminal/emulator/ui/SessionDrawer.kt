package terminal.emulator.ui

import androidx.annotation.StringRes
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.ArrowDropDown
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.VerticalDivider
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import terminal.emulator.ProgramState
import terminal.emulator.ProgramStatusRecord
import terminal.emulator.R
import terminal.emulator.SessionInfo
import terminal.emulator.SessionProgramStatus
import terminal.emulator.SessionProgress
import terminal.emulator.programStatusRawLines
import terminal.emulator.settings.ShellEntry
import terminal.emulator.ui.theme.successColor
import terminal.emulator.ui.theme.warningColor

/** 抽屉里每个会话的关闭按钮 testTag 前缀：测试据此关闭指定会话，无需按位置猜节点。 */
const val CLOSE_SESSION_TAG_PREFIX = "CloseSession-"

/** 程序状态符号 testTag 前缀：可点击时点击只开弹窗、不切换会话。 */
const val PROGRAM_STATUS_INFO_TAG_PREFIX = "ProgramStatusInfo-"

/** 程序状态胶囊文本 testTag 前缀。 */
const val PROGRAM_STATUS_CAPSULE_TAG_PREFIX = "ProgramStatusCapsule-"

@Composable
fun SessionDrawer(
    sessions: List<SessionInfo>,
    activeSessionId: Long,
    onSwitchSession: (Long) -> Unit,
    onCloseSession: (Long) -> Unit,
    onAddSession: () -> Unit,
    shellEntries: List<ShellEntry>,
    activeShellName: String,
    onAddSessionFromEntry: (String) -> Unit,
    onSettings: () -> Unit,
    onSearch: () -> Unit,
    onKeyboardToggle: () -> Unit,
    onResetTerminal: () -> Unit,
    onClose: () -> Unit,
    modifier: Modifier = Modifier,
) {
    var shellMenuExpanded by remember { mutableStateOf(false) }
    // 信息弹窗只记会话 id，内容每帧从最新列表取：弹窗打开期间状态变化实时刷新，
    // 会话关闭或状态清除后弹窗随之消失，不展示过期快照。
    var programStatusInfoSessionId by remember { mutableStateOf<Long?>(null) }
    val programStatusInfoSession =
        sessions.firstOrNull { it.sessionId == programStatusInfoSessionId && it.programStatus != null }
    val backgroundColor = MaterialTheme.colorScheme.surfaceContainerLow
    val textColor = MaterialTheme.colorScheme.onSurfaceVariant
    val activeContentColor = MaterialTheme.colorScheme.onPrimaryContainer

    Column(
        modifier =
        modifier
            .fillMaxHeight()
            // 抽屉宽度 = 抽屉可用宽度的 75%，上限 280.dp。
            // `fillMaxWidth(0.75f)` 交给下游的是 min=max=0.75×W 的单点约束，`widthIn`
            // 把该点夹进区间。
            // 下限 MUST NOT 设置：ZTE 折叠屏外屏可用宽度只有约 236dp，0.75×236≈177dp；
            // 历史上的 240dp 下限会把抽屉抬宽到比可用宽度还宽，已移除且不得重新引入。
            // 按钮行与会话项在 177dp 上不溢出，无需下限保底；上限 280.dp 收窄宽屏
            // （0.75×411dp≈308dp），并给终端留出可辨认的一条。
            .fillMaxWidth(0.75f)
            .widthIn(max = 280.dp)
            .background(backgroundColor)
            .testTag("SessionDrawer")
            // 需要 AndroidManifest 的 `windowSoftInputMode="adjustNothing"`
            // ——imePadding 会加入键盘高度的底部内边距；adjustNothing
            // 则阻止框架调整 Activity 尺寸（那会改变终端网格的行列）。
            // 仅在 Compose 侧用 WindowInsets(0.dp)
            // 并不能阻止 View.setImeWindowInsets() 在视图层修改 mPaddingBottom。
            .imePadding()
            .navigationBarsPadding(),
    ) {
        Spacer(modifier = Modifier.height(16.dp))

        Text(
            text = stringResource(R.string.sessions),
            style = MaterialTheme.typography.titleMedium,
            fontWeight = FontWeight.SemiBold,
            color = MaterialTheme.colorScheme.onSurface,
            modifier = Modifier.padding(horizontal = 16.dp),
        )

        Spacer(modifier = Modifier.height(12.dp))

        BoxWithConstraints(modifier = Modifier.weight(1f)) {
            val expansion = ((maxHeight - SESSION_ITEM_HEIGHT_GROWTH_START) / SESSION_ITEM_HEIGHT_GROWTH_SPAN)
                .coerceIn(0f, 1f)
            val itemMinHeight =
                (SESSION_ITEM_BASE_MIN_HEIGHT_DP + SESSION_ITEM_MAX_HEIGHT_GROWTH_DP * expansion).dp
            LazyColumn(
                modifier = Modifier.fillMaxSize(),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                itemsIndexed(sessions, key = { _, session -> session.sessionId }) { index, session ->
                    val label =
                        sessionItemLabel(
                            indexLabel = stringResource(R.string.session_index, index + 1),
                            title = session.title,
                        )
                    SessionItem(
                        label = label,
                        sessionTitle = session.title,
                        progress = session.effectiveProgress,
                        programStatus = session.programStatus,
                        isActive = session.sessionId == activeSessionId,
                        closeTestTag = "$CLOSE_SESSION_TAG_PREFIX${session.sessionId}",
                        programStatusInfoTestTag = "$PROGRAM_STATUS_INFO_TAG_PREFIX${session.sessionId}",
                        programStatusCapsuleTestTag =
                        "$PROGRAM_STATUS_CAPSULE_TAG_PREFIX${session.sessionId}",
                        minHeight =
                        itemMinHeight +
                            if (session.effectiveProgress != null) {
                                SESSION_PROGRESS_EXTRA_HEIGHT * expansion
                            } else {
                                0.dp
                            },
                        onClick = {
                            onSwitchSession(session.sessionId)
                            onClose()
                        },
                        onClose = {
                            onCloseSession(session.sessionId)
                        },
                        onProgramStatusInfo = {
                            programStatusInfoSessionId = session.sessionId
                        },
                        activeContentColor = activeContentColor,
                        textColor = textColor,
                    )
                }
            }
        }

        AddSessionButton(
            onClick = {
                onClose()
                onAddSession()
            },
            entries = shellEntries.filter { it.name != activeShellName },
            expanded = shellMenuExpanded,
            onExpand = { shellMenuExpanded = true },
            onDismiss = { shellMenuExpanded = false },
            onEntrySelected = { command ->
                shellMenuExpanded = false
                onClose()
                onAddSessionFromEntry(command)
            },
        )

        SessionDrawerActions(
            onClose = onClose,
            onSearch = onSearch,
            onKeyboardToggle = onKeyboardToggle,
            onResetTerminal = onResetTerminal,
            onSettings = onSettings,
            textColor = textColor,
        )

        Spacer(modifier = Modifier.height(4.dp))
    }

    programStatusInfoSession?.programStatus?.let { programStatus ->
        ProgramStatusInfoDialog(
            programStatus = programStatus,
            onDismiss = { programStatusInfoSessionId = null },
        )
    }
}

/**
 * 会话列表底部的「新建会话」分体按钮：左侧主按钮新建默认会话，中间分割线，右侧拓展菜单
 * 按钮列出未被激活的 Shell 启动入口（不含 Failsafe）。
 *
 * 位置按 `DESIGN.md` 侧边面板节：新增入口 MUST 位于会话列表底部，MUST NOT 放在标题栏。
 */
@Composable
private fun AddSessionButton(
    onClick: () -> Unit,
    entries: List<ShellEntry>,
    expanded: Boolean,
    onExpand: () -> Unit,
    onDismiss: () -> Unit,
    onEntrySelected: (String) -> Unit,
) {
    val contentColor = MaterialTheme.colorScheme.onSurface
    // 整体水平居中：主按钮占大部分宽度，有拓展菜单时与菜单一起居中。
    BoxWithConstraints(modifier = Modifier.fillMaxWidth()) {
        val mainButtonWidth = maxWidth * 0.62f
        Row(
            modifier =
            Modifier
                .fillMaxWidth()
                .padding(horizontal = 8.dp)
                .height(IntrinsicSize.Min)
                .testTag("AddSessionButton"),
            horizontalArrangement = Arrangement.Center,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Row(
                modifier =
                Modifier
                    .width(mainButtonWidth)
                    .heightIn(min = 48.dp)
                    .clip(MaterialTheme.shapes.small)
                    .clickable(onClick = onClick)
                    .padding(horizontal = 8.dp)
                    .testTag("AddSessionMainButton"),
                horizontalArrangement = Arrangement.Center,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(
                    imageVector = Icons.Default.Add,
                    contentDescription = null,
                    tint = contentColor,
                    modifier = Modifier.size(18.dp),
                )
                Spacer(modifier = Modifier.width(8.dp))
                Text(
                    text = stringResource(R.string.new_session),
                    style = MaterialTheme.typography.labelLarge,
                    color = contentColor,
                )
            }
            // 没有可选的启动入口时不画分割线与拓展按钮：按钮点开是空菜单，等于死按钮。
            if (entries.isNotEmpty()) {
                VerticalDivider(
                    modifier = Modifier.fillMaxHeight().testTag("AddSessionDivider"),
                    color = contentColor.copy(alpha = 0.24f),
                )
                Box(contentAlignment = Alignment.Center) {
                    Box(
                        modifier =
                        Modifier
                            .size(48.dp)
                            .clip(CircleShape)
                            .clickable(onClick = onExpand)
                            .testTag("AddSessionMenuButton"),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(
                            imageVector = Icons.Default.ArrowDropDown,
                            contentDescription = stringResource(R.string.cd_new_session_entry_menu),
                            tint = contentColor,
                            modifier = Modifier.size(20.dp),
                        )
                    }
                }
            }
            DropdownMenu(expanded = expanded && entries.isNotEmpty(), onDismissRequest = onDismiss) {
                entries.forEach { entry ->
                    DropdownMenuItem(
                        text = { Text(entry.name, color = MaterialTheme.colorScheme.onSurface) },
                        onClick = { onEntrySelected(entry.command) },
                    )
                }
            }
        }
    }
}

@Composable
private fun SessionDrawerActions(
    onClose: () -> Unit,
    onSearch: () -> Unit,
    onKeyboardToggle: () -> Unit,
    onResetTerminal: () -> Unit,
    onSettings: () -> Unit,
    textColor: Color,
) {
    // 四个动作排成两行两列：两行的布局完全相同，只有数据不同。用一份列表 + chunked
    // 生成，避免把同一段 Row/weight 样板抄两遍，改每行个数也只改常量。
    // 顺序按 `DESIGN.md` 侧边面板节：重置终端 文本搜索 / 显示、隐藏输入法 设置。
    val actions =
        listOf(
            DrawerAction(Icons.Default.Refresh, R.string.reset_terminal, "ResetTerminalButton", onResetTerminal),
            DrawerAction(Icons.Default.Search, R.string.text_search, "SearchButton", onSearch),
            DrawerAction(LocalMaterialIcons.Keyboard, R.string.toggle_keyboard, "KeyboardToggle", onKeyboardToggle),
            DrawerAction(Icons.Default.Settings, R.string.settings_button, "SettingsButton", onSettings),
        )
    Column(modifier = Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 2.dp)) {
        actions.chunked(ACTIONS_PER_ROW).forEach { row ->
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceEvenly,
            ) {
                row.forEach { action ->
                    DrawerActionButton(
                        icon = action.icon,
                        label = stringResource(action.labelRes),
                        onClick = {
                            onClose()
                            action.onClick()
                        },
                        textColor = textColor,
                        testTag = action.testTag,
                        modifier = Modifier.weight(1f),
                    )
                }
            }
        }
    }
}

/** 每行动作数。[SessionDrawerActions] 的四个动作按此分块生成行。 */
private const val ACTIONS_PER_ROW = 2

/** 会话条目随列表可用高度增长的起点与区间，以及最小/最大高度增量。 */
private val SESSION_ITEM_HEIGHT_GROWTH_START = 320.dp
private val SESSION_ITEM_HEIGHT_GROWTH_SPAN = 240.dp
private const val SESSION_ITEM_BASE_MIN_HEIGHT_DP = 48f
private const val SESSION_ITEM_MAX_HEIGHT_GROWTH_DP = 32f
private val SESSION_PROGRESS_EXTRA_HEIGHT = 16.dp

/** 抽屉底部的一个动作：图标、文案资源、testTag 与回调。 */
private class DrawerAction(
    val icon: ImageVector,
    @StringRes val labelRes: Int,
    val testTag: String,
    val onClick: () -> Unit,
)

/**
 * 会话条目文案：`[序号] 标题`——序号加粗、终端标题斜体，两者同行。
 *
 * 与 termux 无会话名时的渲染一致（`TermuxSessionsListViewController.getView` 的
 * `numberPart + sessionTitlePart`）：termux 只在有会话名时才换行，本应用没有会话名，
 * 因此标题始终跟在序号后。标题为空时只剩序号，不占第二行。
 *
 * 标题来自 OSC 0/2，缺失时原生层以 OSC 7 的 `file://` pwd 回退并把会话 home
 * 前缀折叠为 `~`（见 `NativeBridge.getTitle`）；本函数只消费回退结果，不做
 * 二次派生。
 */
internal fun sessionItemLabel(indexLabel: String, title: String): AnnotatedString = buildAnnotatedString {
    withStyle(SpanStyle(fontWeight = FontWeight.Bold)) { append("$indexLabel ") }
    if (title.isNotEmpty()) {
        withStyle(SpanStyle(fontStyle = FontStyle.Italic)) { append(title) }
    }
}

@Composable
private fun SessionItem(
    label: AnnotatedString,
    sessionTitle: String,
    progress: SessionProgress?,
    programStatus: SessionProgramStatus?,
    isActive: Boolean,
    closeTestTag: String,
    programStatusInfoTestTag: String,
    programStatusCapsuleTestTag: String,
    minHeight: Dp,
    onClick: () -> Unit,
    onClose: () -> Unit,
    onProgramStatusInfo: () -> Unit,
    activeContentColor: Color,
    textColor: Color,
) {
    val closeDescription = stringResource(R.string.cd_close_session)
    val labelColor = if (isActive) activeContentColor else textColor

    Row(
        modifier =
        Modifier
            .testTag("SessionItem")
            .fillMaxWidth()
            .padding(horizontal = 12.dp)
            .clip(MaterialTheme.shapes.medium)
            .background(
                if (isActive) {
                    MaterialTheme.colorScheme.primaryContainer
                } else {
                    Color.Transparent
                },
            )
            .heightIn(min = minHeight)
            .selectable(selected = isActive, role = Role.Button, onClick = onClick)
            .padding(start = 12.dp, end = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        SessionStatusIndicator(
            programStatus = programStatus,
            isActive = isActive,
            infoTestTag = programStatusInfoTestTag,
            onProgramStatusInfo = onProgramStatusInfo,
        )
        Spacer(modifier = Modifier.width(8.dp))
        Column(modifier = Modifier.weight(1f)) {
            Text(
                text = label,
                style = MaterialTheme.typography.bodyMedium,
                color = labelColor,
                fontWeight = if (isActive) FontWeight.Bold else FontWeight.Normal,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            programStatus?.capsuleText(sessionTitle)?.let { capsuleText ->
                Spacer(modifier = Modifier.height(4.dp))
                // 胶囊文本原样显示（msg，或与会话标题不同的 title），单行截断；
                // 底色取状态色低透明度，与状态符号同色系但不只靠颜色传意。
                Text(
                    text = capsuleText,
                    style = MaterialTheme.typography.labelSmall,
                    color = labelColor,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier =
                    Modifier
                        .widthIn(max = 160.dp)
                        .clip(CircleShape)
                        .background(
                            programStateColor(programStatus.aggregateState).copy(alpha = 0.18f),
                        )
                        .testTag(programStatusCapsuleTestTag)
                        .padding(horizontal = 8.dp, vertical = 2.dp),
                )
            }
            if (progress != null) {
                Spacer(modifier = Modifier.height(4.dp))
                SessionItemProgress(
                    progress = progress,
                    textColor = if (isActive) activeContentColor else textColor,
                )
            }
        }
        Icon(
            imageVector = Icons.Default.Close,
            contentDescription = null,
            tint = if (isActive) activeContentColor else textColor,
            // 视觉 18dp，可点区域 48dp：低于 Material 最小触摸目标时，手指很难点中。
            // 描述挂在可点节点上（而不是内层图标），读屏与测试按描述找到的就是能点的那一个。
            modifier =
            Modifier
                .size(48.dp)
                .clip(CircleShape)
                .testTag(closeTestTag)
                .clickable(onClick = onClose)
                .semantics { contentDescription = closeDescription }
                .padding(15.dp),
        )
    }
}

/**
 * 会话条目的状态指示槽（固定宽度，各条目标题左缘对齐）。
 *
 * 有 OSC 7501 程序状态时显示状态符号（形状与颜色共同表示聚合状态，无动画），
 * 当前会话也以它取代当前会话指示点的位置；非当前会话且无程序状态时不显示。
 * 记录带 title / msg / kind 或多条记录时符号可点击，点击只开信息弹窗、
 * 不切换会话（内层 clickable 消费点击，不落到条目本身）；不可点击时
 * 点击穿透到条目照常切换。
 */
@Composable
private fun SessionStatusIndicator(
    programStatus: SessionProgramStatus?,
    isActive: Boolean,
    infoTestTag: String,
    onProgramStatusInfo: () -> Unit,
) {
    Box(modifier = Modifier.size(28.dp), contentAlignment = Alignment.Center) {
        when {
            programStatus != null -> {
                val description =
                    if (programStatus.hasInformation) {
                        stringResource(R.string.cd_program_status_info)
                    } else {
                        programStateLabel(programStatus.aggregateState)
                    }
                Icon(
                    imageVector = programStateIcon(programStatus.aggregateState),
                    contentDescription = null,
                    tint = programStateColor(programStatus.aggregateState),
                    modifier =
                    Modifier
                        .size(28.dp)
                        .clip(CircleShape)
                        .testTag(infoTestTag)
                        .then(
                            if (programStatus.hasInformation) {
                                Modifier.clickable(onClick = onProgramStatusInfo)
                            } else {
                                Modifier
                            },
                        )
                        .semantics { contentDescription = description }
                        .padding(5.dp),
                )
            }

            isActive -> {
                Box(
                    modifier =
                    Modifier
                        .size(6.dp)
                        .clip(CircleShape)
                        .background(MaterialTheme.colorScheme.primary)
                        .testTag("SessionActiveIndicator"),
                )
            }
        }
    }
}

/**
 * 程序状态符号：working 刷新箭头（静态，不旋转）、blocked 警告三角、
 * done 勾选圆、error 感叹圆。形状互不相同，不只靠颜色区分。
 */
private fun programStateIcon(state: ProgramState): ImageVector = when (state) {
    ProgramState.Working -> Icons.Default.Refresh

    ProgramState.Blocked -> LocalMaterialIcons.Warning

    ProgramState.Done -> LocalMaterialIcons.CheckCircle

    ProgramState.Error -> LocalMaterialIcons.Error

    // idle 不进入存储，符号不会以它渲染；此处只为穷尽。
    ProgramState.Idle -> Icons.Default.Refresh
}

/** 程序状态颜色：working 强调色、blocked 警告色、done 成功色、error 错误色。 */
@Composable
private fun programStateColor(state: ProgramState): Color = when (state) {
    ProgramState.Working -> MaterialTheme.colorScheme.primary

    ProgramState.Blocked -> warningColor()

    ProgramState.Done -> successColor()

    ProgramState.Error -> MaterialTheme.colorScheme.error

    // idle 不进入存储，符号不会以它渲染；此处只为穷尽。
    ProgramState.Idle -> MaterialTheme.colorScheme.onSurfaceVariant
}

/** 程序状态文案（状态符号语义描述用；信息弹窗列原始状态名，不用此文案）。 */
@Composable
private fun programStateLabel(state: ProgramState): String = stringResource(
    when (state) {
        ProgramState.Working -> R.string.program_status_working
        ProgramState.Blocked -> R.string.program_status_blocked
        ProgramState.Done -> R.string.program_status_done
        ProgramState.Error -> R.string.program_status_error
        ProgramState.Idle -> R.string.program_status_idle
    },
)

/**
 * 程序状态信息弹窗：列出该会话全部记录的状态与信息，不切换会话。
 *
 * 信息保持原始格式：字段名用协议原名、值原样、状态用原始协议名，
 * 不翻译、不转换（见 [programStatusRawLines]）；等宽字体呈现。
 * 弹窗标题与关闭按钮是应用界面文案，照常本地化。
 */
@Composable
private fun ProgramStatusInfoDialog(programStatus: SessionProgramStatus, onDismiss: () -> Unit) {
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.program_status_info_title)) },
        text = {
            Column(
                modifier =
                Modifier
                    .heightIn(max = 360.dp)
                    .verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                programStatus.records.forEach { record ->
                    ProgramStatusRecordText(record)
                }
            }
        },
        confirmButton = {
            TextButton(onClick = onDismiss) {
                Text(stringResource(R.string.program_status_close))
            }
        },
        modifier = Modifier.testTag("ProgramStatusInfoDialog"),
    )
}

@Composable
private fun ProgramStatusRecordText(record: ProgramStatusRecord) {
    Row(verticalAlignment = Alignment.Top) {
        Icon(
            imageVector = programStateIcon(record.state),
            contentDescription = null,
            tint = programStateColor(record.state),
            modifier = Modifier.size(16.dp).padding(top = 2.dp),
        )
        Spacer(modifier = Modifier.width(8.dp))
        Text(
            text = programStatusRawLines(record).joinToString("\n"),
            style = MaterialTheme.typography.bodyMedium,
            fontFamily = FontFamily.Monospace,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

/**
 * 会话条目底部的 OSC 9;4 进度呈现。
 *
 * 确定/不确定进度使用 [LinearProgressIndicator]（不确定态自带动画，不只靠颜色）；
 * Error/Pause 显示不同文案，避免仅靠颜色区分。进度百分比与状态由语义描述提供给读屏。
 */
@Composable
private fun SessionItemProgress(progress: SessionProgress, textColor: Color) {
    when (progress) {
        is SessionProgress.Determinate -> {
            val description = stringResource(R.string.session_progress_percent, progress.percent)
            LinearProgressIndicator(
                progress = { progress.percent / 100f },
                modifier =
                Modifier
                    .fillMaxWidth()
                    .height(3.dp)
                    .semantics { contentDescription = description },
                color = textColor,
                trackColor = textColor.copy(alpha = 0.2f),
            )
        }

        SessionProgress.Indeterminate -> {
            val description = stringResource(R.string.session_progress_indeterminate)
            LinearProgressIndicator(
                modifier =
                Modifier
                    .fillMaxWidth()
                    .height(3.dp)
                    .semantics { contentDescription = description },
                color = textColor,
                trackColor = textColor.copy(alpha = 0.2f),
            )
        }

        is SessionProgress.Error ->
            SessionProgressStatusText(
                text = stringResource(R.string.session_progress_error),
                color = textColor,
            )

        is SessionProgress.Paused ->
            SessionProgressStatusText(
                text = stringResource(R.string.session_progress_paused),
                color = textColor,
            )
    }
}

@Composable
private fun SessionProgressStatusText(text: String, color: Color) {
    Text(
        text = text,
        style = MaterialTheme.typography.labelSmall,
        color = color,
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
    )
}

@Composable
private fun DrawerActionButton(
    icon: ImageVector,
    label: String,
    onClick: () -> Unit,
    textColor: Color,
    testTag: String,
    modifier: Modifier = Modifier,
) {
    Column(
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
        modifier =
        modifier
            .heightIn(min = 56.dp)
            .clip(MaterialTheme.shapes.medium)
            .clickable(onClick = onClick)
            .padding(horizontal = 2.dp, vertical = 2.dp)
            .testTag(testTag),
    ) {
        Icon(
            imageVector = icon,
            contentDescription = null,
            tint = textColor,
            modifier = Modifier.size(20.dp),
        )
        Spacer(modifier = Modifier.height(4.dp))
        Text(
            text = label,
            style = MaterialTheme.typography.labelMedium,
            color = textColor,
            textAlign = TextAlign.Center,
            maxLines = 2,
        )
    }
}
