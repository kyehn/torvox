package terminal.emulator

import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.channelFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

/**
 * OSC 7501 程序状态。
 *
 * [Idle] 视为无状态：记录在进入存储前即被滤除，抽屉不显示状态符号，也不通知。
 * 其余状态的聚合紧急度见 [SessionProgramStatus.aggregateRecord]。
 */
@Serializable
enum class ProgramState {
    @SerialName("working")
    Working,

    @SerialName("blocked")
    Blocked,

    @SerialName("done")
    Done,

    @SerialName("error")
    Error,

    @SerialName("idle")
    Idle,
}

/**
 * 一条 OSC 7501 程序状态记录，与原生侧契约事件
 * `program_status {session_id, records:[{id,state,kind,progress,app,title,message}]}`
 * 的记录字段一一对应；可选字段缺失或为 null 时为 null。
 *
 * [state] 刻意没有默认值：缺失状态的记录无法判读，解码失败后整条事件按既有口径
 * 记日志丢弃，不猜测。未知状态名同样解码失败。
 */
@Serializable
data class ProgramStatusRecord(
    val id: String = "",
    val state: ProgramState,
    val kind: String? = null,
    val progress: Int? = null,
    @SerialName("app") val applicationName: String? = null,
    val title: String? = null,
    val message: String? = null,
) {
    /**
     * 记录在同一会话内的身份键即 [id]；原生未给 id 时规范化阶段以快照内位置
     * 补齐（见 [normalizeProgramStatusRecords]），使多条无 id 记录不互相顶替。
     */
    internal val identityKey: String get() = id
}

/** 一个会话当前可见的全部程序状态记录（已滤除 idle 与已消除的 done）。 */
data class SessionProgramStatus(val records: List<ProgramStatusRecord>) {
    /**
     * 代表会话状态的记录：按 blocked > error > working > done 取最紧急一条；
     * 同级多条时取快照中靠前的一条，结果确定。
     */
    val aggregateRecord: ProgramStatusRecord
        get() = records.minBy { urgency(it.state) }

    /** 聚合状态；记录为空时不成立（空状态不进入存储，见 [ProgramStatusStore]）。 */
    val aggregateState: ProgramState get() = aggregateRecord.state

    /**
     * 是否需要信息弹窗：任一记录带 title / message / kind，或同一会话有多条记录。
     * 仅带 app / progress 不触发，状态符号不可点击。
     */
    val hasInformation: Boolean
        get() = records.size > 1 || records.any { it.title != null || it.message != null || it.kind != null }

    /**
     * OSC 7501 进度百分比：优先聚合记录的 progress，其次按紧急度取第一条带
     * progress 的记录；都没有时为 null（不显示进度条）。
     */
    val progressPercent: Int?
        get() =
            aggregateRecord.progress
                ?: records.sortedBy { urgency(it.state) }.firstNotNullOfOrNull { it.progress }

    /**
     * 条目胶囊文本：聚合记录有 msg 时用 msg；无 msg 但有 title 且与会话标题
     * 不同时用 title（与会话标题相同则重复显示无意义）；其余为 null 不显示。
     * 只看聚合记录，与状态符号表示同一条记录，不混入次级记录的文本。
     */
    fun capsuleText(sessionTitle: String): String? =
        aggregateRecord.message
            ?: aggregateRecord.title?.takeIf { it != sessionTitle }
}

/** 状态的原始协议名（信息弹窗原样列出，不翻译）。 */
internal val ProgramState.rawName: String
    get() = when (this) {
        ProgramState.Working -> "working"
        ProgramState.Blocked -> "blocked"
        ProgramState.Done -> "done"
        ProgramState.Error -> "error"
        ProgramState.Idle -> "idle"
    }

/**
 * 一条记录的原始信息行：字段名用协议原名（msg / app），值原样保留，
 * 不翻译、不转换（progress 不加 %、状态不译名）；缺失字段不占行。
 * id 不列：无 id 记录的身份键是本地补齐的位置号，不是上报内容。
 */
internal fun programStatusRawLines(record: ProgramStatusRecord): List<String> = buildList {
    add("state=${record.state.rawName}")
    record.kind?.let { add("kind=$it") }
    record.progress?.let { add("progress=$it") }
    record.applicationName?.let { add("app=$it") }
    record.title?.let { add("title=$it") }
    record.message?.let { add("msg=$it") }
}

/**
 * 限频转发：首个值立即发出，其后每个值发出后至少间隔 [intervalMillis]，
 * 间隔内到达的多个值只保留最新一个（状态快照本就是全量，旧值无保留价值）。
 * 供抽屉响应式更新限频；通知判据在存储层同步完成，不经此流、不被延迟。
 */
internal fun <T> Flow<T>.throttleLatest(intervalMillis: Long): Flow<T> {
    if (intervalMillis <= 0) return this
    return channelFlow {
        val pending = Channel<T>(Channel.CONFLATED)
        launch {
            try {
                collect { pending.send(it) }
            } finally {
                pending.close()
            }
        }
        for (value in pending) {
            send(value)
            delay(intervalMillis)
        }
    }
}

/** 状态紧急度序：数值越小越紧急。idle 已在入存储前滤除，排在最后只为穷尽。 */
private fun urgency(state: ProgramState): Int = when (state) {
    ProgramState.Blocked -> 0
    ProgramState.Error -> 1
    ProgramState.Working -> 2
    ProgramState.Done -> 3
    ProgramState.Idle -> 4
}

