package terminal.emulator

import terminal.emulator.input.ModifierState
import terminal.emulator.util.formatWorkingDirectory

/** 会话抽屉条目：序号按列表位置渲染，[title] 为该会话终端标题（OSC 0/2）。 */
data class SessionInfo(
    val sessionId: Long,
    val title: String = "",
    /**
     * 该会话当前的工作目录（OSC 7 已解析为路径），未知时为空串。
     *
     * 与 [title] 分开存：很多 shell 并不设置标题，那时目录才是唯一能区分会话的信息。
     */
    val workingDirectory: String = "",
)

/** 非强制会话元数据刷新节流窗口；抽屉打开、关闭会话的强制刷新不受此限。 */
internal const val SESSION_META_REFRESH_THROTTLE_MS = 2000L

/**
 * 会话元数据（标题与工作目录）的批量查询结果合并。
 *
 * [titles] 与 [directories] 按 [sessionIds] 的顺序一一对应。两种「取不到」必须分开：
 *
 * - 整批为 null：这次查询本身失败（会话刚销毁、JNI 报错）。此时 MUST NOT 把上一次
 *   已知的值抹成空——那会让还能用的名字与路径凭空消失。
 * - 元素为 null：该会话已不在注册表。同上保留上一次已知的值：该行随后会随会话表
 *   一并消失，抹空只会让一个正在退场的会话闪一下空标题。
 *
 * 目录另有第三种含义：元素为空串表示 shell 尚未上报 OSC 7，同样保留上一次已知的
 * 目录（原生契约，见 `NativeBridge.getSessionPwds`）。
 */
internal fun mergeSessionMetas(
    previous: List<SessionInfo>,
    sessionIds: List<Long>,
    titles: Array<String?>?,
    directories: Array<String?>?,
): List<SessionInfo> {
    val known = previous.associateBy { it.sessionId }
    return sessionIds.mapIndexed { index, sessionId ->
        val last = known[sessionId]
        SessionInfo(
            sessionId = sessionId,
            title = when (val queried = titles?.getOrNull(index)) {
                null -> last?.title.orEmpty()
                else -> queried
            },
            workingDirectory = when (val raw = directories?.getOrNull(index)) {
                null -> last?.workingDirectory.orEmpty()
                else -> formatWorkingDirectory(raw).ifEmpty { last?.workingDirectory.orEmpty() }
            },
        )
    }
}

data class TerminalState(
    val isRunning: Boolean = false,
    val title: String = "Terminal",
    val selection: SelectionState = SelectionState(),
    val ctrlState: ModifierState = ModifierState.Off,
    val altState: ModifierState = ModifierState.Off,
    val scrollActive: Boolean = false,
    val sessions: List<SessionInfo> = emptyList(),
    val activeSessionId: Long = 0L,

    /**
     * 选区手柄的强调色（终端主题 ANSI 槽位 5）。
     *
     * 由运行期的强调色流实时写入，故主题一改即更新；MUST NOT 在会话创建/切换时
     * 顺带抄一次——那样手柄会一直持旧主题的颜色，直到下一次会话变化才自愈。
     */
    val selectionAccent: Int = 0,
    // 每次程序化滚动复位（由输入驱动的贴底）时递增；TerminalScreen 观察它
    // 并重同步 Surface 的本地选区计算偏移。
    val scrollEpoch: Long = 0L,
)

internal fun shouldCreateDefaultSession(
    surfaceValid: Boolean,
    surfaceWidth: Int,
    surfaceHeight: Int,
    uiSessions: List<SessionInfo>,
    runtimeSessionIds: List<Long>,
): Boolean = surfaceValid &&
    surfaceWidth > 0 &&
    surfaceHeight > 0 &&
    uiSessions.isEmpty() &&
    runtimeSessionIds.isEmpty()

/**
 * 外部 Failsafe Intent 的处置。
 *
 * 三种情形：
 *
 * - 应用未启动（无会话）：只置标记。首个会话由 `runtime.start()` 建出，它读到标记
 *   后即以 `/system/bin/sh` 启动——不必另建一个会话。
 * - 应用已启动且 Intent 是新投递的：置标记**并**建一个新会话。`runtime.start()` 会因
 *   「已有会话」早退，只置标记等于点了快捷方式毫无反应。
 * - Activity 重建时重复投递的同一个启动 Intent（已有会话）：完全忽略。既不建会话
 *   （否则每次配置变更都多出一个应急会话），也不置标记（标记会滞留到下一次任意
 *   建会话，把无关的普通会话变成应急会话）。
 */
internal enum class FailsafeIntentAction {
    /** 忽略：重复投递的旧 Intent。 */
    IGNORE,

    /** 只置标记：首个会话由 `runtime.start()` 以 `/system/bin/sh` 建出。 */
    MARK_ONLY,

    /** 置标记并建一个新会话：应用已在运行。 */
    MARK_AND_CREATE,
}

/**
 * Failsafe Intent 的处置决策，纯函数以便表驱动测试。
 *
 * @param hasSession 运行期是否已有会话
 * @param freshIntent 本次 Intent 是否为新投递（Activity 重建会重复投递旧 Intent）
 */
internal fun decideFailsafeIntent(hasSession: Boolean, freshIntent: Boolean): FailsafeIntentAction = when {
    !freshIntent && hasSession -> FailsafeIntentAction.IGNORE
    hasSession -> FailsafeIntentAction.MARK_AND_CREATE
    else -> FailsafeIntentAction.MARK_ONLY
}
