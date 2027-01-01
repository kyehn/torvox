package terminal.emulator.runtime

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import terminal.emulator.SessionProgress
import terminal.emulator.bridge.Bridge

// 渲染线程监管与节拍诊断的阈值常量（与 [RenderSupervisor] 共用，故置于文件层）。
internal const val THREAD_JOIN_TIMEOUT_MS = 1000L

internal const val RENDER_MONITOR_INTERVAL_MS = 500L

internal const val RENDER_MAX_RESTART_ATTEMPTS = 5

internal const val RENDER_MAX_CONSECUTIVE_ERRORS = 100

internal const val NANOS_PER_MILLI = 1_000_000.0

internal const val NANOS_PER_SECOND = 1_000_000_000.0

internal const val RENDER_DIAGNOSTIC_FREQUENCY = 60

internal const val RENDER_HANG_TIMEOUT_NANOS = 10_000_000_000L // 10 seconds

internal const val RUNTIME_LOG_TAG = "Runtime"

data class RuntimeState(
    val isRunning: Boolean = false,
    val title: String = "Terminal",
    val rows: Int = DEFAULT_GRID_ROWS,
    val cols: Int = DEFAULT_GRID_COLS,
    val activeSessionId: Long = 0L,
    /**
     * 全部会话 id，**升序**。
     *
     * 顺序是契约而非实现细节：抽屉里的标签序号（「会话 2」）按它换算，顺序随
     * 哈希表桶序漂移会让同一个会话在不同帧换序号。故运行期按序发布，消费方
     * MUST NOT 再各自排一遍——两处排序正是「同一份数据两种口径」的同型缺陷。
     */
    val sessionIds: List<Long> = emptyList(),
)

/**
 * 把一帧事件里的进度更新按到达顺序应用到进度流，只保留仍在 [sessionIds] 的会话。
 *
 * 已关闭会话的进度更新直接忽略（关闭后不应复活进度条）；[Bridge.ProgressEvent.progress]
 * 为 null 表示清除该会话条目。内容未变的更新由 StateFlow 合并，不触发下游。
 */
internal fun MutableStateFlow<Map<Long, SessionProgress>>.mergeProgressEvents(
    events: List<Bridge.ProgressEvent>,
    sessionIds: List<Long>,
) {
    if (events.isEmpty()) return
    val known = sessionIds.toSet()
    val relevant = events.filter { it.sessionId in known }
    if (relevant.isEmpty()) return
    update { current ->
        val updated = current.toMutableMap()
        for (event in relevant) {
            if (event.progress == null) updated.remove(event.sessionId) else updated[event.sessionId] = event.progress
        }
        updated
    }
}

/**
 * 会话状态的**同源快照**。
 *
 * [activeSessionId] 与 [sessionIds] MUST 来自同一次持锁读取：二者的增删都在
 * 会话总闸内完成，分两次锁外读会拼出「活动会话已关闭却仍留在列表里」的组合。
 */
internal data class SessionStateSnapshot(val isRunning: Boolean, val activeSessionId: Long, val sessionIds: List<Long>)

/**
 * 把会话状态快照发布到运行期状态流。
 *
 * 快照 MUST 在会话总闸的同一次持锁区间内取出（[snapshot] 在持锁时被调用）：
 * 活动会话与会话列表分两次锁外读会拼出「活动会话已关闭却仍在列表里」的组合，
 * 界面随后把序号算成 0、抽屉高亮指向不存在的条目，且该状态不会自愈——
 * 后续刷新只更新标题，不再改活动会话。
 *
 * 快照取在 CAS lambda 内：CAS 失败重试时重新取快照，慢线程不会用陈旧快照
 * 盖掉别处刚发布的状态。
 */
internal fun publishSessionState(
    state: MutableStateFlow<RuntimeState>,
    sessionGate: Any,
    snapshot: () -> SessionStateSnapshot,
) {
    state.update { current ->
        val taken = synchronized(sessionGate) { snapshot() }
        current.copy(
            isRunning = taken.isRunning,
            activeSessionId = taken.activeSessionId,
            sessionIds = taken.sessionIds,
            // 标题是**某个**会话的属性：活动会话换了（或一个都不剩）就清掉旧标题，
            // 真实标题由随后的异步刷新填回（见 TerminalRuntime.scheduleActiveSessionTitleRefresh）。
            title = if (taken.activeSessionId != current.activeSessionId || taken.activeSessionId == 0L) {
                ""
            } else {
                current.title
            },
        )
    }
}

/**
 * 冷启动度量（毫秒）：以**进程启动**为原点。
 *
 * - [startupToFirstFrameMs]：到第一帧真正上屏（用户看到的「app 打开了」）。
 * - [startupToFirstOutputMs]：到首个 PTY 输出（shell 的提示符落格，shell 真的可用了）。
 *
 * 两者都为 null 表示尚未发生（首帧未出 / shell 未说话）。
 */
data class StartupMetrics(val startupToFirstFrameMs: Long? = null, val startupToFirstOutputMs: Long? = null)

/**
 * spawn 的结果：原生会话 id，以及建 PTY 时实际使用的网格。
 *
 * 网格一并带出是因为它不再等于任何默认值（见 [initialSpawnGrid]）：调用方发布
 * [RuntimeState] 时必须用真实行列，否则 UI/选区会按 24×80 的陈旧网格算几何，
 * 与 PTY 的真实 winsize 不一致。
 */
internal data class SpawnResult(val sessionId: Long, val rows: Int, val cols: Int)