/**
 * 校验并规范化一份全量快照：滤除 idle、空白字符串归一为 null、同一身份键只保留
 * 最后一条（全量快照里同 id 重复出现时以靠后者为准）。
 *
 * progress 越界抛 [IllegalArgumentException]，由调用方按既有事件口径记日志丢弃
 * 整条事件，不静默钳制。
 */
internal fun normalizeProgramStatusRecords(records: List<ProgramStatusRecord>): List<ProgramStatusRecord> {
    val byIdentity = LinkedHashMap<String, ProgramStatusRecord>()
    records.forEachIndexed { index, record ->
        record.progress?.let { percent ->
            require(percent in 0..100) { "OSC 7501 progress 越界：$percent" }
        }
        if (record.state == ProgramState.Idle) return@forEachIndexed
        byIdentity[record.id.ifEmpty { "#$index" }] =
            record.copy(
                id = record.id.ifEmpty { "#$index" },
                kind = record.kind?.takeIf { it.isNotBlank() },
                applicationName = record.applicationName?.takeIf { it.isNotBlank() },
                title = record.title?.takeIf { it.isNotBlank() },
                message = record.message?.takeIf { it.isNotBlank() },
            )
    }
    return byIdentity.values.toList()
}

/**
 * 会话程序状态存储：按会话保存最近一份全量快照的可见记录。
 *
 * 原生侧每次上报的是该会话的**全量**快照，故 [applySnapshot] 直接替换而非合并；
 * working / blocked 在进程退出或新提示符时失效、error 保留到被替换或清除，都由
 * 后续快照表达，本存储不另设过期逻辑。
 *
 * done 的消除是本地语义（切换到该会话后消除）：全量快照仍会带回同一条 done 记录，
 * 故消除时记下其身份键，后续快照中同一条 done 不再显示、也不再通知；该记录消失
 * 或转入其他状态后抑制解除，再次 done 视为新的一次。
 *
 * 通知判据按记录转入：记录新出现或状态变化且落入 blocked / done / error 时返回
 * 该记录供调用方通知；同一状态在后续快照中持续出现不重复返回。working / idle
 * 永不通知。
 */
internal class ProgramStatusStore {
    private val mutableStatuses = MutableStateFlow<Map<Long, SessionProgramStatus>>(emptyMap())

    /** 各会话可见程序状态；无状态的会话不在表中。 */
    val statuses: StateFlow<Map<Long, SessionProgramStatus>> = mutableStatuses.asStateFlow()

    /** 已消除的 done 记录身份键，按会话保存；见类文档。 */
    private val dismissedDoneKeys = mutableMapOf<Long, MutableSet<String>>()

    /**
     * 应用一份全量快照，返回本次新转入 blocked / done / error 的记录（供通知）。
     *
     * 会话不在 [knownSessionIds] 时整份忽略：已关闭会话的状态不得复活，
     * 也不得为它发通知。
     */
    @Synchronized
    fun applySnapshot(
        sessionId: Long,
        records: List<ProgramStatusRecord>,
        knownSessionIds: Collection<Long>,
    ): List<ProgramStatusRecord> {
        if (sessionId !in knownSessionIds) return emptyList()
        val normalized = normalizeProgramStatusRecords(records)
        val dismissed = dismissedDoneKeys[sessionId].orEmpty()
        // 抑制只对仍以 done 出现的同一条记录有效：记录消失或换了状态即解除，
        // 否则它日后再次 done 会被误当旧账吞掉。
        val stillDismissed =
            dismissed.filterTo(mutableSetOf()) { key ->
                normalized.any { record ->
                    record.identityKey == key && record.state == ProgramState.Done
                }
            }
        if (stillDismissed.isEmpty()) {
            dismissedDoneKeys.remove(sessionId)
        } else {
            dismissedDoneKeys[sessionId] = stillDismissed
        }
        val visible =
            normalized.filter { record -> record.identityKey !in stillDismissed }
        val previousByIdentity =
            mutableStatuses.value[sessionId]?.records
                ?.associateBy { it.identityKey }
                .orEmpty()
        val transitions =
            visible.filter { record ->
                record.state in NOTIFYING_STATES &&
                    previousByIdentity[record.identityKey]?.state != record.state
            }
        mutableStatuses.update { current ->
            if (visible.isEmpty()) {
                current - sessionId
            } else {
                current + (sessionId to SessionProgramStatus(visible))
            }
        }
        return transitions
    }

    /** 切换到该会话后消除其 done 记录；其余状态不受影响。 */
    @Synchronized
    fun clearDone(sessionId: Long) {
        val current = mutableStatuses.value[sessionId] ?: return
        val doneKeys =
            current.records
                .filter { it.state == ProgramState.Done }
                .map { it.identityKey }
        if (doneKeys.isEmpty()) return
        dismissedDoneKeys.getOrPut(sessionId) { mutableSetOf() }.addAll(doneKeys)
        val remaining = current.records.filter { it.state != ProgramState.Done }
        mutableStatuses.update { statuses ->
            if (remaining.isEmpty()) {
                statuses - sessionId
            } else {
                statuses + (sessionId to SessionProgramStatus(remaining))
            }
        }
    }

    /** 只保留仍存在的会话：关闭的会话连同其 done 抑制记录一并清除。 */
    @Synchronized
    fun retainSessions(sessionIds: Collection<Long>) {
        val known = sessionIds.toSet()
        dismissedDoneKeys.keys.retainAll(known)
        mutableStatuses.update { current ->
            if (current.keys.all { it in known }) current else current.filterKeys { it in known }
        }
    }

    private companion object {
        /** 转入时需要通知的状态；working / idle 不通知。 */
        val NOTIFYING_STATES = setOf(ProgramState.Blocked, ProgramState.Done, ProgramState.Error)
    }
}
